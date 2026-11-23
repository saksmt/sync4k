use crate::api_definitions::ApiDefinitions;
use crate::apply_context::BaseApplyContext;
use crate::history::History;
use crate::package::FSPackage;
use crate::package::config::PACKAGE_CONFIG_FILE;
use crate::package_path::PathBuilder;
use crate::plugins::file::{ExecutableFilePlugin, ManifestFilePlugin};
use crate::plugins::manifest::wait::WaitPlugin;
use crate::plugins::manifest::{HashingPlugin, SkipAlreadyAppliedPlugin};
use crate::plugins::package::NullContentHandler;
use crate::service::Service;
use crate::tests::integration::envtest::EnvTest;
use k8s_openapi::api::core::v1::ConfigMap;
use kube::Client;
use kube::api::{Patch, PatchParams};
use serde_json::json;
use std::ops::Deref;
use std::path::Path;

/// Builds the same context `main()` builds and applies the package at `dir`
/// with a fresh `Service` (and fresh `History`), like one CLI invocation.
async fn apply_tree(
    client: Client,
    api_definitions: &ApiDefinitions,
    dir: &Path,
) -> anyhow::Result<()> {
    let service = Service::<BaseApplyContext<_, _, _>>::new(
        4,
        client.clone(),
        api_definitions,
        History::new(),
    );
    let context = BaseApplyContext {
        content_handler: NullContentHandler,
        file_plugin: (
            ExecutableFilePlugin::default(),
            ManifestFilePlugin::default(),
        ),
        manifest_plugin: (
            HashingPlugin::default(),
            (
                WaitPlugin::new(client.clone(), api_definitions, service.history()),
                SkipAlreadyAppliedPlugin::new_default(client.clone(), api_definitions),
            ),
        ),
    };
    let pkg = FSPackage::from(dir.to_path_buf())?;
    service
        .apply(&context, pkg.deref(), PathBuilder::new())
        .await
}

fn write_config_map(dir: &Path, name: &str, namespace: &str) {
    let yaml = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {name}\n  namespace: {namespace}\ndata:\n  message: hello\n"
    );
    std::fs::write(dir.join("manifest.yaml"), yaml).expect("write fixture manifest");
}

#[tokio::test]
async fn apply_creates_manifest() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("apply").await.expect("create test namespace");
    let dir = tempfile::tempdir().expect("create fixture dir");
    write_config_map(dir.path(), "apply-test", ns.name());

    apply_tree(ns.client().clone(), env.api_definitions().await, dir.path())
        .await
        .expect("apply should succeed");

    let cms = ns.api::<ConfigMap>();
    let cm = cms
        .get("apply-test")
        .await
        .expect("config map should exist after apply");
    assert_eq!(
        cm.data.as_ref().and_then(|data| data.get("message")),
        Some(&"hello".to_string()),
        "applied config map data"
    );
}

#[tokio::test]
async fn reapply_is_idempotent() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("apply").await.expect("create test namespace");
    let dir = tempfile::tempdir().expect("create fixture dir");
    write_config_map(dir.path(), "reapply-test", ns.name());

    apply_tree(ns.client().clone(), env.api_definitions().await, dir.path())
        .await
        .expect("first apply should succeed");

    // Change the manifest-owned data out of band. If the skip path did not
    // drop the object before re-patching, the re-apply would touch the object
    // again (conflict or revert) and this mutation would not survive.
    let cms = ns.api::<ConfigMap>();
    cms.patch(
        "reapply-test",
        &PatchParams::default(),
        &Patch::Merge(json!({ "data": { "message": "mutated" } })),
    )
    .await
    .expect("out-of-band data mutation");

    apply_tree(ns.client().clone(), env.api_definitions().await, dir.path())
        .await
        .expect("re-apply should be idempotent and not error");

    let cm = cms
        .get("reapply-test")
        .await
        .expect("config map should still exist");
    assert_eq!(
        cm.data.as_ref().and_then(|data| data.get("message")),
        Some(&"mutated".to_string()),
        "skip path must drop the object before re-patching: the out-of-band mutation survives the re-apply"
    );
}

#[tokio::test]
async fn unknown_file_errors_readably() {
    let env = EnvTest::shared().await;
    let dir = tempfile::tempdir().expect("create fixture dir");
    std::fs::write(
        dir.path().join(PACKAGE_CONFIG_FILE),
        r#"{"skipUnknownFiles": false}"#,
    )
    .expect("write config file");
    std::fs::write(dir.path().join("notes.txt"), "just some notes").expect("write notes file");

    let err = apply_tree(env.client(), env.api_definitions().await, dir.path())
        .await
        .expect_err("unknown file must fail when skipUnknownFiles is false");
    let msg = err.to_string();
    assert!(msg.contains("no file plugin can apply"), "{msg}");
    assert!(msg.contains("notes.txt"), "{msg}");
}
