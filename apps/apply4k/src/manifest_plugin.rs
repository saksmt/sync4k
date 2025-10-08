use crate::k8s_parse::KubeObject;
use crate::kube_package::PackageMeta;
use async_trait::async_trait;
use kube::api::GroupVersionKind;
use optfield::optfield;
use serde::Deserialize;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use futures::StreamExt;
use serde_json::Value;
use crate::configurable::Configurable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
}

#[async_trait]
pub trait ManifestPlugin {
    async fn apply(&self, manifest: KubeObject) -> Vec<KubeObject>;
}

#[async_trait]
impl <A: ManifestPlugin + Sync, B: ManifestPlugin + Sync> ManifestPlugin for (A, B) {
    async fn apply(&self, manifest: KubeObject) -> Vec<KubeObject> {
        let result = self.0.apply(manifest).await;

        futures::stream::iter(result)
            .then(|manifest| self.1.apply(manifest))
            .flat_map(|it| futures::stream::iter(it))
            .collect::<Vec<_>>().await
    }
}

#[async_trait]
impl <A: ManifestPlugin + Sync> ManifestPlugin for Vec<A> {
    async fn apply(&self, manifest: KubeObject) -> Vec<KubeObject> {
        todo!()
    }
}

pub const HASH_ANNOTATION_NAME: &str = "sync4k/apply/hash";

#[optfield(_HashingConfigUpdate, attrs, field_attrs=add(serde(default)))]
#[derive(Debug, Clone, Deserialize)]
pub struct HashingConfig {
    // format: <object>.<field>.<nested_field>, arrays are ignored
    pub ignore_spec_paths: HashMap<GroupVersionKind, Vec<String>>,
    pub ignore_labels: Vec<String>,
    pub ignore_annotations: Vec<String>,
    pub hash_annotation_name: String,
}
impl HashingConfig {
    fn apply_from(&mut self, update: &_HashingConfigUpdate) {
        if let Some(hash_annotation_name) = &update.hash_annotation_name {
            self.hash_annotation_name = hash_annotation_name.clone();
        }
        if let Some(ignore_spec_paths) = &update.ignore_spec_paths {
            for (gvk, paths) in ignore_spec_paths.iter() {
                self.ignore_spec_paths
                    .entry(gvk.clone())
                    .or_insert_with(Vec::default)
                    .extend(paths.clone());
            }
        }
        if let Some(ignore_labels) = &update.ignore_labels {
            self.ignore_labels.extend(ignore_labels.clone());
        }
        if let Some(ignore_annotations) = &update.ignore_annotations {
            self.ignore_annotations.extend(ignore_annotations.clone());
        }
    }
}
impl Default for HashingConfig {
    fn default() -> Self {
        Self {
            ignore_spec_paths: HashMap::default(),
            ignore_labels: Vec::default(),
            ignore_annotations: Vec::default(),
            hash_annotation_name: HASH_ANNOTATION_NAME.to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct HashPlugin {
    config: HashingConfig,
}
impl Default for HashPlugin {
    fn default() -> Self {
        Self {
            config: HashingConfig::default(),
        }
    }
}

impl Configurable for HashPlugin {
    fn configure(&mut self, config: &Value) -> Result<(), crate::configurable::Error> {
        let update =
            _HashingConfigUpdate::deserialize(config).map_err(|_| crate::configurable::Error::ConfigurationError())?;
        self.config.apply_from(&update);
        Ok(())
    }
}

#[async_trait]
impl ManifestPlugin for HashPlugin {
    async fn apply(&self, manifest: KubeObject) -> Vec<KubeObject> {
        let mut hasher = Box::new(xxhash_rust::xxh3::Xxh3::default());

        manifest.gvk.group.hash(&mut hasher);
        manifest.gvk.version.hash(&mut hasher);
        manifest.gvk.kind.hash(&mut hasher);

        manifest.raw_object.metadata.name.hash(&mut hasher);
        manifest.raw_object.metadata.namespace.hash(&mut hasher);

        {
            let labels = manifest
                .raw_object
                .metadata
                .labels
                .clone()
                .map(|mut labels| {
                    for ignored in self.config.ignore_labels.iter() {
                        labels.remove(ignored);
                    }
                    labels
                });
            labels.hash(&mut hasher);
        }

        {
            let annotations =
                manifest
                    .raw_object
                    .metadata
                    .annotations
                    .clone()
                    .map(|mut annotations| {
                        for ignored in self.config.ignore_annotations.iter() {
                            annotations.remove(ignored);
                        }
                        annotations
                    });
            annotations.hash(&mut hasher);
        }

        let ignored_paths = self
            .config
            .ignore_spec_paths
            .get(&manifest.gvk)
            .unwrap_or(&Vec::default())
            .iter()
            .map(|p| ".".to_owned() + p)
            .collect();
        hash(&manifest.raw_object.data, &mut hasher, &ignored_paths, "");

        let hash = hasher.finish();
        let hash = format!("{hash:x}");
        let mut manifest = manifest.clone();

        let mut annotations = manifest.raw_object.metadata.annotations.unwrap_or_default();
        annotations.insert(self.config.hash_annotation_name.clone(), hash);
        manifest.raw_object.metadata.annotations = Some(annotations);
        vec![manifest]
    }
}

fn hash(
    data: &serde_json::Value,
    hasher: &mut xxhash_rust::xxh3::Xxh3,
    ignore_paths: &Vec<String>,
    current_path: &str,
) {
    match data {
        serde_json::Value::Object(object) => {
            for (key, value) in object {
                let new_path = format!("{}.{}", current_path, key);
                if ignore_paths.iter().any(|path| *path == new_path) {
                    continue;
                }
                key.hash(hasher);
                hash(&value, hasher, ignore_paths, new_path.as_str())
            }
        }
        serde_json::Value::Array(array) => {
            // differentiate between single element arrays and non-array values
            "[".hash(hasher);
            for value in array {
                hash(value, hasher, ignore_paths, current_path)
            }
            "]".hash(hasher);
        }
        serde_json::Value::String(string) => {
            string.hash(hasher);
        }
        serde_json::Value::Number(number) => {
            number.hash(hasher);
        }
        serde_json::Value::Bool(bool) => {
            bool.hash(hasher);
        }
        serde_json::Value::Null => {
            serde_json::Value::Null.hash(hasher);
        }
    }
}
