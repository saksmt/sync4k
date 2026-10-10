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
    #[snafu(display("Referenced path has applied manifests but none matched the filters: {path}"))]
    FilteredReferencePath { path: String, backtrace: Backtrace },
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
        pending: Vec<model::WaitTarget>,
        backtrace: Backtrace,
    },
    #[snafu(display("Watcher stream closed before all targets were satisfied"))]
    StreamClosed {
        pending: Vec<model::WaitTarget>,
        backtrace: Backtrace,
    },
    #[snafu(display("Internal wait plugin error: {message}"))]
    Internal {
        message: String,
        backtrace: Backtrace,
    },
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
    /// Wait until every resolved target satisfies its conditions.
    ///
    /// Targets are grouped by `(GVK, namespace)` and each group is watched in
    /// its own task with the same deadline. The task returns any targets that
    /// were not satisfied; if any group times out or its stream closes early,
    /// the still-pending targets are reported in the error.
    pub(crate) async fn wait_all(
        &self,
        timeout: Duration,
        targets: Vec<model::WaitTarget>,
    ) -> Result<(), Error> {
        let deadline = tokio::time::Instant::now() + timeout;
        let groups = GroupKey::targets(targets);

        let tasks = groups.into_iter().map(|(key, group_targets)| {
            let driver = Arc::clone(&self.driver);
            async move { watch_group(&key, group_targets, driver, deadline).await }
        });

        let unfulfilled: Vec<model::WaitTarget> = futures::future::try_join_all(tasks)
            .await?
            .into_iter()
            .flatten()
            .collect();

        if unfulfilled.is_empty() {
            Ok(())
        } else {
            error::Timeout {
                timeout,
                pending_count: unfulfilled.len(),
                pending: unfulfilled,
            }
            .fail()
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

        if history_entries.is_empty() {
            return error::UnresolvedReferencePath {
                path: String::from(resolved_path.clone()),
            }
            .fail();
        }

        let matched: Vec<_> = history_entries
            .iter()
            .flat_map(|manifests| manifests.iter())
            .filter(|manifest| manifest_matches(manifest, filters))
            .map(|manifest| model::WaitTarget::from_manifest(manifest, match_by, &conditions))
            .collect();

        if matched.is_empty() {
            return error::FilteredReferencePath {
                path: String::from(resolved_path.clone()),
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

impl GroupKey {
    fn namespace_from(target: &model::WaitTarget) -> Option<String> {
        target.selectors.iter().find_map(|selector| match selector {
            model::ObjectSelector::Namespace(ns) => Some(ns.clone()),
            _ => None,
        })
    }

    fn targets(targets: Vec<model::WaitTarget>) -> HashMap<GroupKey, Vec<model::WaitTarget>> {
        let mut groups: HashMap<GroupKey, Vec<model::WaitTarget>> = HashMap::new();
        for target in targets {
            groups
                .entry(GroupKey::from(&target))
                .or_default()
                .push(target);
        }
        groups
    }
}

impl From<&model::WaitTarget> for GroupKey {
    fn from(target: &model::WaitTarget) -> Self {
        Self {
            gvk: target.gvk.clone(),
            namespace: GroupKey::namespace_from(target),
        }
    }
}

struct TrackedTarget {
    target: model::WaitTarget,
    matching_objects: HashSet<String>,
}

async fn watch_group<'a>(
    key: &GroupKey,
    targets: Vec<model::WaitTarget>,
    driver: Arc<dyn WatchDriver + Send + Sync + 'a>,
    deadline: tokio::time::Instant,
) -> Result<Vec<model::WaitTarget>, Error> {
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    let mut stream = driver
        .watch_group(&key.gvk, key.namespace.as_deref(), &targets)
        .await?;

    let mut pending: Vec<TrackedTarget> = targets
        .into_iter()
        .map(|target| TrackedTarget {
            target,
            matching_objects: HashSet::new(),
        })
        .collect();

    let watch = async {
        while let Some(event) = stream.try_next().await? {
            update_group(&mut pending, &event);
            if pending.is_empty() {
                return Ok::<_, Error>(());
            }
        }
        let targets: Vec<_> = pending.iter().map(|t| t.target.clone()).collect();
        error::StreamClosed { pending: targets }.fail()
    };

    match tokio::time::timeout(remaining, watch).await {
        Ok(Ok(())) => Ok(Vec::new()),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            let targets: Vec<_> = pending.into_iter().map(|t| t.target).collect();
            Ok(targets)
        }
    }
}

fn update_group(
    group: &mut Vec<TrackedTarget>,
    event: &kube::runtime::watcher::Event<DynamicObject>,
) {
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
        if group[i].target.matches(obj) {
            if exists {
                group[i].matching_objects.insert(name.to_string());
                if group[i].target.evaluate(Some(obj)) == model::EvaluationResult::Success {
                    group.remove(i);
                    continue;
                }
            } else {
                let had_any = !group[i].matching_objects.is_empty();
                group[i].matching_objects.remove(name);
                if had_any
                    && group[i].matching_objects.is_empty()
                    && group[i].target.evaluate(None) == model::EvaluationResult::Success
                {
                    group.remove(i);
                    continue;
                }
            }
        }
        i += 1;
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

// Per-target watcher configuration helpers used by unit tests.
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

// Annotation filtering helpers used by unit tests.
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
