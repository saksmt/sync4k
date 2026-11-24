use crate::api_definitions::ApiDefinitions;
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::Configurable;
use crate::plugins::manifest::ManifestPlugin;
use crate::plugins::manifest::hashing::HASH_ANNOTATION_NAME;

use async_trait::async_trait;
use optfield::optfield;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone)]
pub struct SkipAlreadyAppliedPlugin<'a> {
    kube: kube::Client,
    discovery: &'a ApiDefinitions,
    config: SkipAlreadyAppliedConfig,
}

impl<'a> SkipAlreadyAppliedPlugin<'a> {
    pub fn new_default(client: kube::Client, discovery: &'a ApiDefinitions) -> Self {
        Self {
            kube: client,
            discovery,
            config: SkipAlreadyAppliedConfig::default(),
        }
    }

    pub fn new(
        client: kube::Client,
        discovery: &'a ApiDefinitions,
        config: SkipAlreadyAppliedConfig,
    ) -> Self {
        Self {
            kube: client,
            discovery,
            config,
        }
    }
}

#[async_trait]
impl<'a> ManifestPlugin for SkipAlreadyAppliedPlugin<'a> {
    type Error = kube::Error;

    async fn apply(
        &self,
        manifest: KubeObject,
        _manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, kube::Error> {
        let gvk = &manifest.gvk;
        let manifest_meta = &manifest.raw_object.metadata;
        if let Some(name) = &manifest_meta.name {
            let (api, scope) = self.discovery.resolve_gvk(&gvk).await.unzip();
            let api = api.unwrap_or(kube::api::ApiResource::from_gvk(gvk));
            let scope = scope.ok_or(kube::Error::Discovery(
                kube::error::DiscoveryError::MissingApiGroup(gvk.group.clone()),
            ))?;

            let api: kube::api::Api<kube::api::DynamicObject> =
                match (scope, &manifest_meta.namespace) {
                    (kube::discovery::Scope::Cluster, _) => {
                        kube::api::Api::all_with(self.kube.clone(), &api)
                    }
                    (_, Some(ns)) => {
                        kube::api::Api::namespaced_with(self.kube.clone(), ns.as_str(), &api)
                    }
                    (_, None) => kube::api::Api::default_namespaced_with(self.kube.clone(), &api),
                };

            let in_cluster = match api.get_metadata(name.as_str()).await {
                Ok(obj) => obj,
                Err(kube::Error::Api(reason))
                    if reason.reason == "NotFound" || reason.code == 404 =>
                {
                    return Ok(vec![manifest]);
                }
                Err(e) => return Err(e),
            };

            let empty = BTreeMap::new();
            match (&in_cluster.metadata.labels, &manifest_meta.labels) {
                (None, None) => (),
                (in_cluster_labels, manifest_labels) => {
                    let in_cluster_labels = in_cluster_labels.as_ref().unwrap_or(&empty);
                    let manifest_labels = manifest_labels.as_ref().unwrap_or(&empty);
                    for label in self.config.compare_labels.iter() {
                        if in_cluster_labels.get(label) != manifest_labels.get(label) {
                            return Ok(vec![manifest]);
                        }
                    }
                }
            }

            match (&in_cluster.metadata.annotations, &manifest_meta.annotations) {
                (None, None) => (),
                (in_cluster_annotations, manifest_annotations) => {
                    let in_cluster_annotations = in_cluster_annotations.as_ref().unwrap_or(&empty);
                    let manifest_annotations = manifest_annotations.as_ref().unwrap_or(&empty);
                    for annotation in self.config.compare_annotations.iter() {
                        if in_cluster_annotations.get(annotation)
                            != manifest_annotations.get(annotation)
                        {
                            return Ok(vec![manifest]);
                        }
                    }
                }
            }

            Ok(Vec::default())
        } else {
            Ok(vec![manifest])
        }
    }
}

#[optfield(_SkipAlreadyAppliedConfigUpdate, attrs, field_attrs=add(serde(default)))]
#[derive(Clone, Debug, Deserialize)]
pub struct SkipAlreadyAppliedConfig {
    compare_labels: Vec<String>,
    compare_annotations: Vec<String>,
}
impl SkipAlreadyAppliedConfig {
    // todo: should this be additive for vec-s?
    // todo: namespacing? - debatable if that should be implemented at all
    fn apply_from(&mut self, update: &_SkipAlreadyAppliedConfigUpdate) {
        if let Some(compare_labels) = &update.compare_labels {
            self.compare_labels = compare_labels.clone();
        }
        if let Some(compare_annotations) = &update.compare_annotations {
            self.compare_annotations = compare_annotations.clone();
        }
    }
}
impl Default for SkipAlreadyAppliedConfig {
    fn default() -> Self {
        Self {
            compare_annotations: vec![HASH_ANNOTATION_NAME.to_string()],
            compare_labels: vec![],
        }
    }
}

impl<'a> Configurable for SkipAlreadyAppliedPlugin<'a> {
    fn configure(
        &mut self,
        config: &serde_json::Value,
    ) -> Result<(), crate::plugins::configurable::Error> {
        let update = _SkipAlreadyAppliedConfigUpdate::deserialize(config)?;
        self.config.apply_from(&update);
        Ok(())
    }
}
