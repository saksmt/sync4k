use crate::api_definitions::ApiDefinitions;
use crate::plugins::manifest::wait::{Error, model};
use async_trait::async_trait;
use futures::{Stream, TryStreamExt};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::DynamicObject;
use kube::runtime::WatchStreamExt;
use snafu::IntoError;
use std::pin::Pin;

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

pub(crate) struct KubeWatchDriver<'a> {
    kube: kube::Client,
    discovery: &'a ApiDefinitions,
}

impl<'a> KubeWatchDriver<'a> {
    pub(crate) fn new(kube: kube::Client, discovery: &'a ApiDefinitions) -> Self {
        Self { kube, discovery }
    }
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
        let (api_resource, scope) = self.discovery.resolve_gvk(gvk).await.ok_or_else(|| {
            crate::plugins::manifest::wait::error::Discovery { gvk: gvk.clone() }.build()
        })?;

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
                    .map_err(|source| {
                        crate::plugins::manifest::wait::error::Watcher.into_error(Box::new(source))
                    }),
            )
        } else {
            Box::pin(
                kube::runtime::watcher(api, config)
                    .default_backoff()
                    .map_err(|source| {
                        crate::plugins::manifest::wait::error::Watcher.into_error(Box::new(source))
                    }),
            )
        };

        Ok(stream)
    }
}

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

pub(crate) fn convert_label_selector_requirement(req: &LabelSelectorRequirement) -> Option<String> {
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

fn partial_to_dynamic(partial: kube::core::PartialObjectMeta<DynamicObject>) -> DynamicObject {
    DynamicObject {
        types: partial.types,
        metadata: partial.metadata,
        data: serde_json::Value::Object(serde_json::Map::default()),
    }
}
