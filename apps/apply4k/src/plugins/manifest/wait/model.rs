use crate::plugins::manifest::wait::crd;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::GroupVersionKind;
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
}

/// The outcome of evaluating a set of wait conditions against one object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EvaluationResult {
    Success,
    Failure {
        condition: WaitCondition,
        reason: String,
    },
}

/// Convert a CRD wait-object specification into one or more resolved internal
/// wait targets.
///
/// `Resource` targets convert directly. `PackageReference` targets are not yet
/// supported and will return an error.
pub(crate) fn from_crd(spec: &crd::WaitObjectSpec) -> Result<Vec<WaitTarget>, super::Error> {
    match spec {
        crd::WaitObjectSpec::Resource(resource) => Ok(vec![from_resource(resource)]),
        crd::WaitObjectSpec::PackageReference(_) => {
            super::error::UnsupportedPackageReference.fail()
        }
    }
}

fn from_resource(resource: &crd::WaitResource) -> WaitTarget {
    let gvk = to_kube_gvk(&resource.api_resource);
    let selectors = resource
        .selectors
        .iter()
        .flat_map(convert_selector)
        .collect();
    let mut conditions: Vec<WaitCondition> =
        resource.wait_for.iter().map(convert_condition).collect();

    // Default to presence: present when no conditions are specified.
    if conditions.is_empty() {
        conditions.push(WaitCondition::Presence(PresenceCondition::Present));
    }

    WaitTarget {
        gvk,
        selectors,
        conditions,
    }
}

fn to_kube_gvk(crd_gvk: &crd::GVK) -> GroupVersionKind {
    let (group, version) = crd_gvk
        .api_version
        .as_deref()
        .map(|api_version| {
            let mut parts = api_version.splitn(2, '/');
            let first = parts.next().unwrap_or("");
            match parts.next() {
                Some(version) => (first.to_string(), version.to_string()),
                None => (String::new(), first.to_string()),
            }
        })
        .unwrap_or_else(|| (String::new(), "v1".to_string()));

    GroupVersionKind::gvk(&group, &version, &crd_gvk.kind)
}

fn convert_selector(selector: &crd::ObjectSelector) -> Vec<ObjectSelector> {
    match selector {
        crd::ObjectSelector::ByNamespacedName {
            name, namespace, ..
        } => vec![
            ObjectSelector::Name(name.clone()),
            ObjectSelector::Namespace(namespace.clone()),
        ],
        crd::ObjectSelector::ByName { name, .. } => vec![ObjectSelector::Name(name.clone())],
        crd::ObjectSelector::GroupVersionKind { .. } => vec![],
        crd::ObjectSelector::Kind { .. } => vec![],
        crd::ObjectSelector::ApiVersion { .. } => vec![],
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

fn convert_condition(condition: &crd::WaitTarget) -> WaitCondition {
    match condition {
        crd::WaitTarget::Presence(state) => WaitCondition::Presence(match state {
            crd::ResourceState::Present => PresenceCondition::Present,
            crd::ResourceState::Absent => PresenceCondition::Absent,
        }),
        crd::WaitTarget::StatusCondition(spec) => {
            WaitCondition::StatusCondition(convert_status_condition(spec))
        }
        crd::WaitTarget::JsonPath(spec) => WaitCondition::JsonPath(JsonPathCondition {
            expression: spec.expression.clone(),
        }),
    }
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
