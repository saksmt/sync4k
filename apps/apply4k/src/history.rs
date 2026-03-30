use std::collections::BTreeMap;
use crate::package_path::ResolvedPath;
use crossbeam_skiplist::SkipMap;
use std::sync::Arc;
use kube::api::GroupVersionKind;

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
    pub fn get_all(&self, path: ResolvedPath) -> Vec<Arc<V>> {
        self.map
            .range(path.clone()..)
            .take_while(|entry| entry.key().start_with(path.clone()))
            .map(|entry| entry.value().clone())
            .collect()
    }
}

impl History<Vec<AppliedManifest>> {
    pub fn new() -> Self {
        Self::new_internal()
    }
}
