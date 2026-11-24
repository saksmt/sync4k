use crate::api_definitions::ApiDefinitions;
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::Configurable;
use crate::plugins::manifest::ManifestPlugin;
use crate::plugins::manifest::SkipAlreadyAppliedPlugin;
use crate::plugins::manifest::hashing::HASH_ANNOTATION_NAME;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{DynamicObject, GroupVersionKind};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};

/// Minimal std-thread HTTP server returning one canned `PartialObjectMeta` body.
/// The plugin only ever performs `get_metadata`, so every request gets the same
/// 200 response; the request path is ignored.
fn spawn_mock_server(body: String) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("mock server should bind");
    let addr = listener
        .local_addr()
        .expect("mock server should have address");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        request.extend_from_slice(&chunk[..n]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(Shutdown::Both);
        }
    });
    addr
}

fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn hash_annot(value: &str) -> BTreeMap<String, String> {
    map(&[(HASH_ANNOTATION_NAME, value)])
}

fn partial_object_meta_body(
    labels: Option<BTreeMap<String, String>>,
    annotations: Option<BTreeMap<String, String>>,
) -> String {
    let mut metadata = serde_json::json!({
        "name": "my-widget",
        "namespace": "default",
    });
    if let Some(labels) = labels {
        metadata["labels"] = serde_json::to_value(labels).expect("labels should serialize");
    }
    if let Some(annotations) = annotations {
        metadata["annotations"] =
            serde_json::to_value(annotations).expect("annotations should serialize");
    }
    serde_json::json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": metadata,
    })
    .to_string()
}

fn crd_manifest() -> KubeObject {
    let yaml = r#"
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata:
  name: widgets.example.com
spec:
  group: example.com
  names:
    kind: Widget
    plural: widgets
    singular: widget
  scope: Namespaced
  versions:
    - name: v1
      served: true
      storage: true
"#;
    let raw_object: DynamicObject = serde_yaml::from_str(yaml).expect("crd manifest should parse");
    KubeObject {
        gvk: GroupVersionKind::gvk("apiextensions.k8s.io", "v1", "CustomResourceDefinition"),
        raw_object,
        source_document_name: "widgets-crd.yaml".to_string(),
    }
}

fn widget_manifest(
    labels: Option<BTreeMap<String, String>>,
    annotations: Option<BTreeMap<String, String>>,
) -> KubeObject {
    KubeObject {
        gvk: GroupVersionKind::gvk("example.com", "v1", "Widget"),
        raw_object: DynamicObject {
            types: Some(kube::core::TypeMeta {
                api_version: "example.com/v1".to_string(),
                kind: "Widget".to_string(),
            }),
            metadata: ObjectMeta {
                name: Some("my-widget".to_string()),
                namespace: Some("default".to_string()),
                labels,
                annotations,
                ..ObjectMeta::default()
            },
            data: serde_json::Value::Object(serde_json::Map::default()),
        },
        source_document_name: "widget.yaml".to_string(),
    }
}

/// Runs `SkipAlreadyAppliedPlugin::apply` against a mock API server whose
/// in-cluster object carries the given labels/annotations. `config` (when set)
/// is applied through `Configurable` on top of the defaults.
async fn run_skip(
    manifest: KubeObject,
    in_cluster_labels: Option<BTreeMap<String, String>>,
    in_cluster_annotations: Option<BTreeMap<String, String>>,
    config: Option<serde_json::Value>,
) -> Vec<KubeObject> {
    let body = partial_object_meta_body(in_cluster_labels, in_cluster_annotations);
    let addr = spawn_mock_server(body);
    let uri: http::Uri = format!("http://{addr}").parse().expect("uri");
    let client = kube::Client::try_from(kube::Config::new(uri)).expect("kube client should build");

    let discovery = ApiDefinitions::new();
    discovery
        .add_from_dynobject(&crd_manifest())
        .await
        .expect("discovery should accept the crd manifest");

    let mut plugin = SkipAlreadyAppliedPlugin::new_default(client, &discovery);
    if let Some(config) = config {
        plugin.configure(&config).expect("config should apply");
    }
    plugin
        .apply(manifest, ResolvedPath(vec![]))
        .await
        .expect("apply should not error")
}

#[tokio::test]
async fn one_sided_injected_labels_with_matching_hash_are_skipped() {
    // e.g. a Namespace whose manifest omits metadata.labels while the API
    // server injects kubernetes.io/metadata.name; the hash matches, so the
    // injected labels alone must not force a re-apply.
    let manifest = widget_manifest(None, Some(hash_annot("abc")));
    let result = run_skip(
        manifest,
        Some(map(&[("kubernetes.io/metadata.name", "default")])),
        Some(hash_annot("abc")),
        None,
    )
    .await;
    assert!(
        result.is_empty(),
        "one-sided injected labels with matching hash must be skipped"
    );
}

#[tokio::test]
async fn one_sided_manifest_labels_with_matching_hash_are_skipped() {
    let manifest = widget_manifest(Some(map(&[("env", "prod")])), Some(hash_annot("abc")));
    let result = run_skip(manifest, None, Some(hash_annot("abc")), None).await;
    assert!(
        result.is_empty(),
        "one-sided manifest labels with matching hash must be skipped"
    );
}

#[tokio::test]
async fn configured_compare_label_present_on_one_side_only_reapplies() {
    // With compare_labels configured, a label present on only one side still
    // mismatches and forces a re-apply even though the hash matches.
    let manifest = widget_manifest(Some(map(&[("team", "alpha")])), Some(hash_annot("abc")));
    let result = run_skip(
        manifest,
        None,
        Some(hash_annot("abc")),
        Some(serde_json::json!({ "compare_labels": ["team"] })),
    )
    .await;
    assert_eq!(
        result.len(),
        1,
        "configured compare label missing on one side must force a re-apply"
    );
}

#[tokio::test]
async fn configured_compare_label_missing_from_manifest_reapplies() {
    let manifest = widget_manifest(None, Some(hash_annot("abc")));
    let result = run_skip(
        manifest,
        Some(map(&[("team", "alpha")])),
        Some(hash_annot("abc")),
        Some(serde_json::json!({ "compare_labels": ["team"] })),
    )
    .await;
    assert_eq!(
        result.len(),
        1,
        "configured compare label missing from manifest must force a re-apply"
    );
}

#[tokio::test]
async fn equal_labels_with_matching_hash_are_skipped() {
    let manifest = widget_manifest(Some(map(&[("env", "prod")])), Some(hash_annot("abc")));
    let result = run_skip(
        manifest,
        Some(map(&[("env", "prod")])),
        Some(hash_annot("abc")),
        None,
    )
    .await;
    assert!(result.is_empty(), "equal label sets must be skipped");
}

#[tokio::test]
async fn one_sided_annotations_with_missing_hash_reapply() {
    // One-sided annotation presence is no longer a short-circuit: the hash
    // comparison decides, and a hash present on only one side is a mismatch.
    let manifest = widget_manifest(None, Some(hash_annot("abc")));
    let result = run_skip(manifest, None, None, None).await;
    assert_eq!(
        result.len(),
        1,
        "hash present on only one side must force a re-apply"
    );
}

#[tokio::test]
async fn one_sided_annotations_without_configured_keys_are_skipped() {
    // In-cluster annotations exist but none of the configured compare keys
    // match on either side (the hash is absent everywhere), so the one-sided
    // presence alone must not force a re-apply.
    let manifest = widget_manifest(None, None);
    let result = run_skip(manifest, None, Some(map(&[("unrelated", "x")])), None).await;
    assert!(
        result.is_empty(),
        "one-sided annotations without configured compare keys must be skipped"
    );
}
