//! Offline registry of known client-side CRDs.
//!
//! This module is the single source of truth for which client-side CRD kinds
//! exist, how they are looked up by name, and how their YAML is rendered
//! without a cluster. The checked-in CRD generator crate consumes the same
//! registry, so generated manifests and CLI output cannot drift apart.

use crate::plugins::manifest::wait::crd::Wait;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::CustomResourceExt;

/// Signature shared by every known CRD generator.
type Generator = fn() -> CustomResourceDefinition;

/// Every known CRD generator. Add new client-side kinds here; entry names are
/// derived from the generated CRD instead of a parallel string table.
const GENERATORS: &[Generator] = &[Wait::crd];

/// Generates every known CRD paired with its lowercase kind name, sorted by
/// that name. No cluster, kubeconfig, or network access is involved.
#[must_use]
pub fn entries() -> Vec<(String, CustomResourceDefinition)> {
  let mut entries: Vec<(String, CustomResourceDefinition)> = GENERATORS
    .iter()
    .map(|generate| {
      let crd = generate();
      (crd.spec.names.kind.to_lowercase(), crd)
    })
    .collect();
  entries.sort_by(|left, right| left.0.cmp(&right.0));
  entries
}

/// Sorted lowercase kind names of every known CRD (today `["wait"]`).
#[must_use]
pub fn known_names() -> Vec<String> {
  entries().into_iter().map(|(name, _)| name).collect()
}

/// Looks up a known CRD by exact lowercase kind name: `find("wait")` matches,
/// `find("Wait")` does not.
#[must_use]
pub fn find(name: &str) -> Option<CustomResourceDefinition> {
  entries()
    .into_iter()
    .find(|(known, _)| known == name)
    .map(|(_, crd)| crd)
}

/// Serializes `crd` to YAML verbatim, ending with one trailing newline.
/// Callers neither add nor trim anything.
///
/// # Errors
///
/// Returns [`yaml_serde::Error`] when the CRD cannot be serialized.
pub fn render_yaml(crd: &CustomResourceDefinition) -> Result<String, yaml_serde::Error> {
  yaml_serde::to_string(crd)
}
