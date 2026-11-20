pub(crate) mod driver;

mod evaluate;
mod materialize;
mod orchestration;
mod parse;
mod pass_through;
mod watcher;

use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::{ResolvedPath, ResolvedPathElement};
use crate::plugins::manifest::wait::WaitPlugin;
use crate::plugins::manifest::wait::crd;
use crate::plugins::manifest::wait::model;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{DynamicObject, GroupVersionKind};
use std::collections::BTreeMap;
use std::sync::Arc;

fn parse_wait(yaml: &str) -> crd::Wait {
    serde_yaml::from_str(yaml).expect("wait manifest should parse")
}

fn targets_from_wait(yaml: &str) -> Vec<model::WaitTarget> {
    let wait = parse_wait(yaml);
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, Arc::new(driver::NoOpWatchDriver));
    let path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    wait.spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(&history, &path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect()
}

fn applied_manifest(gvk: GroupVersionKind, name: &str, namespace: Option<&str>) -> AppliedManifest {
    let mut labels = BTreeMap::new();
    labels.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    labels.insert("env".to_string(), "prod".to_string());
    let mut annotations = BTreeMap::new();
    annotations.insert("apply.sync4k/hash".to_string(), "abc123".to_string());
    AppliedManifest {
        gvk,
        name: name.to_string(),
        namespace: namespace.map(String::from),
        labels,
        annotations,
    }
}

fn manifest_with_labels_annotations(
    gvk: GroupVersionKind,
    name: &str,
    namespace: Option<&str>,
    labels: BTreeMap<String, String>,
    annotations: BTreeMap<String, String>,
) -> AppliedManifest {
    AppliedManifest {
        gvk,
        name: name.to_string(),
        namespace: namespace.map(String::from),
        labels,
        annotations,
    }
}

fn object_with_name(gvk: &GroupVersionKind, name: &str) -> DynamicObject {
    let api_version = if gvk.group.is_empty() {
        gvk.version.clone()
    } else {
        format!("{}/{}", gvk.group, gvk.version)
    };
    DynamicObject {
        types: Some(kube::core::TypeMeta {
            api_version,
            kind: gvk.kind.clone(),
        }),
        metadata: ObjectMeta {
            name: Some(name.to_string()),
            namespace: Some("default".to_string()),
            ..ObjectMeta::default()
        },
        data: serde_json::Value::Object(serde_json::Map::default()),
    }
}

fn deployment_event(
    name: &str,
    ready: Option<bool>,
) -> kube::runtime::watcher::Event<DynamicObject> {
    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut obj = object_with_name(&gvk, name);
    if let Some(ready) = ready {
        obj.data = serde_json::json!({
            "status": {
                "conditions": [{"type": "Ready", "status": if ready { "True" } else { "False" }}]
            }
        });
    }
    kube::runtime::watcher::Event::Apply(obj)
}

fn configmap_event(name: &str) -> kube::runtime::watcher::Event<DynamicObject> {
    let gvk = GroupVersionKind::gvk("", "v1", "ConfigMap");
    kube::runtime::watcher::Event::Apply(object_with_name(&gvk, name))
}

fn kube_object_from_wait(yaml: &str) -> KubeObject {
    let raw_object: DynamicObject = serde_yaml::from_str(yaml).expect("valid wait manifest");
    KubeObject {
        gvk: crd::gvk().clone(),
        raw_object,
        source_document_name: "test.yaml".to_string(),
    }
}
