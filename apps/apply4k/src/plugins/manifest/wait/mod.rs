use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::configurable::NoConfig;
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use futures::TryStreamExt;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::DynamicObject;
use kube::core::dynamic::ParseDynamicObjectError;
use snafu::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

pub mod crd;
pub(crate) mod driver;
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
    driver: Arc<dyn driver::WatchDriver + 'a>,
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
            driver: Arc::new(driver::KubeWatchDriver::new(kube, discovery)),
            history,
        }
    }
}

#[cfg(test)]
impl<'a> WaitPlugin<'a> {
    pub(crate) fn new_with_driver(
        history: &'a History,
        driver: Arc<dyn driver::WatchDriver + 'a>,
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
    driver: Arc<dyn driver::WatchDriver + 'a>,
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
    requirement: &LabelSelectorRequirement,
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
