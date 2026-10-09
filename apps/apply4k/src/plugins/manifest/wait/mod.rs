use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use futures::{Stream, TryStreamExt};
use kube::api::DynamicObject;
use kube::core::dynamic::ParseDynamicObjectError;
use kube::runtime::WatchStreamExt;
use snafu::IntoError;
use snafu::prelude::*;
use std::collections::{HashMap, HashSet};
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
    #[snafu(display("Referenced path has no applied manifests: {path}"))]
    UnresolvedReferencePath { path: String, backtrace: Backtrace },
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
    #[snafu(display("Wait orchestration is not implemented: {details}"))]
    NotYetImplemented {
        details: String,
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
        manifest_file_path: ResolvedPath,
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
            .map(|spec| model::from_crd(self, &manifest_file_path, spec))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();

        let (_metadata_based, _complex): (Vec<_>, Vec<_>) =
            targets.iter().partition(|target| target.is_metadata_only());

        // Phase 4 materializes PackageReference targets; Phase 5 will
        // orchestrate the global timeout and watcher lifecycle. Returning an
        // explicit error keeps production code from panicking while tests
        // exercise the materialization and watcher helper functions below.
        error::NotYetImplemented {
            details: "Wait plugin target orchestration not yet implemented".to_string(),
        }
        .fail()
    }
}

#[cfg(test)]
impl<'a> WaitPlugin<'a> {
    pub(crate) fn new_for_test(
        history: &'a History,
        discovery: &'a ApiDefinitions,
    ) -> WaitPlugin<'a> {
        // `kube::Client::try_from` needs a Tokio reactor context. Create a
        // dedicated runtime, build the client inside it, and leak the runtime
        // so the client's internal tower buffer remains valid for the plugin
        // lifetime. This is only used in unit tests.
        let runtime: &'static tokio::runtime::Runtime =
            Box::leak(Box::new(tokio::runtime::Runtime::new().unwrap()));
        let config = kube::Config::new("http://localhost:1".parse().unwrap());
        let kube = runtime.block_on(async { kube::Client::try_from(config).unwrap() });
        WaitPlugin {
            kube,
            discovery,
            history,
        }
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

    /// Materialize a `PackageReference` target into concrete `WaitTarget`
    /// objects by resolving the referenced path against the current manifest's
    /// resolved path and reading already-applied manifests from `History`.
    #[allow(dead_code)]
    fn materialize(
        &self,
        this_manifest_path: &ResolvedPath,
        reference: &crd::WaitPackageReference,
    ) -> Result<Vec<model::WaitTarget>, Error> {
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
        let conditions = model::convert_conditions(&reference.wait_for)?;

        let history_entries: Vec<_> = self.history.get_all(&resolved_path).collect();
        let matched: Vec<_> = history_entries
            .iter()
            .flat_map(|manifests| manifests.iter())
            .filter(|manifest| manifest_matches(manifest, filters))
            .map(|manifest| build_target_from_manifest(manifest, match_by, &conditions))
            .collect();

        if matched.is_empty() {
            return error::UnresolvedReferencePath {
                path: resolved_path_to_string(&resolved_path),
            }
            .fail();
        }

        Ok(matched)
    }
}

fn build_target_from_manifest(
    manifest: &AppliedManifest,
    match_by: Option<&crd::WaitObjectMatchRefSpec>,
    conditions: &[model::WaitCondition],
) -> model::WaitTarget {
    let mut selectors = Vec::new();

    let match_name = match_by.and_then(|m| m.match_name).unwrap_or(true);
    let match_namespace = match_by.and_then(|m| m.match_namespace).unwrap_or(true);

    if match_name {
        selectors.push(model::ObjectSelector::Name(manifest.name.clone()));
    }
    if match_namespace {
        if let Some(namespace) = manifest.namespace.clone() {
            selectors.push(model::ObjectSelector::Namespace(namespace));
        }
    }

    // Only emit a label selector when at least one requested key exists on the
    // manifest. If `match_by.labels` requests keys the manifest does not have,
    // those keys are silently omitted; when none remain, no label selector is
    // produced. This keeps generated selectors from matching every object in the
    // API because of an empty label map.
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
        selectors.push(model::ObjectSelector::Labels(labels));
    }

    // Same silent-omission rule as labels: absent annotation keys are dropped,
    // and if nothing remains no annotation selector is generated.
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
        selectors.push(model::ObjectSelector::Annotations(annotations));
    }

    if let Some(additional) = match_by.and_then(|m| m.additional_filters.as_ref()) {
        selectors.extend(additional.iter().flat_map(model::convert_selector));
    }

    model::WaitTarget {
        gvk: manifest.gvk.clone(),
        selectors,
        conditions: conditions.to_vec(),
    }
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
    let (group, version) = parse_api_version(api_version);
    manifest.gvk.group == group && manifest.gvk.version == version && manifest.gvk.kind == kind
}

fn api_version_matches(manifest: &AppliedManifest, api_version: &str) -> bool {
    let (group, version) = parse_api_version(api_version);
    manifest.gvk.group == group && manifest.gvk.version == version
}

fn parse_api_version(api_version: &str) -> (String, String) {
    let mut parts = api_version.splitn(2, '/');
    let first = parts.next().unwrap_or("");
    match parts.next() {
        Some(version) => (first.to_string(), version.to_string()),
        None => (String::new(), first.to_string()),
    }
}

fn label_selector_matches(
    manifest: &AppliedManifest,
    requirement: &k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement,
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

fn resolved_path_to_string(path: &ResolvedPath) -> String {
    path.0
        .iter()
        .map(|element| element.0.as_str())
        .collect::<Vec<_>>()
        .join("/")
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
        // `Init` and `InitDone` carry no object data, so annotation filters
        // cannot be evaluated. Passing them through lets the watcher finish
        // its initial listing and report readiness; object-level filtering is
        // applied to every `Apply`/`Delete`/`InitApply` event that follows.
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
