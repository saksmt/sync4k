use crate::api_definitions::ApiDefinitions;
use crate::plugins::manifest::wait::{Error, model};
use async_trait::async_trait;
use futures::{Stream, TryStreamExt};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::DynamicObject;
use kube::runtime::WatchStreamExt;
use snafu::IntoError;
use std::collections::HashSet;
use std::pin::Pin;

#[async_trait]
pub trait WatchDriver: Send + Sync {
  async fn watch_group(
    &self,
    gvk: &kube::api::GroupVersionKind,
    namespace: Option<&str>,
    targets: &[model::WaitTarget],
  ) -> Result<
    Pin<Box<dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>> + Send>>,
    Error,
  >;
}

pub struct KubeWatchDriver<'a> {
  kube: kube::Client,
  discovery: &'a ApiDefinitions,
}

impl<'a> KubeWatchDriver<'a> {
  pub(crate) const fn new(kube: kube::Client, discovery: &'a ApiDefinitions) -> Self {
    Self { kube, discovery }
  }

  fn build_api<
    K: kube::Resource<DynamicType = kube::api::ApiResource, Scope = kube::core::DynamicResourceScope>,
  >(
    &self,
    api_resource: &kube::api::ApiResource,
    scope: kube::discovery::Scope,
    namespace: Option<&str>,
  ) -> kube::api::Api<K> {
    match (scope, namespace) {
      (kube::discovery::Scope::Cluster, _) => {
        kube::api::Api::all_with(self.kube.clone(), api_resource)
      }
      (_, Some(ns)) => kube::api::Api::namespaced_with(self.kube.clone(), ns, api_resource),
      (_, None) => kube::api::Api::default_namespaced_with(self.kube.clone(), api_resource),
    }
  }
}

#[async_trait]
impl WatchDriver for KubeWatchDriver<'_> {
  async fn watch_group(
    &self,
    gvk: &kube::api::GroupVersionKind,
    namespace: Option<&str>,
    targets: &[model::WaitTarget],
  ) -> Result<
    Pin<Box<dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>> + Send>>,
    Error,
  > {
    let (api_resource, scope) = self.discovery.resolve_gvk(gvk).await.ok_or_else(|| {
      crate::plugins::manifest::wait::error::Discovery { gvk: gvk.clone() }.build()
    })?;

    let config = build_group_watcher_config(targets);

    let metadata_only = targets.iter().all(model::WaitTarget::is_metadata_only);

    let stream: Pin<
      Box<dyn Stream<Item = Result<kube::runtime::watcher::Event<DynamicObject>, Error>> + Send>,
    > = if metadata_only {
      // Watching PartialObjectMeta keeps the metadata-only optimization: an
      // Api<PartialObjectMeta<_>> issues metadata requests on its own, and the
      // events are mapped back to full DynamicObjects below so downstream code
      // sees the same events as before.
      let api = self.build_api::<kube::core::PartialObjectMeta<DynamicObject>>(
        &api_resource,
        scope,
        namespace,
      );
      Box::pin(
        kube::runtime::watcher(api, config)
          .default_backoff()
          .map_ok(map_metadata_event)
          .map_err(|source| {
            crate::plugins::manifest::wait::error::Watcher.into_error(Box::new(source))
          }),
      )
    } else {
      let api = self.build_api::<DynamicObject>(&api_resource, scope, namespace);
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

pub fn build_group_watcher_config(targets: &[model::WaitTarget]) -> kube::runtime::watcher::Config {
  let mut config = kube::runtime::watcher::Config::default();
  let mut label_parts = HashSet::new();
  let mut names = HashSet::new();
  let mut no_nameless_targets = true;

  for target in targets {
    let mut has_name = false;
    for selector in &target.selectors {
      match selector {
        model::ObjectSelector::Name(name) => {
          names.insert(name.clone());
          has_name = true;
        }
        model::ObjectSelector::Namespace(_) | model::ObjectSelector::Annotations(_) => {
          // Namespace scope and annotations are handled when building the
          // API and matching client-side, not via field or label selectors.
        }
        model::ObjectSelector::Labels(labels) => {
          let part = labels
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",");
          label_parts.extend((!part.is_empty()).then_some(part));
        }
        model::ObjectSelector::LabelSelector(req) => {
          label_parts.extend(convert_label_selector_requirement(req));
        }
      }
    }
    if !has_name {
      no_nameless_targets = false;
    }
  }

  if !label_parts.is_empty() {
    config = config.labels(&label_parts.into_iter().collect::<Vec<_>>().join(","));
  }

  // Kubernetes field selectors only support equality and inequality on
  // `metadata.name`. Emit a server-side name filter only when every target in
  // the group watches the exact same single name; otherwise filter names
  // client-side in the group task loop.
  if names.len() == 1 && no_nameless_targets {
    let name = names.into_iter().next().expect("checked names.len() == 1");
    config = config.fields(&format!("metadata.name={name}"));
  }

  config
}

pub fn convert_label_selector_requirement(req: &LabelSelectorRequirement) -> Option<String> {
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
