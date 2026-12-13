use crate::plugins::manifest::wait::crd;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::api::DynamicObject;
use std::collections::HashMap;

/// Concrete selectors used to narrow the set of objects a `WaitTarget` applies
/// to. The GVK is stored separately on `WaitTarget`; these selectors carry
/// only matching information.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectSelector {
  Name(String),
  Namespace(String),
  Labels(HashMap<String, String>),
  LabelSelector(LabelSelectorRequirement),
  Annotations(HashMap<String, String>),
}

impl ObjectSelector {
  /// Returns `true` if the object matches this selector.
  pub(crate) fn matches(&self, obj: &DynamicObject) -> bool {
    match self {
      Self::Name(name) => obj.metadata.name.as_deref() == Some(name.as_str()),
      Self::Namespace(ns) => obj.metadata.namespace.as_deref() == Some(ns.as_str()),
      Self::Labels(labels) => labels.iter().all(|(k, v)| {
        obj
          .metadata
          .labels
          .as_ref()
          .is_some_and(|l| l.get(k) == Some(v))
      }),
      Self::LabelSelector(req) => label_selector_matches_object(req, obj),
      Self::Annotations(annotations) => annotations.iter().all(|(k, v)| {
        obj
          .metadata
          .annotations
          .as_ref()
          .is_some_and(|a| a.get(k) == Some(v))
      }),
    }
  }
}

fn label_selector_matches_object(req: &LabelSelectorRequirement, obj: &DynamicObject) -> bool {
  let labels = obj.metadata.labels.as_ref();
  let values = req.values.as_deref().unwrap_or_default();
  match req.operator.as_str() {
    "In" => values
      .iter()
      .any(|v| labels.is_some_and(|l| l.get(&req.key) == Some(v))),
    "NotIn" => labels.is_none_or(|l| l.get(&req.key).is_none_or(|v| !values.contains(v))),
    "Exists" => labels.is_some_and(|l| l.contains_key(&req.key)),
    "DoesNotExist" => labels.is_none_or(|l| !l.contains_key(&req.key)),
    _ => false,
  }
}

impl From<&crd::ObjectSelector> for Vec<ObjectSelector> {
  fn from(selector: &crd::ObjectSelector) -> Self {
    match selector {
      crd::ObjectSelector::ByNamespacedName {
        name, namespace, ..
      } => vec![
        ObjectSelector::Name(name.clone()),
        ObjectSelector::Namespace(namespace.clone()),
      ],
      crd::ObjectSelector::ByName { name, .. } => vec![ObjectSelector::Name(name.clone())],
      crd::ObjectSelector::GroupVersionKind { .. }
      | crd::ObjectSelector::Kind { .. }
      | crd::ObjectSelector::ApiVersion { .. } => vec![],
      crd::ObjectSelector::Labels { labels } => vec![ObjectSelector::Labels(labels.clone())],
      crd::ObjectSelector::LabelSelector { label_selector } => {
        vec![ObjectSelector::LabelSelector(label_selector.clone())]
      }
      crd::ObjectSelector::Annotations { annotations } => {
        vec![ObjectSelector::Annotations(annotations.clone())]
      }
      crd::ObjectSelector::InNamespace { namespace } => {
        vec![ObjectSelector::Namespace(namespace.clone())]
      }
    }
  }
}
