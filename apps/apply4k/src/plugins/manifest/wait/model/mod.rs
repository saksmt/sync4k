use crate::history::{AppliedManifest, History};
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::wait::crd;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::{DynamicObject, GroupVersionKind};
use std::collections::{HashMap, HashSet};

pub(crate) mod conditions;

#[allow(dead_code)]
#[allow(unused_imports)]
pub(crate) use conditions::{
    EvaluationResult, JsonPathCondition, PerResourceStatusCondition, PresenceCondition,
    StatusCondition, WaitCondition, WaitConditionKind,
};

/// A fully resolved wait target, ready for evaluation against cluster objects.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitTarget {
    pub(super) gvk: GroupVersionKind,
    pub(super) selectors: Vec<ObjectSelector>,
    pub(super) conditions: Vec<WaitConditionKind>,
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

    /// Returns `true` if the object matches all of this target's selectors.
    pub(crate) fn matches(&self, obj: &DynamicObject) -> bool {
        self.selectors.iter().all(|selector| selector.matches(obj))
    }

    /// Convert a CRD wait-object specification into one or more resolved internal
    /// wait targets.
    ///
    /// `Resource` targets convert directly. `PackageReference` targets are
    /// materialized by resolving the referenced path against
    /// `this_manifest_path` and reading already-applied manifests from `History`.
    #[allow(dead_code)]
    pub(crate) fn from_crd(
        history: &History,
        this_manifest_path: &ResolvedPath,
        spec: &crd::WaitObjectSpec,
    ) -> Result<Vec<WaitTarget>, crate::plugins::manifest::wait::Error> {
        match spec {
            crd::WaitObjectSpec::Resource(resource) => {
                Ok(vec![WaitTarget::from_resource(resource)?])
            }
            crd::WaitObjectSpec::PackageReference(reference) => {
                WaitTarget::materialize_from_reference(history, this_manifest_path, reference)
            }
        }
    }

    pub(crate) fn from_resource(
        resource: &crd::WaitResource,
    ) -> Result<Self, crate::plugins::manifest::wait::Error> {
        let gvk = resource.api_resource.clone();
        let selectors = resource
            .selectors
            .iter()
            .flat_map(<Vec<ObjectSelector>>::from)
            .collect();
        let conditions = convert_conditions(&resource.wait_for)?;

        Ok(Self {
            gvk,
            selectors,
            conditions,
        })
    }

    /// Materialize a `PackageReference` target into concrete `WaitTarget`
    /// objects by resolving the referenced path against the current manifest's
    /// resolved path and reading already-applied manifests from `History`.
    #[allow(dead_code)]
    fn materialize_from_reference(
        history: &History,
        this_manifest_path: &ResolvedPath,
        reference: &crd::WaitPackageReference,
    ) -> Result<Vec<WaitTarget>, crate::plugins::manifest::wait::Error> {
        let (target_path, match_by, manifest_filters) = match &reference.source {
            crd::WaitObjectRefSpec::Manifest(path) => (path, None, None),
            crd::WaitObjectRefSpec::Configured {
                package,
                match_by,
                manifest_filters,
            } => (package, match_by.as_ref(), manifest_filters.as_deref()),
        };

        let resolved_path = this_manifest_path.resolve(target_path);
        let filters = manifest_filters.unwrap_or_default();
        let conditions = convert_conditions(&reference.wait_for)?;

        let history_entries: Vec<_> = history.get_all(&resolved_path).collect();

        if history_entries.is_empty() {
            return crate::plugins::manifest::wait::error::UnresolvedReferencePath {
                path: String::from(resolved_path.clone()),
            }
            .fail();
        }

        let matched: Vec<_> = history_entries
            .iter()
            .flat_map(|manifests| manifests.iter())
            .filter(|manifest| manifest_matches(manifest, filters))
            .map(|manifest| WaitTarget::from_manifest(manifest, match_by, &conditions))
            .collect();

        if matched.is_empty() {
            return crate::plugins::manifest::wait::error::FilteredReferencePath {
                path: String::from(resolved_path.clone()),
            }
            .fail();
        }

        Ok(matched)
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
            selectors.extend(additional.iter().flat_map(<Vec<ObjectSelector>>::from));
        }

        Self {
            gvk: manifest.gvk.clone(),
            selectors,
            conditions: conditions.to_vec(),
        }
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn gvk(&self) -> GroupVersionKind {
        self.gvk.clone()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn selectors(&self) -> &[ObjectSelector] {
        &self.selectors
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn conditions(&self) -> &[WaitConditionKind] {
        &self.conditions
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn new(
        gvk: GroupVersionKind,
        selectors: Vec<ObjectSelector>,
        conditions: Vec<WaitConditionKind>,
    ) -> Self {
        Self {
            gvk,
            selectors,
            conditions,
        }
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
            ObjectSelector::LabelSelector(req) => label_selector_matches_object(req, obj),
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

fn label_selector_matches_object(req: &LabelSelectorRequirement, obj: &DynamicObject) -> bool {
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

impl From<&crd::ObjectSelector> for Vec<ObjectSelector> {
    fn from(selector: &crd::ObjectSelector) -> Self {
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
}

pub(crate) fn convert_conditions(
    conditions: &[crd::WaitTarget],
) -> Result<Vec<WaitConditionKind>, crate::plugins::manifest::wait::Error> {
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

fn manifest_matches(manifest: &AppliedManifest, filters: &[crd::ObjectSelector]) -> bool {
    filters
        .iter()
        .all(|filter| manifest_matches_filter(manifest, filter))
}

fn manifest_matches_filter(manifest: &AppliedManifest, filter: &crd::ObjectSelector) -> bool {
    match filter {
        crd::ObjectSelector::ByNamespacedName {
            api_version,
            kind,
            name,
            namespace,
        } => {
            gvk_matches(manifest, api_version, kind)
                && manifest.name == *name
                && manifest.namespace.as_deref() == Some(namespace)
        }
        crd::ObjectSelector::ByName {
            api_version,
            kind,
            name,
        } => gvk_matches(manifest, api_version, kind) && manifest.name == *name,
        crd::ObjectSelector::GroupVersionKind { api_version, kind } => {
            gvk_matches(manifest, api_version, kind)
        }
        crd::ObjectSelector::Kind { kind } => manifest.gvk.kind == *kind,
        crd::ObjectSelector::ApiVersion { api_version } => {
            api_version_matches(manifest, api_version)
        }
        crd::ObjectSelector::Labels { labels } => labels
            .iter()
            .all(|(key, value)| manifest.labels.get(key).map(String::as_str) == Some(value)),
        crd::ObjectSelector::LabelSelector { label_selector } => {
            label_selector_matches(manifest, label_selector)
        }
        crd::ObjectSelector::Annotations { annotations } => annotations
            .iter()
            .all(|(key, value)| manifest.annotations.get(key).map(String::as_str) == Some(value)),
        crd::ObjectSelector::InNamespace { namespace } => {
            manifest.namespace.as_deref() == Some(namespace)
        }
    }
}

fn gvk_matches(manifest: &AppliedManifest, api_version: &str, kind: &str) -> bool {
    api_version_of(&manifest.gvk) == api_version && manifest.gvk.kind == kind
}

fn api_version_matches(manifest: &AppliedManifest, api_version: &str) -> bool {
    api_version_of(&manifest.gvk) == api_version
}

fn api_version_of(gvk: &kube::api::GroupVersionKind) -> String {
    if gvk.group.is_empty() {
        gvk.version.clone()
    } else {
        format!("{}/{}", gvk.group, gvk.version)
    }
}

fn label_selector_matches(
    manifest: &AppliedManifest,
    requirement: &LabelSelectorRequirement,
) -> bool {
    let values = requirement.values.as_deref().unwrap_or_default();
    match requirement.operator.as_str() {
        "In" => values
            .iter()
            .any(|value| manifest.labels.get(&requirement.key).map(String::as_str) == Some(value)),
        "NotIn" => manifest
            .labels
            .get(&requirement.key)
            .map(|value| !values.contains(value))
            .unwrap_or(true),
        "Exists" => manifest.labels.contains_key(&requirement.key),
        "DoesNotExist" => !manifest.labels.contains_key(&requirement.key),
        _ => false,
    }
}
