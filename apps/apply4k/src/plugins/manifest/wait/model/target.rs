use crate::history::{AppliedManifest, History};
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::wait::crd;
use crate::plugins::manifest::wait::model::conditions::{
  EvaluationResult, WaitCondition, WaitConditionKind,
};
use crate::plugins::manifest::wait::model::history_manifest_matcher::manifest_matches;
use crate::plugins::manifest::wait::model::selector::ObjectSelector;
use kube::api::{DynamicObject, GroupVersionKind};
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
  /// status conditions or `JSONPath` checks.
  pub(crate) fn is_metadata_only(&self) -> bool {
    self
      .conditions
      .iter()
      .all(|condition| matches!(condition, WaitConditionKind::Presence(..)))
  }

  /// Evaluate all wait conditions for this target against the provided
  /// object state.
  ///
  /// `None` represents an object that does not exist (for example, a
  /// `Delete` event from a watcher). `Some(obj)` represents the current
  /// object state.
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
  pub(crate) fn from_crd(
    history: &History,
    this_manifest_path: &ResolvedPath,
    spec: &crd::WaitObjectSpec,
  ) -> Result<Vec<Self>, crate::plugins::manifest::wait::Error> {
    match spec {
      crd::WaitObjectSpec::Resource(resource) => Ok(vec![Self::from_resource(resource)?]),
      crd::WaitObjectSpec::PackageReference(reference) => {
        Self::materialize_from_reference(history, this_manifest_path, reference)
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
    let conditions = WaitConditionKind::from_manifest(&resource.wait_for)?;

    Ok(Self {
      gvk,
      selectors,
      conditions,
    })
  }

  /// Materialize a `PackageReference` target into concrete `WaitTarget`
  /// objects by resolving the referenced path against the current manifest's
  /// resolved path and reading already-applied manifests from `History`.
  fn materialize_from_reference(
    history: &History,
    this_manifest_path: &ResolvedPath,
    reference: &crd::WaitPackageReference,
  ) -> Result<Vec<Self>, crate::plugins::manifest::wait::Error> {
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
    let conditions = WaitConditionKind::from_manifest(&reference.wait_for)?;

    let history_entries: Vec<_> = history.get_all(&resolved_path).collect();

    if history_entries.is_empty() {
      return crate::plugins::manifest::wait::error::UnresolvedReferencePath {
        path: String::from(resolved_path),
      }
      .fail();
    }

    let matched: Vec<_> = history_entries
      .iter()
      .flat_map(|manifests| manifests.iter())
      .filter(|manifest| manifest_matches(manifest, filters))
      .map(|manifest| Self::from_manifest(manifest, match_by, &conditions))
      .collect();

    if matched.is_empty() {
      return crate::plugins::manifest::wait::error::FilteredReferencePath {
        path: String::from(resolved_path),
      }
      .fail();
    }

    Ok(matched)
  }

  /// Build a `WaitTarget` from an applied manifest and optional matching
  /// rules from a `PackageReference`.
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
    if match_namespace && let Some(namespace) = manifest.namespace.clone() {
      selectors.push(ObjectSelector::Namespace(namespace));
    }

    let label_keys: HashSet<_> = match_by
      .and_then(|m| m.labels.as_ref())
      .map_or_default(|labels| labels.iter().cloned().collect());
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
      .map_or_default(|annotations| annotations.iter().cloned().collect());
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
  pub(crate) fn gvk(&self) -> GroupVersionKind {
    self.gvk.clone()
  }

  #[cfg(test)]
  pub(crate) fn selectors(&self) -> &[ObjectSelector] {
    &self.selectors
  }

  #[cfg(test)]
  pub(crate) fn conditions(&self) -> &[WaitConditionKind] {
    &self.conditions
  }

  #[cfg(test)]
  pub(crate) const fn new(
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
