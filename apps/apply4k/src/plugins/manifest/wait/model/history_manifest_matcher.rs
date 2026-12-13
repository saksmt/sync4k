use crate::history::AppliedManifest;
use crate::plugins::manifest::wait::crd;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;

pub(super) fn manifest_matches(
  manifest: &AppliedManifest,
  filters: &[crd::ObjectSelector],
) -> bool {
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
    crd::ObjectSelector::ApiVersion { api_version } => api_version_matches(manifest, api_version),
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
