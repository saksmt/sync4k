use crate::package_path::ResolvedPath;
use crate::plugins::manifest::wait::crd;
use jsonpath_rust::JsonPath;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::Value;
use snafu::ResultExt;
use std::collections::HashMap;

/// A fully resolved wait target, ready for evaluation against cluster objects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WaitTarget {
    pub gvk: GroupVersionKind,
    pub selectors: Vec<ObjectSelector>,
    pub conditions: Vec<WaitCondition>,
}

impl WaitTarget {
    /// Returns `true` if this target can be satisfied using only object
    /// metadata (presence/absence). Full-object watchers are required for
    /// status conditions or JSONPath checks.
    pub(crate) fn is_metadata_only(&self) -> bool {
        self.conditions
            .iter()
            .all(|condition| matches!(condition, WaitCondition::Presence(..)))
    }

    /// Evaluate all wait conditions for this target against the provided
    /// object state.
    ///
    /// `None` represents an object that does not exist (for example, a
    /// `Delete` event from a watcher). `Some(obj)` represents the current
    /// object state.
    #[allow(dead_code)]
    pub(crate) fn evaluate(&self, object: Option<&DynamicObject>) -> EvaluationResult {
        for condition in &self.conditions {
            match evaluate_condition(condition, object, &self.gvk) {
                EvaluationResult::Success => {}
                failure @ EvaluationResult::Failure { .. } => return failure,
            }
        }
        EvaluationResult::Success
    }
}

/// Concrete selectors used to narrow the set of objects a `WaitTarget` applies
/// to. The GVK is stored separately on `WaitTarget`; these selectors carry
/// only matching information.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ObjectSelector {
    Name(String),
    Namespace(String),
    Labels(HashMap<String, String>),
    LabelSelector(LabelSelectorRequirement),
    Annotations(HashMap<String, String>),
}

/// A single condition that must be satisfied by a selected object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WaitCondition {
    Presence(PresenceCondition),
    StatusCondition(StatusCondition),
    JsonPath(JsonPathCondition),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PresenceCondition {
    Present,
    Absent,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StatusCondition {
    Type(String),
    PerResource(Vec<PerResourceStatusCondition>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PerResourceStatusCondition {
    pub resource_type: GroupVersionKind,
    pub required_value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JsonPathCondition {
    pub expression: String,
    pub path: JsonPath<Value>,
}

/// The outcome of evaluating a set of wait conditions against one object.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub(crate) enum EvaluationResult {
    Success,
    Failure {
        condition: WaitCondition,
        reason: String,
    },
}

fn evaluate_condition(
    condition: &WaitCondition,
    object: Option<&DynamicObject>,
    target_gvk: &GroupVersionKind,
) -> EvaluationResult {
    match condition {
        WaitCondition::Presence(PresenceCondition::Present) => {
            if object.is_some() {
                EvaluationResult::Success
            } else {
                EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: "object is absent".to_string(),
                }
            }
        }
        WaitCondition::Presence(PresenceCondition::Absent) => {
            if object.is_none() {
                EvaluationResult::Success
            } else {
                EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: "object is present".to_string(),
                }
            }
        }
        WaitCondition::StatusCondition(spec) => {
            let Some(object) = object else {
                return EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: "object is absent".to_string(),
                };
            };

            let conditions = object
                .data
                .get("status")
                .and_then(|status| status.get("conditions"))
                .and_then(|conditions| conditions.as_array());

            let Some(conditions) = conditions else {
                return EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: "status.conditions not found".to_string(),
                };
            };

            let required_type = match spec {
                StatusCondition::Type(condition_type) => Some(condition_type.as_str()),
                StatusCondition::PerResource(mapping) => mapping
                    .iter()
                    .find(|entry| &entry.resource_type == target_gvk)
                    .map(|entry| entry.required_value.as_str()),
            };

            let Some(required_type) = required_type else {
                return EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: format!(
                        "no condition type mapped for GVK {}/{}",
                        target_gvk.group, target_gvk.kind
                    ),
                };
            };

            let found = conditions.iter().any(|condition_value| {
                condition_value.get("type").and_then(|t| t.as_str()) == Some(required_type)
                    && condition_value.get("status").and_then(|s| s.as_str()) == Some("True")
            });

            if found {
                EvaluationResult::Success
            } else {
                EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: format!("condition {required_type} is not True"),
                }
            }
        }
        WaitCondition::JsonPath(spec) => {
            let Some(object) = object else {
                return EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: "object is absent".to_string(),
                };
            };

            let value = match serde_json::to_value(object) {
                Ok(value) => value,
                Err(source) => {
                    return EvaluationResult::Failure {
                        condition: condition.clone(),
                        reason: format!("failed to serialize object: {source}"),
                    };
                }
            };

            let result = spec.path.find(&value);
            if json_path_result_is_truthy(&result) {
                EvaluationResult::Success
            } else {
                EvaluationResult::Failure {
                    condition: condition.clone(),
                    reason: format!(
                        "JSONPath expression {} returned empty or falsy result",
                        spec.expression
                    ),
                }
            }
        }
    }
}

fn json_path_result_is_truthy(value: &Value) -> bool {
    match value {
        Value::Array(results) => !results.is_empty(),
        Value::Null | Value::Bool(false) => false,
        _ => true,
    }
}

/// Convert a CRD wait-object specification into one or more resolved internal
/// wait targets.
///
/// `Resource` targets convert directly. `PackageReference` targets are
/// materialized by resolving the referenced path against
/// `this_manifest_path` and reading already-applied manifests from `History`.
#[allow(dead_code)]
pub(crate) fn from_crd(
    plugin: &super::WaitPlugin,
    this_manifest_path: &ResolvedPath,
    spec: &crd::WaitObjectSpec,
) -> Result<Vec<WaitTarget>, super::Error> {
    match spec {
        crd::WaitObjectSpec::Resource(resource) => Ok(vec![from_resource(resource)?]),
        crd::WaitObjectSpec::PackageReference(reference) => {
            plugin.materialize(this_manifest_path, reference)
        }
    }
}

fn from_resource(resource: &crd::WaitResource) -> Result<WaitTarget, super::Error> {
    let gvk = to_kube_gvk(&resource.api_resource);
    let selectors = resource
        .selectors
        .iter()
        .flat_map(convert_selector)
        .collect();
    let conditions = convert_conditions(&resource.wait_for)?;

    Ok(WaitTarget {
        gvk,
        selectors,
        conditions,
    })
}

pub(crate) fn convert_conditions(
    conditions: &[crd::WaitTarget],
) -> Result<Vec<WaitCondition>, super::Error> {
    let mut result: Vec<WaitCondition> = conditions
        .iter()
        .map(convert_condition)
        .collect::<Result<Vec<_>, _>>()?;

    // Default to presence: present when no conditions are specified.
    if result.is_empty() {
        result.push(WaitCondition::Presence(PresenceCondition::Present));
    }

    Ok(result)
}

fn to_kube_gvk(crd_gvk: &crd::GVK) -> GroupVersionKind {
    let (group, version) = crd_gvk.api_version.as_deref().map_or_else(
        || (String::new(), "v1".to_string()),
        |api_version| {
            let mut parts = api_version.splitn(2, '/');
            let first = parts.next().unwrap_or("");
            match parts.next() {
                Some(version) => (first.to_string(), version.to_string()),
                None => (String::new(), first.to_string()),
            }
        },
    );

    GroupVersionKind::gvk(&group, &version, &crd_gvk.kind)
}

pub(crate) fn convert_selector(selector: &crd::ObjectSelector) -> Vec<ObjectSelector> {
    match selector {
        crd::ObjectSelector::ByNamespacedName {
            name, namespace, ..
        } => vec![
            ObjectSelector::Name(name.clone()),
            ObjectSelector::Namespace(namespace.clone()),
        ],
        crd::ObjectSelector::ByName { name, .. } => vec![ObjectSelector::Name(name.clone())],
        crd::ObjectSelector::GroupVersionKind { .. }
        | crd::ObjectSelector::Kind { .. }
        | crd::ObjectSelector::ApiVersion { .. } => vec![],
        crd::ObjectSelector::Labels { labels } => vec![ObjectSelector::Labels(labels.clone())],
        crd::ObjectSelector::LabelSelector { label_selector } => {
            vec![ObjectSelector::LabelSelector(label_selector.clone())]
        }
        crd::ObjectSelector::Annotations { annotations } => {
            vec![ObjectSelector::Annotations(annotations.clone())]
        }
        crd::ObjectSelector::InNamespace { namespace } => {
            vec![ObjectSelector::Namespace(namespace.clone())]
        }
    }
}

pub(crate) fn convert_condition(
    condition: &crd::WaitTarget,
) -> Result<WaitCondition, super::Error> {
    Ok(match condition {
        crd::WaitTarget::Presence(state) => WaitCondition::Presence(match state {
            crd::ResourceState::Present => PresenceCondition::Present,
            crd::ResourceState::Absent => PresenceCondition::Absent,
        }),
        crd::WaitTarget::StatusCondition(spec) => {
            WaitCondition::StatusCondition(convert_status_condition(spec))
        }
        crd::WaitTarget::JsonPath(spec) => WaitCondition::JsonPath(JsonPathCondition {
            expression: spec.expression.clone(),
            path: JsonPath::try_from(spec.expression.as_str()).context(
                super::error::InvalidJsonPath {
                    expression: spec.expression.clone(),
                },
            )?,
        }),
    })
}

fn convert_status_condition(spec: &crd::StatusConditionSpec) -> StatusCondition {
    match spec {
        crd::StatusConditionSpec::Type(condition_type) => {
            StatusCondition::Type(condition_type.clone())
        }
        crd::StatusConditionSpec::PerResource { per_resource } => StatusCondition::PerResource(
            per_resource
                .iter()
                .map(|entry| PerResourceStatusCondition {
                    resource_type: to_kube_gvk(&entry.resource_type),
                    required_value: entry.required_value.clone(),
                })
                .collect(),
        ),
    }
}
