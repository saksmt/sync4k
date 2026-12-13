use crate::package_path::ResolvedPath;
use crossbeam_skiplist::SkipMap;
use kube::api::GroupVersionKind;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppliedManifest {
  pub gvk: GroupVersionKind,
  pub name: String,
  pub namespace: Option<String>,
  pub labels: BTreeMap<String, String>,
  pub annotations: BTreeMap<String, String>,
}

pub struct History<V = Vec<AppliedManifest>> {
  map: SkipMap<ResolvedPath, Arc<V>>,
}

impl<V: Send + Sync + 'static> History<V> {
  pub(crate) fn new_internal() -> Self {
    Self {
      map: SkipMap::new(),
    }
  }

  pub fn add(&self, path: ResolvedPath, value: V) {
    self.map.insert(path, Arc::new(value));
  }

  // should extract all descendants of the given path
  pub fn get_all(&self, path: &ResolvedPath) -> impl Iterator<Item = Arc<V>> {
    self
      .map
      .range(path.clone()..)
      .take_while(|entry| entry.key().start_with(path))
      .map(|entry| entry.value().clone())
  }
}

impl History<Vec<AppliedManifest>> {
  #[must_use]
  pub fn new() -> Self {
    Self::new_internal()
  }
}

impl Default for History<Vec<AppliedManifest>> {
  fn default() -> Self {
    Self::new()
  }
}
