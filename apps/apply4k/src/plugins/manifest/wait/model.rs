use crate::history::AppliedManifest;
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::wait::crd;
use jsonpath_rust::JsonPath;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::Value;
use snafu::ResultExt;
use std::collections::{HashMap, HashSet};

/// A fully resolved wait target, ready for evaluation against cluster objects.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitTarget {
    pub(crate) gvk: GroupVersionKind,
    pub(crate) selectors: Vec<ObjectSelector>,
    pub(crate) conditions: Vec<WaitConditionKind>,
}

impl WaitTarget {
    /// Returns `true` if this target can be satisfied using only object
    /// metadata (presence/absence). Full-object watchers are required for
    /// status conditions or JSONPath checks.
    pub(crate) fn is_metadata_only(&self) -> bool {
        self.conditions
            .iter()
            .all(|condition| matches!(condition, WaitConditionKind::Presence(..)))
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
            match condition.evaluate(object, &self.gvk) {
                EvaluationResult::Success => {}
                failure @ EvaluationResult::Failure { .. } => return failure,
            }
        }
        EvaluationResult::Success
    }

    /// Build a `WaitTarget` from an applied manifest and optional matching
    /// rules from a `PackageReference`.
    #[allow(dead_code)]
    pub(crate) fn from_manifest(
        manifest: &AppliedManifest,
        match_by: Option<&crd::WaitObjectMatchRefSpec>,
        conditions: &[WaitConditionKind],
    ) -> Self {
        let mut selectors = Vec::new();

        let match_name = match_by.and_then(|m| m.match_name).unwrap_or(true);
        let match_namespace = match_by.and_then(|m| m.match_namespace).unwrap_or(true);

        if match_name {
            selectors.push(ObjectSelector::Name(manifest.name.clone()));
        }
        #[allow(clippy::collapsible_if)]
        if match_namespace {
            if let Some(namespace) = manifest.namespace.clone() {
                selectors.push(ObjectSelector::Namespace(namespace));
            }
        }

        let label_keys: HashSet<_> = match_by
            .and_then(|m| m.labels.as_ref())
            .map(|labels| labels.iter().cloned().collect())
            .unwrap_or_default();
        let labels: HashMap<String, String> = manifest
            .labels
            .iter()
            .filter(|(key, _)| label_keys.contains(*key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !labels.is_empty() {
            selectors.push(ObjectSelector::Labels(labels));
        }

        let annotation_keys: HashSet<_> = match_by
            .and_then(|m| m.annotations.as_ref())
            .map(|annotations| annotations.iter().cloned().collect())
            .unwrap_or_default();
        let annotations: HashMap<String, String> = manifest
            .annotations
            .iter()
            .filter(|(key, _)| annotation_keys.contains(*key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !annotations.is_empty() {
            selectors.push(ObjectSelector::Annotations(annotations));
        }

        if let Some(additional) = match_by.and_then(|m| m.additional_filters.as_ref()) {
            selectors.extend(additional.iter().flat_map(convert_selector));
        }

        Self {
            gvk: manifest.gvk.clone(),
            selectors,
            conditions: conditions.to_vec(),
        }
    }

    /// Returns `true` if the object matches all of this target's selectors.
    pub(crate) fn matches(&self, obj: &DynamicObject) -> bool {
        self.selectors.iter().all(|selector| selector.matches(obj))
    }
}

impl ObjectSelector {
    /// Returns `true` if the object matches this selector.
    pub(crate) fn matches(&self, obj: &DynamicObject) -> bool {
        match self {
            ObjectSelector::Name(name) => obj.metadata.name.as_deref() == Some(name.as_str()),
            ObjectSelector::Namespace(ns) => obj.metadata.namespace.as_deref() == Some(ns.as_str()),
            ObjectSelector::Labels(labels) => labels.iter().all(|(k, v)| {
                obj.metadata
                    .labels
                    .as_ref()
                    .map(|l| l.get(k) == Some(v))
                    .unwrap_or(false)
            }),
            ObjectSelector::LabelSelector(req) => label_selector_matches(req, obj),
            ObjectSelector::Annotations(annotations) => annotations.iter().all(|(k, v)| {
                obj.metadata
                    .annotations
                    .as_ref()
                    .map(|a| a.get(k) == Some(v))
                    .unwrap_or(false)
            }),
        }
    }
}

fn label_selector_matches(req: &LabelSelectorRequirement, obj: &DynamicObject) -> bool {
    let labels = obj.metadata.labels.as_ref();
    let values = req.values.as_deref().unwrap_or_default();
    match req.operator.as_str() {
        "In" => values
            .iter()
            .any(|v| labels.map(|l| l.get(&req.key) == Some(v)).unwrap_or(false)),
        "NotIn" => labels
            .map(|l| l.get(&req.key).map(|v| !values.contains(v)).unwrap_or(true))
            .unwrap_or(true),
        "Exists" => labels.map(|l| l.contains_key(&req.key)).unwrap_or(false),
        "DoesNotExist" => labels.map(|l| !l.contains_key(&req.key)).unwrap_or(true),
        _ => false,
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

/// A condition that can be evaluated against an object's state.
pub(crate) trait WaitCondition: std::fmt::Debug + Send + Sync {
    /// Evaluate the condition against the provided object state.
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        target_gvk: &GroupVersionKind,
    ) -> EvaluationResult;
}

/// A single resolved condition that must be satisfied by a selected object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WaitConditionKind {
    Presence(PresenceCondition),
    StatusCondition(StatusCondition),
    JsonPath(JsonPathCondition),
}

impl WaitCondition for WaitConditionKind {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        match self {
            WaitConditionKind::Presence(condition) => condition.evaluate(object, target_gvk),
            WaitConditionKind::StatusCondition(condition) => condition.evaluate(object, target_gvk),
            WaitConditionKind::JsonPath(condition) => condition.evaluate(object, target_gvk),
        }
    }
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
        condition: WaitConditionKind,
        reason: String,
    },
}

impl WaitCondition for PresenceCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        _target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        match self {
            PresenceCondition::Present => {
                if object.is_some() {
                    EvaluationResult::Success
                } else {
                    EvaluationResult::Failure {
                        condition: WaitConditionKind::Presence(self.clone()),
                        reason: "object is absent".to_string(),
                    }
                }
            }
            PresenceCondition::Absent => {
                if object.is_none() {
                    EvaluationResult::Success
                } else {
                    EvaluationResult::Failure {
                        condition: WaitConditionKind::Presence(self.clone()),
                        reason: "object is present".to_string(),
                    }
                }
            }
        }
    }
}

impl WaitCondition for StatusCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        let Some(object) = object else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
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
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: "status.conditions not found".to_string(),
            };
        };

        let required_type = match self {
            StatusCondition::Type(condition_type) => Some(condition_type.as_str()),
            StatusCondition::PerResource(mapping) => mapping
                .iter()
                .find(|entry| &entry.resource_type == target_gvk)
                .map(|entry| entry.required_value.as_str()),
        };

        let Some(required_type) = required_type else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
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
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: format!("condition {required_type} is not True"),
            }
        }
    }
}

impl WaitCondition for JsonPathCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        _target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        let Some(object) = object else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::JsonPath(self.clone()),
                reason: "object is absent".to_string(),
            };
        };

        let value = match serde_json::to_value(object) {
            Ok(value) => value,
            Err(source) => {
                return EvaluationResult::Failure {
                    condition: WaitConditionKind::JsonPath(self.clone()),
                    reason: format!("failed to serialize object: {source}"),
                };
            }
        };

        let result = self.path.find(&value);
        if json_path_result_is_truthy(&result) {
            EvaluationResult::Success
        } else {
            EvaluationResult::Failure {
                condition: WaitConditionKind::JsonPath(self.clone()),
                reason: format!(
                    "JSONPath expression {} returned empty or falsy result",
                    self.expression
                ),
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
        crd::WaitObjectSpec::Resource(resource) => Ok(vec![WaitTarget::from_resource(resource)?]),
        crd::WaitObjectSpec::PackageReference(reference) => {
            plugin.materialize(this_manifest_path, reference)
        }
    }
}

impl WaitTarget {
    pub(crate) fn from_resource(resource: &crd::WaitResource) -> Result<Self, super::Error> {
        let gvk = to_kube_gvk(&resource.api_resource);
        let selectors = resource
            .selectors
            .iter()
            .flat_map(convert_selector)
            .collect();
        let conditions = convert_conditions(&resource.wait_for)?;

        Ok(Self {
            gvk,
            selectors,
            conditions,
        })
    }
}

pub(crate) fn convert_conditions(
    conditions: &[crd::WaitTarget],
) -> Result<Vec<WaitConditionKind>, super::Error> {
    let mut result: Vec<WaitConditionKind> = conditions
        .iter()
        .map(WaitConditionKind::try_from)
        .collect::<Result<Vec<_>, _>>()?;

    // Default to presence: present when no conditions are specified.
    if result.is_empty() {
        result.push(WaitConditionKind::Presence(PresenceCondition::Present));
    }

    Ok(result)
}

fn to_kube_gvk(crd_gvk: &crd::Gvk) -> GroupVersionKind {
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

impl TryFrom<&crd::WaitTarget> for WaitConditionKind {
    type Error = super::Error;

    fn try_from(condition: &crd::WaitTarget) -> Result<Self, Self::Error> {
        Ok(match condition {
            crd::WaitTarget::Presence(state) => WaitConditionKind::Presence(match state {
                crd::ResourceState::Present => PresenceCondition::Present,
                crd::ResourceState::Absent => PresenceCondition::Absent,
            }),
            crd::WaitTarget::StatusCondition(spec) => {
                WaitConditionKind::StatusCondition(StatusCondition::from(spec))
            }
            crd::WaitTarget::JsonPath(spec) => WaitConditionKind::JsonPath(JsonPathCondition {
                expression: spec.expression.clone(),
                path: JsonPath::try_from(spec.expression.as_str()).context(
                    super::error::InvalidJsonPath {
                        expression: spec.expression.clone(),
                    },
                )?,
            }),
        })
    }
}

impl From<&crd::StatusConditionSpec> for StatusCondition {
    fn from(spec: &crd::StatusConditionSpec) -> Self {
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
}
