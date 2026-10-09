use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::{ResolvedPath, ResolvedPathElement};
use crate::plugins::manifest::ManifestPlugin;
use crate::plugins::manifest::wait::WaitPlugin;
use crate::tests::integration::envtest::EnvTest;
use kube::api::{Api, DynamicObject, GroupVersionKind, Patch, PatchParams};
use kube::discovery::Scope;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

fn parse_kube_object(yaml: &str) -> KubeObject {
    let mut objects = Vec::new();
    for doc in serde_yaml::Deserializer::from_str(yaml) {
        let raw_object = DynamicObject::deserialize(doc).expect("valid YAML manifest");
        let type_meta = raw_object.types.clone().expect("manifest GVK");
        let gvk = GroupVersionKind::try_from(type_meta).expect("valid GVK");
        objects.push(KubeObject {
            gvk,
            raw_object,
            source_document_name: "test.yaml".to_string(),
        });
    }
    assert_eq!(objects.len(), 1, "expected exactly one YAML document");
    objects.into_iter().next().unwrap()
}

fn build_api(
    client: kube::Client,
    api_resource: &kube::api::ApiResource,
    scope: Scope,
) -> Api<DynamicObject> {
    match scope {
        Scope::Cluster => Api::all_with(client, api_resource),
        Scope::Namespaced => Api::default_namespaced_with(client, api_resource),
    }
}

async fn apply_object(client: &kube::Client, api_definitions: &ApiDefinitions, obj: &KubeObject) {
    let (api_resource, scope) = api_definitions
        .resolve_gvk(&obj.gvk)
        .await
        .expect("GVK should be discovered");
    let api = build_api(client.clone(), &api_resource, scope);
    let manifest_json = serde_json::to_value(&obj.raw_object).expect("manifest serializes");
    let name = obj
        .raw_object
        .metadata
        .name
        .as_ref()
        .expect("manifest has a name");
    api.patch(
        name,
        &PatchParams::apply("sync4k"),
        &Patch::Apply(&manifest_json),
    )
    .await
    .expect("apply object");
}

async fn patch_status(
    client: &kube::Client,
    api_definitions: &ApiDefinitions,
    gvk: &GroupVersionKind,
    name: &str,
    status: serde_json::Value,
) {
    let (api_resource, scope) = api_definitions
        .resolve_gvk(gvk)
        .await
        .expect("GVK should be discovered");
    let api = build_api(client.clone(), &api_resource, scope);
    api.patch_status(
        name,
        &PatchParams::apply("sync4k"),
        &Patch::Merge(json!({ "status": status })),
    )
    .await
    .expect("patch status");
}

fn applied_manifest_from_kube_object(obj: &KubeObject) -> AppliedManifest {
    AppliedManifest {
        gvk: obj.gvk.clone(),
        name: obj
            .raw_object
            .metadata
            .name
            .clone()
            .unwrap_or_else(|| "UNKNOWN".to_string()),
        namespace: obj.raw_object.metadata.namespace.clone(),
        labels: obj.raw_object.metadata.labels.clone().unwrap_or_default(),
        annotations: obj
            .raw_object
            .metadata
            .annotations
            .clone()
            .unwrap_or_default(),
    }
}

fn wait_manifest(yaml: &str) -> KubeObject {
    parse_kube_object(yaml)
}

#[tokio::test]
async fn wait_for_deployment_present() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.expect("create namespace");

    let api_definitions = ApiDefinitions::new();
    api_definitions
        .init_from_k8s(ns.client().clone())
        .await
        .expect("init api definitions");

    let history = History::new();
    let plugin = WaitPlugin::new(ns.client().clone(), &api_definitions, &history);

    let deployment = parse_kube_object(
        r#"
apiVersion: apps/v1
kind: Deployment
metadata:
  name: wait-test-deploy
spec:
  selector:
    matchLabels:
      app: wait-test
  template:
    metadata:
      labels:
        app: wait-test
    spec:
      containers:
        - name: nginx
          image: nginx:latest
"#,
    );
    apply_object(ns.client(), &api_definitions, &deployment).await;

    let wait = wait_manifest(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-for-deploy
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: wait-test-deploy
        waitFor:
          - presence: present
"#,
    );

    let result = plugin
        .apply(
            wait,
            ResolvedPath(vec![ResolvedPathElement("wait".to_string())]),
        )
        .await;
    assert!(result.is_ok(), "expected wait to succeed: {result:?}");
}

#[tokio::test]
async fn wait_for_pod_status_condition() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.expect("create namespace");

    let api_definitions = ApiDefinitions::new();
    api_definitions
        .init_from_k8s(ns.client().clone())
        .await
        .expect("init api definitions");

    let history = History::new();
    let plugin = WaitPlugin::new(ns.client().clone(), &api_definitions, &history);

    let pod = parse_kube_object(
        r#"
apiVersion: v1
kind: Pod
metadata:
  name: wait-test-pod
spec:
  containers:
    - name: nginx
      image: nginx:latest
"#,
    );
    apply_object(ns.client(), &api_definitions, &pod).await;

    let wait = wait_manifest(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-for-pod-ready
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: v1
          kind: Pod
        selectors:
          - apiVersion: v1
            kind: Pod
            name: wait-test-pod
        waitFor:
          - statusCondition: Ready
"#,
    );

    let wait_future = plugin.apply(
        wait,
        ResolvedPath(vec![ResolvedPathElement("wait".to_string())]),
    );

    let patch_future = async {
        // Give the watcher a moment to start before updating status.
        tokio::time::sleep(Duration::from_millis(200)).await;
        patch_status(
            ns.client(),
            &api_definitions,
            &GroupVersionKind::gvk("", "v1", "Pod"),
            "wait-test-pod",
            json!({
                "phase": "Running",
                "conditions": [{ "type": "Ready", "status": "True" }],
            }),
        )
        .await;
    };

    let (result, ()) = tokio::time::timeout(
        Duration::from_secs(10),
        futures::future::join(wait_future, patch_future),
    )
    .await
    .expect("wait did not complete in time");
    assert!(
        result.is_ok(),
        "expected wait to succeed once condition is True: {result:?}"
    );
}

#[tokio::test]
async fn wait_for_jsonpath_truthy() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.expect("create namespace");

    let api_definitions = ApiDefinitions::new();
    api_definitions
        .init_from_k8s(ns.client().clone())
        .await
        .expect("init api definitions");

    let history = History::new();
    let plugin = WaitPlugin::new(ns.client().clone(), &api_definitions, &history);

    let configmap = parse_kube_object(
        r#"
apiVersion: v1
kind: ConfigMap
metadata:
  name: wait-test-configmap
"#,
    );
    apply_object(ns.client(), &api_definitions, &configmap).await;

    let wait = wait_manifest(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-for-configmap-data
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: v1
          kind: ConfigMap
        selectors:
          - apiVersion: v1
            kind: ConfigMap
            name: wait-test-configmap
        waitFor:
          - jsonPath:
              expression: ".data.foo"
"#,
    );

    let wait_future = plugin.apply(
        wait,
        ResolvedPath(vec![ResolvedPathElement("wait".to_string())]),
    );

    let patch_future = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let updated_configmap = parse_kube_object(
            r#"
apiVersion: v1
kind: ConfigMap
metadata:
  name: wait-test-configmap
data:
  foo: bar
"#,
        );
        apply_object(ns.client(), &api_definitions, &updated_configmap).await;
    };

    let (result, ()) = tokio::time::timeout(
        Duration::from_secs(10),
        futures::future::join(wait_future, patch_future),
    )
    .await
    .expect("wait did not complete in time");
    assert!(
        result.is_ok(),
        "expected wait to succeed once JSONPath is truthy: {result:?}"
    );
}

#[tokio::test]
async fn wait_times_out_when_condition_never_met() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.expect("create namespace");

    let api_definitions = ApiDefinitions::new();
    api_definitions
        .init_from_k8s(ns.client().clone())
        .await
        .expect("init api definitions");

    let history = History::new();
    let plugin = WaitPlugin::new(ns.client().clone(), &api_definitions, &history);

    let wait = wait_manifest(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-timeout
spec:
  timeout: 2s
  objects:
    - resource:
        apiResource:
          apiVersion: v1
          kind: Pod
        selectors:
          - apiVersion: v1
            kind: Pod
            name: missing-pod
        waitFor:
          - statusCondition: Ready
"#,
    );

    let start = tokio::time::Instant::now();
    let result = plugin
        .apply(
            wait,
            ResolvedPath(vec![ResolvedPathElement("wait".to_string())]),
        )
        .await;
    let elapsed = start.elapsed();

    assert!(
        matches!(
            result,
            Err(crate::plugins::manifest::wait::Error::Timeout { .. })
        ),
        "expected Timeout error, got {result:?}"
    );
    assert!(
        elapsed >= Duration::from_secs(2),
        "expected to wait at least the timeout duration: {elapsed:?}"
    );
}

#[tokio::test]
async fn wait_package_reference_for_applied_object() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.expect("create namespace");

    let api_definitions = ApiDefinitions::new();
    api_definitions
        .init_from_k8s(ns.client().clone())
        .await
        .expect("init api definitions");

    let history = History::new();

    let deployment = parse_kube_object(
        r#"
apiVersion: apps/v1
kind: Deployment
metadata:
  name: wait-test-deploy
spec:
  selector:
    matchLabels:
      app: wait-test
  template:
    metadata:
      labels:
        app: wait-test
    spec:
      containers:
        - name: nginx
          image: nginx:latest
"#,
    );
    apply_object(ns.client(), &api_definitions, &deployment).await;

    let base_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base.yaml".to_string()),
    ]);
    history.add(
        base_path,
        vec![applied_manifest_from_kube_object(&deployment)],
    );

    let plugin = WaitPlugin::new(ns.client().clone(), &api_definitions, &history);

    let wait = wait_manifest(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-for-ref
spec:
  timeout: 30s
  objects:
    - packageReference:
        source: ./base.yaml
        waitFor:
          - presence: present
"#,
    );

    let result = plugin
        .apply(
            wait,
            ResolvedPath(vec![ResolvedPathElement("wait".to_string())]),
        )
        .await;
    assert!(
        result.is_ok(),
        "expected package reference wait to succeed: {result:?}"
    );
}
