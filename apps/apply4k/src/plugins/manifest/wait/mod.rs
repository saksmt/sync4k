use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::configurable::NoConfig;
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use futures::{Stream, TryStreamExt};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::DynamicObject;
use kube::core::dynamic::ParseDynamicObjectError;
use kube::runtime::WatchStreamExt;
use snafu::IntoError;
use snafu::prelude::*;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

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
    #[snafu(display("Wait timed out after {timeout:?}; {pending_count} target(s) still pending"))]
    Timeout {
        timeout: Duration,
        pending_count: usize,
        pending: Vec<PendingTarget>,
        backtrace: Backtrace,
    },
    #[snafu(display("Watcher stream closed before all targets were satisfied"))]
    StreamClosed {
        pending: Vec<PendingTarget>,
        backtrace: Backtrace,
    },
    #[snafu(display("Internal wait plugin error: {message}"))]
    Internal {
        message: String,
        backtrace: Backtrace,
    },
}

/// A wait target that has not yet been satisfied, together with the most
/// recent object state observed for it (if any).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct PendingTarget {
    pub(crate) target: model::WaitTarget,
    pub last_state: Option<DynamicObject>,
    pub(crate) matching_objects: HashSet<String>,
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct WaitPlugin<'a> {
    driver: Arc<dyn WatchDriver + Send + Sync + 'a>,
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

        // `Timeout` deserializes via `try_from = "&str"`, which
        // `serde_json::from_value` cannot satisfy for owned strings. Parse from
        // a JSON string so the deserializer can borrow the timeout value.
        let raw_json = serde_json::to_string(&manifest.raw_object)
            .map_err(ParseDynamicObjectError::from)
            .context(error::Parse {
                source_document_name: manifest.source_document_name.clone(),
            })?;
        let wait_cr = serde_json::from_str::<crd::Wait>(&raw_json)
            .map_err(ParseDynamicObjectError::from)
            .context(error::Parse {
                source_document_name: manifest.source_document_name.clone(),
            })?
            .spec;

        let timeout: Duration = wait_cr.timeout.into();

        let targets: Vec<_> = wait_cr
            .objects
            .0
            .iter()
            .map(|spec| model::from_crd(self, &manifest_file_path, spec))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();

        self.wait_all(timeout, targets).await?;
        Ok(Vec::default())
    }
}

impl<'a> NoConfig for WaitPlugin<'a> {}

#[allow(dead_code)]
impl<'a> WaitPlugin<'a> {
    pub fn new(kube: kube::Client, discovery: &'a ApiDefinitions, history: &'a History) -> Self {
        Self {
            driver: Arc::new(KubeWatchDriver { kube, discovery }),
            history,
        }
    }
}

#[cfg(test)]
impl<'a> WaitPlugin<'a> {
    pub(crate) fn new_for_test(
        history: &'a History,
        _discovery: &'a ApiDefinitions,
    ) -> WaitPlugin<'a> {
        Self::new_with_driver(history, Arc::new(NoOpWatchDriver))
    }

    pub(crate) fn new_with_driver(
        history: &'a History,
        driver: Arc<dyn WatchDriver + Send + Sync + 'a>,
    ) -> WaitPlugin<'a> {
        WaitPlugin { driver, history }
    }
}

#[allow(dead_code)]
impl WaitPlugin<'_> {
    /// Wait until every resolved target satisfies its conditions, running one
    /// watcher per `(GVK, namespace)` group concurrently under a single
    /// timeout.
    pub(crate) async fn wait_all(
        &self,
        timeout: Duration,
        targets: Vec<model::WaitTarget>,
    ) -> Result<(), Error> {
        let groups = group_targets(&targets);
        let pending: Arc<tokio::sync::Mutex<HashMap<GroupKey, Vec<PendingTarget>>>> =
            Arc::new(tokio::sync::Mutex::new(
                groups
                    .into_iter()
                    .map(|(key, group_targets)| {
                        (
                            key,
                            group_targets
                                .into_iter()
                                .map(|target| PendingTarget {
                                    target,
                                    last_state: None,
                                    matching_objects: HashSet::new(),
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            ));

        let driver = &*self.driver;
        let tasks: Vec<_> = {
            let guard = pending.lock().await;
            guard
                .keys()
                .cloned()
                .map(|key| {
                    let pending = Arc::clone(&pending);
                    async move {
                        let group_targets = {
                            let guard = pending.lock().await;
                            guard
                                .get(&key)
                                .ok_or_else(|| {
                                    error::Internal {
                                        message: format!("wait group for {key:?} not found"),
                                    }
                                    .build()
                                })?
                                .iter()
                                .map(|p| p.target.clone())
                                .collect::<Vec<_>>()
                        };

                        let mut stream = driver
                            .watch_group(&key.gvk, key.namespace.as_deref(), &group_targets)
                            .await?;

                        loop {
                            match stream.try_next().await? {
                                Some(event) => {
                                    let mut guard = pending.lock().await;
                                    let group = guard.get_mut(&key).ok_or_else(|| {
                                        error::Internal {
                                            message: format!(
                                                "wait group for {key:?} disappeared during watch"
                                            ),
                                        }
                                        .build()
                                    })?;
                                    update_group(group, Some(&event));
                                    if group.is_empty() {
                                        guard.remove(&key);
                                        return Ok(());
                                    }
                                }
                                None => {
                                    let guard = pending.lock().await;
                                    let group = guard.get(&key).ok_or_else(|| {
                                        error::Internal {
                                            message: format!(
                                                "wait group for {key:?} disappeared during watch"
                                            ),
                                        }
                                        .build()
                                    })?;
                                    let pending_targets = group.clone();
                                    return error::StreamClosed {
                                        pending: pending_targets,
                                    }
                                    .fail();
                                }
                            }
                        }
                    }
                })
                .collect()
        };

        match tokio::time::timeout(timeout, futures::future::try_join_all(tasks)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                let remaining: Vec<_> = pending.lock().await.values().flatten().cloned().collect();
                error::Timeout {
                    timeout,
                    pending_count: remaining.len(),
                    pending: remaining,
                }
                .fail()
            }
        }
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

#[derive(Debug, Clone, Hash, Eq, PartialEq)]
struct GroupKey {
    gvk: kube::api::GroupVersionKind,
    namespace: Option<String>,
}

fn group_key(target: &model::WaitTarget) -> GroupKey {
    let namespace = target.selectors.iter().find_map(|selector| match selector {
        model::ObjectSelector::Namespace(ns) => Some(ns.clone()),
        _ => None,
    });
    GroupKey {
        gvk: target.gvk.clone(),
        namespace,
    }
}

fn group_targets(targets: &[model::WaitTarget]) -> HashMap<GroupKey, Vec<model::WaitTarget>> {
    let mut groups: HashMap<GroupKey, Vec<model::WaitTarget>> = HashMap::new();
    for target in targets {
        groups
            .entry(group_key(target))
            .or_default()
            .push(target.clone());
    }
    groups
}

fn update_group(
    group: &mut Vec<PendingTarget>,
    event: Option<&kube::runtime::watcher::Event<DynamicObject>>,
) {
    let Some(event) = event else {
        return;
    };

    let (obj, exists) = match event {
        kube::runtime::watcher::Event::Apply(obj)
        | kube::runtime::watcher::Event::InitApply(obj) => (Some(obj), true),
        kube::runtime::watcher::Event::Delete(obj) => (Some(obj), false),
        kube::runtime::watcher::Event::Init | kube::runtime::watcher::Event::InitDone => return,
    };

    let Some(obj) = obj else {
        return;
    };
    let name = obj.metadata.name.as_deref().unwrap_or("");

    let mut i = 0;
    while i < group.len() {
        if target_matches_object(&group[i].target, obj) {
            if exists {
                group[i].matching_objects.insert(name.to_string());
                group[i].last_state = Some(obj.clone());
                if group[i].target.evaluate(Some(obj)) == model::EvaluationResult::Success {
                    group.remove(i);
                    continue;
                }
            } else {
                // Track matching object names so that `Absent` conditions are
                // only satisfied when no matching object remains.
                let had_any = !group[i].matching_objects.is_empty();
                group[i].matching_objects.remove(name);
                if had_any && group[i].matching_objects.is_empty() {
                    group[i].last_state = None;
                    if group[i].target.evaluate(None) == model::EvaluationResult::Success {
                        group.remove(i);
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
}

fn target_matches_object(target: &model::WaitTarget, obj: &DynamicObject) -> bool {
    target.selectors.iter().all(|selector| match selector {
        model::ObjectSelector::Name(name) => obj.metadata.name.as_deref() == Some(name.as_str()),
        model::ObjectSelector::Namespace(ns) => {
            obj.metadata.namespace.as_deref() == Some(ns.as_str())
        }
        model::ObjectSelector::Labels(labels) => labels.iter().all(|(k, v)| {
            obj.metadata
                .labels
                .as_ref()
                .map(|l| l.get(k) == Some(v))
                .unwrap_or(false)
        }),
        model::ObjectSelector::LabelSelector(req) => label_selector_matches_object(req, obj),
        model::ObjectSelector::Annotations(annotations) => annotations.iter().all(|(k, v)| {
            obj.metadata
                .annotations
                .as_ref()
                .map(|a| a.get(k) == Some(v))
                .unwrap_or(false)
        }),
    })
}

fn label_selector_matches_object(req: &LabelSelectorRequirement, obj: &DynamicObject) -> bool {
    let labels = obj.metadata.labels.as_ref();
    let values = req.values.as_deref().unwrap_or_default();
    match req.operator.as_str() {
        "In" => values
            .iter()
            .any(|v| labels.map(|l| l.get(&req.key) == Some(v)).unwrap_or(false)),
        "NotIn" => labels
            .map(|l| l.get(&req.key).map(|v| !values.contains(v)).unwrap_or(true))
            .unwrap_or(true),
        "Exists" => labels.map(|l| l.contains_key(&req.key)).unwrap_or(false),
        "DoesNotExist" => labels.map(|l| !l.contains_key(&req.key)).unwrap_or(true),
        _ => false,
    }
}

#[async_trait]
pub(crate) trait WatchDriver: Send + Sync {
    async fn watch_group(
        &self,
        gvk: &kube::api::GroupVersionKind,
        namespace: Option<&str>,
        targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    >;
}

#[allow(dead_code)]
struct KubeWatchDriver<'a> {
    kube: kube::Client,
    discovery: &'a ApiDefinitions,
}

#[async_trait]
impl<'a> WatchDriver for KubeWatchDriver<'a> {
    async fn watch_group(
        &self,
        gvk: &kube::api::GroupVersionKind,
        namespace: Option<&str>,
        targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        let (api_resource, scope) = self
            .discovery
            .resolve_gvk(gvk)
            .await
            .ok_or_else(|| error::Discovery { gvk: gvk.clone() }.build())?;

        let api = build_dynamic_api(self.kube.clone(), &api_resource, scope, namespace);
        let config = build_group_watcher_config(targets);

        let metadata_only = targets.iter().all(|t| t.is_metadata_only());

        let stream: Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        > = if metadata_only {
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

        Ok(stream)
    }
}

#[cfg(test)]
pub(crate) struct NoOpWatchDriver;

#[cfg(test)]
#[async_trait]
impl WatchDriver for NoOpWatchDriver {
    async fn watch_group(
        &self,
        _gvk: &kube::api::GroupVersionKind,
        _namespace: Option<&str>,
        _targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        Ok(Box::pin(futures::stream::pending()))
    }
}

#[cfg(test)]
type FakeStreamMap = HashMap<
    (kube::api::GroupVersionKind, Option<String>),
    Vec<Result<kube::runtime::watcher::Event<DynamicObject>, Error>>,
>;

#[cfg(test)]
pub(crate) struct FakeWatchDriver {
    streams: std::sync::Mutex<FakeStreamMap>,
    close_after_events: bool,
}

#[cfg(test)]
#[allow(dead_code)]
impl FakeWatchDriver {
    pub(crate) fn new(streams: FakeStreamMap) -> Self {
        Self {
            streams: std::sync::Mutex::new(streams),
            close_after_events: false,
        }
    }

    /// Create a driver whose streams terminate after emitting their configured
    /// events instead of pending forever. This is useful for testing stream
    /// closure handling.
    pub(crate) fn new_closing(streams: FakeStreamMap) -> Self {
        Self {
            streams: std::sync::Mutex::new(streams),
            close_after_events: true,
        }
    }
}

#[cfg(test)]
#[async_trait]
impl WatchDriver for FakeWatchDriver {
    async fn watch_group(
        &self,
        gvk: &kube::api::GroupVersionKind,
        namespace: Option<&str>,
        _targets: &[model::WaitTarget],
    ) -> Result<
        Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        >,
        Error,
    > {
        use futures::StreamExt;
        let key = (gvk.clone(), namespace.map(String::from));
        let events = self
            .streams
            .lock()
            .unwrap()
            .remove(&key)
            .unwrap_or_default();
        let stream: Pin<
            Box<
                dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>>
                    + Send,
            >,
        > = if self.close_after_events {
            Box::pin(futures::stream::iter(events))
        } else {
            Box::pin(futures::stream::iter(events).chain(futures::stream::pending()))
        };
        Ok(stream)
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

// Per-target watcher configuration helpers. These are retained for Phase 6
// (individual-target watchers / annotation filtering) and are currently
// exercised by unit tests even though group watchers use `build_group_watcher_config`.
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
pub(crate) fn build_group_watcher_config(
    targets: &[model::WaitTarget],
) -> kube::runtime::watcher::Config {
    let mut config = kube::runtime::watcher::Config::default();
    let mut label_parts = Vec::new();
    let mut names = Vec::new();
    let mut targets_with_name = 0;

    for target in targets {
        let mut has_name = false;
        for selector in &target.selectors {
            match selector {
                model::ObjectSelector::Name(name) => {
                    names.push(name.clone());
                    has_name = true;
                }
                model::ObjectSelector::Namespace(_) => {
                    // Namespace scope is handled when building the API, not via
                    // field or label selectors.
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
                    // Annotations cannot be expressed as server-side label or
                    // field selectors. They are filtered client-side in
                    // `target_matches_object`.
                }
            }
        }
        if has_name {
            targets_with_name += 1;
        }
    }

    if !label_parts.is_empty() {
        config = config.labels(&label_parts.join(","));
    }

    // Kubernetes field selectors only support equality and inequality on
    // `metadata.name`. Emit a server-side name filter only when every target in
    // the group watches the exact same single name; otherwise filter names
    // client-side in the group task loop.
    let all_have_name = targets_with_name == targets.len();
    let all_same_name = names.windows(2).all(|window| window[0] == window[1]);
    if all_have_name && !names.is_empty() && all_same_name {
        config = config.fields(&format!("metadata.name={}", names[0]));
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

// Annotation filtering helpers. These are retained for Phase 6 client-side
// annotation filtering and are currently exercised by unit tests.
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
