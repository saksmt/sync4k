use async_trait::async_trait;
use kube::api::GroupVersionKind;
use optfield::optfield;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::Configurable;
use crate::plugins::manifest::ManifestPlugin;

pub const HASH_ANNOTATION_NAME: &str = "apply.sync4k/hash";

#[derive(Clone, Debug)]
pub struct HashingPlugin {
    config: HashingConfig,
}
impl Default for HashingPlugin {
    fn default() -> Self {
        Self {
            config: HashingConfig::default(),
        }
    }
}

#[async_trait]
impl ManifestPlugin for HashingPlugin {
    type Error = !;

    async fn apply(
        &self,
        manifest: KubeObject,
        _manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, !> {
        let mut hasher = Box::new(xxhash_rust::xxh3::Xxh3::default());

        manifest.gvk.group.hash(&mut hasher);
        manifest.gvk.version.hash(&mut hasher);
        manifest.gvk.kind.hash(&mut hasher);

        manifest.raw_object.metadata.name.hash(&mut hasher);
        manifest.raw_object.metadata.namespace.hash(&mut hasher);

        {
            let labels = &manifest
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
                &manifest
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
        let mut manifest = manifest;

        let mut annotations = manifest.raw_object.metadata.annotations.unwrap_or_default();
        annotations.insert(self.config.hash_annotation_name.clone(), hash);
        manifest.raw_object.metadata.annotations = Some(annotations);
        Ok(vec![manifest])
    }
}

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

fn hash(
    data: &Value,
    hasher: &mut xxhash_rust::xxh3::Xxh3,
    ignore_paths: &Vec<String>,
    current_path: &str,
) {
    match data {
        Value::Object(object) => {
            for (key, value) in object {
                let new_path = format!("{}.{}", current_path, key);
                if ignore_paths.iter().any(|path| *path == new_path) {
                    continue;
                }
                key.hash(hasher);
                hash(&value, hasher, ignore_paths, new_path.as_str())
            }
        }
        Value::Array(array) => {
            // differentiate between single element arrays and non-array values
            "[".hash(hasher);
            for value in array {
                hash(value, hasher, ignore_paths, current_path)
            }
            "]".hash(hasher);
        }
        Value::String(string) => {
            string.hash(hasher);
        }
        Value::Number(number) => {
            number.hash(hasher);
        }
        Value::Bool(bool) => {
            bool.hash(hasher);
        }
        Value::Null => {
            Value::Null.hash(hasher);
        }
    }
}

impl Configurable for HashingPlugin {
    fn configure(&mut self, config: &Value) -> Result<(), crate::plugins::configurable::Error> {
        let update = _HashingConfigUpdate::deserialize(config)?;
        self.config.apply_from(&update);
        Ok(())
    }
}
