use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::{RelativePath, ResolvedPath};
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use futures::{Stream, TryStreamExt};
use kube::api::DynamicObject;
use kube::core::dynamic::ParseDynamicObjectError;
use kube::runtime::WatchStreamExt;
use snafu::IntoError;
use snafu::prelude::*;
use std::collections::HashMap;
use std::pin::Pin;

pub mod crd;
pub(crate) mod model;

#[derive(Debug, Snafu)]
#[snafu(module, context(suffix(false)))]
pub enum Error {
    #[snafu(display("Kube API error: {source:?}"))]
    KubeApi {
        source: kube::Error,
        backtrace: Backtrace,
    },
    #[snafu(display("Failed to parse wait manifest in {source_document_name}: {source:?}"))]
    Parse {
        source: ParseDynamicObjectError,
        backtrace: Backtrace,
        source_document_name: String,
    },
    #[snafu(display("PackageReference wait targets are not yet supported"))]
    UnsupportedPackageReference { backtrace: Backtrace },
    #[snafu(display("Failed to parse JSONPath expression {expression}: {source:?}"))]
    InvalidJsonPath {
        source: jsonpath_rust::JsonPathParserError,
        expression: String,
        backtrace: Backtrace,
    },
    #[snafu(display("Failed to resolve GVK {gvk:?}"))]
    Discovery {
        gvk: kube::api::GroupVersionKind,
        backtrace: Backtrace,
    },
    #[snafu(display("Watcher error: {source:?}"))]
    Watcher {
        source: Box<kube::runtime::watcher::Error>,
        backtrace: Backtrace,
    },
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct WaitPlugin<'a> {
    kube: kube::Client,
    discovery: &'a ApiDefinitions,
    history: &'a History,
}

#[async_trait]
impl ManifestPlugin for WaitPlugin<'_> {
    type Error = Error;

    async fn apply(
        &self,
        manifest: KubeObject,
        _manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, Self::Error> {
        if crd::gvk() != &manifest.gvk {
            return Ok(Vec::default());
        }

        let wait_cr = manifest
            .raw_object
            .try_parse::<crd::Wait>()
            .context(error::Parse {
                source_document_name: manifest.source_document_name,
            })?
            .spec;

        let targets: Vec<_> = wait_cr
            .objects
            .0
            .iter()
            .map(model::from_crd)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();

        let (_metadata_based, _complex): (Vec<_>, Vec<_>) =
            targets.iter().partition(|target| target.is_metadata_only());

        // Phase 4 will materialize PackageReference targets and Phase 5 will
        // orchestrate the global timeout. For now, the watcher construction
        // helpers below are used directly by unit tests.
        todo!()
    }
}

impl WaitPlugin<'_> {
    /// Build a watcher stream for a single resolved `WaitTarget`.
    ///
    /// The stream emits `watcher::Event<DynamicObject>` so that callers can
    /// evaluate conditions against both metadata-only and full-object targets
    /// using the same representation. For metadata-only targets the data field
    /// of the dynamic object is empty, which is sufficient for presence/absence
    /// checks.
    #[allow(dead_code)]
    pub(crate) async fn watch_target(
        &self,
        target: &model::WaitTarget,
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        let (api_resource, scope) =
            self.discovery
                .resolve_gvk(&target.gvk)
                .await
                .ok_or_else(|| {
                    error::Discovery {
                        gvk: target.gvk.clone(),
                    }
                    .build()
                })?;

        // The watcher is scoped to a single namespace, so only the first
        // namespace selector is honoured. Multiple namespace selectors on the
        // same target are ambiguous and are not validated here.
        let namespace = target.selectors.iter().find_map(|selector| match selector {
            model::ObjectSelector::Namespace(ns) => Some(ns.as_str()),
            _ => None,
        });

        let api = build_dynamic_api(self.kube.clone(), &api_resource, scope, namespace);
        let config = build_watcher_config(&target.selectors);

        let annotation_filters = extract_annotation_filters(&target.selectors);

        let stream: Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        > = if target.is_metadata_only() {
            Box::pin(
                kube::runtime::metadata_watcher(api, config)
                    .default_backoff()
                    .map_ok(map_metadata_event)
                    .map_err(|source| error::Watcher.into_error(Box::new(source))),
            )
        } else {
            Box::pin(
                kube::runtime::watcher(api, config)
                    .default_backoff()
                    .map_err(|source| error::Watcher.into_error(Box::new(source))),
            )
        };

        Ok(Box::pin(stream.try_filter(move |event| {
            futures::future::ready(event_matches_annotations(event, &annotation_filters))
        })))
    }

    /// Phase 4 placeholder for materializing a `PackageReference` target into
    /// concrete `WaitTarget` objects by resolving the referenced manifest.
    #[allow(dead_code)]
    fn materialize(
        &self,
        _this_manifest_path: &ResolvedPath,
        _target_manifest_file_path: &RelativePath,
        _take_from_original: &crd::WaitObjectMatchRefSpec,
        _filter_manifests: Option<&[crd::ObjectSelector]>,
        _conditions: &[crd::WaitTarget],
    ) -> Vec<model::WaitTarget> {
        todo!()
    }
}

/// Phase 4 placeholder for applying manifest filters to an `AppliedManifest`.
#[allow(dead_code)]
fn manifest_matches(_manifest: &AppliedManifest, _filters: &[crd::ObjectSelector]) -> bool {
    todo!()
}

#[allow(dead_code)]
fn build_dynamic_api(
    client: kube::Client,
    api_resource: &kube::api::ApiResource,
    scope: kube::discovery::Scope,
    namespace: Option<&str>,
) -> kube::api::Api<DynamicObject> {
    match (scope, namespace) {
        (kube::discovery::Scope::Cluster, _) => kube::api::Api::all_with(client, api_resource),
        (_, Some(ns)) => kube::api::Api::namespaced_with(client, ns, api_resource),
        (_, None) => kube::api::Api::default_namespaced_with(client, api_resource),
    }
}

#[allow(dead_code)]
pub(crate) fn build_watcher_config(
    selectors: &[model::ObjectSelector],
) -> kube::runtime::watcher::Config {
    let mut config = kube::runtime::watcher::Config::default();
    let mut label_parts = Vec::new();
    let mut field_parts = Vec::new();
    let mut name_added = false;

    for selector in selectors {
        match selector {
            model::ObjectSelector::Name(name) => {
                // Kubernetes field selectors do not support duplicate
                // `metadata.name` fields. Only the first name is used.
                if !name_added {
                    field_parts.push(format!("metadata.name={name}"));
                    name_added = true;
                }
            }
            model::ObjectSelector::Namespace(_) => {
                // Namespace scope is handled when building the API, not via
                // field selectors.
            }
            model::ObjectSelector::Labels(labels) => {
                let part = labels
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join(",");
                if !part.is_empty() {
                    label_parts.push(part);
                }
            }
            model::ObjectSelector::LabelSelector(req) => {
                if let Some(part) = convert_label_selector_requirement(req) {
                    label_parts.push(part);
                }
            }
            model::ObjectSelector::Annotations(_) => {
                // Annotations cannot be expressed as server-side label or field
                // selectors. They are filtered client-side in `watch_target`.
            }
        }
    }

    if !label_parts.is_empty() {
        config = config.labels(&label_parts.join(","));
    }
    if !field_parts.is_empty() {
        config = config.fields(&field_parts.join(","));
    }

    config
}

#[allow(dead_code)]
fn convert_label_selector_requirement(
    req: &k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement,
) -> Option<String> {
    match req.operator.as_str() {
        "In" => {
            let values = req.values.as_deref().unwrap_or_default();
            if values.is_empty() {
                // An empty `In` value set matches nothing. Kubernetes rejects
                // `key in ()`, so express the empty set as a contradiction.
                return Some(format!("{},!{}", req.key, req.key));
            }
            Some(format!("{} in ({})", req.key, values.join(", ")))
        }
        "NotIn" => {
            let values = req.values.as_deref().unwrap_or_default();
            if values.is_empty() {
                // An empty `NotIn` value set semantically matches everything.
                // Kubernetes rejects `key notin ()`, so omit the requirement.
                return None;
            }
            Some(format!("{} notin ({})", req.key, values.join(", ")))
        }
        "Exists" => Some(req.key.clone()),
        "DoesNotExist" => Some(format!("!{}", req.key)),
        _ => None,
    }
}

#[allow(dead_code)]
fn extract_annotation_filters(selectors: &[model::ObjectSelector]) -> HashMap<String, String> {
    selectors
        .iter()
        .filter_map(|selector| match selector {
            model::ObjectSelector::Annotations(annotations) => Some(annotations),
            _ => None,
        })
        .flat_map(|annotations| annotations.iter())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[allow(dead_code)]
pub(crate) fn event_matches_annotations(
    event: &kube::runtime::watcher::Event<DynamicObject>,
    required_annotations: &HashMap<String, String>,
) -> bool {
    if required_annotations.is_empty() {
        return true;
    }

    let metadata = match event {
        kube::runtime::watcher::Event::Apply(obj)
        | kube::runtime::watcher::Event::Delete(obj)
        | kube::runtime::watcher::Event::InitApply(obj) => &obj.metadata,
        kube::runtime::watcher::Event::Init | kube::runtime::watcher::Event::InitDone => {
            return true;
        }
    };

    annotations_match(&metadata.annotations, required_annotations)
}

#[allow(dead_code)]
fn annotations_match(
    actual: &Option<std::collections::BTreeMap<String, String>>,
    required: &HashMap<String, String>,
) -> bool {
    let Some(actual) = actual else {
        return required.is_empty();
    };
    required
        .iter()
        .all(|(key, value)| actual.get(key).map(String::as_str) == Some(value.as_str()))
}

#[allow(dead_code)]
fn map_metadata_event(
    event: kube::runtime::watcher::Event<kube::core::PartialObjectMeta<DynamicObject>>,
) -> kube::runtime::watcher::Event<DynamicObject> {
    match event {
        kube::runtime::watcher::Event::Apply(partial) => {
            kube::runtime::watcher::Event::Apply(partial_to_dynamic(partial))
        }
        kube::runtime::watcher::Event::Delete(partial) => {
            kube::runtime::watcher::Event::Delete(partial_to_dynamic(partial))
        }
        kube::runtime::watcher::Event::InitApply(partial) => {
            kube::runtime::watcher::Event::InitApply(partial_to_dynamic(partial))
        }
        kube::runtime::watcher::Event::Init => kube::runtime::watcher::Event::Init,
        kube::runtime::watcher::Event::InitDone => kube::runtime::watcher::Event::InitDone,
    }
}

#[allow(dead_code)]
fn partial_to_dynamic(partial: kube::core::PartialObjectMeta<DynamicObject>) -> DynamicObject {
    DynamicObject {
        types: partial.types,
        metadata: partial.metadata,
        data: serde_json::Value::Object(serde_json::Map::default()),
    }
}
