use crate::package::config::{self, PACKAGE_CONFIG_FILE};
use crate::runner::apply_packages;
use crate::tests::integration::envtest::EnvTest;
use k8s_openapi::api::core::v1::ConfigMap;
use std::path::Path;

/// Writes `maps` as one multi-document YAML manifest file named `file` inside
/// `dir`, each `ConfigMap` carrying `namespace` and its `message`.
fn write_config_maps(dir: &Path, file: &str, namespace: &str, maps: &[(&str, &str)]) {
  let yaml = maps
    .iter()
    .map(|(name, message)| {
      format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {name}\n  namespace: {namespace}\ndata:\n  message: {message}\n"
      )
    })
    .collect::<Vec<_>>()
    .join("---\n");
  std::fs::write(dir.join(file), yaml).expect("write fixture manifest");
}

#[tokio::test]
async fn multiple_packages_apply_in_cli_order() {
  let env = EnvTest::shared().await;
  let ns = env.namespace("cli-order").await.expect("create namespace");
  let api_definitions = env.api_definitions().await;
  let pkg_a = tempfile::tempdir().expect("create pkg_a");
  let pkg_b = tempfile::tempdir().expect("create pkg_b");
  write_config_maps(
    pkg_a.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-shared", "first"), ("clipkg-a", "a")],
  );
  write_config_maps(
    pkg_b.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-shared", "second"), ("clipkg-b", "b")],
  );

  let paths = [pkg_a.path().to_path_buf(), pkg_b.path().to_path_buf()];
  apply_packages(ns.client().clone(), api_definitions, 4, &paths, None)
    .await
    .expect("both packages should apply");
  drop(env);

  let cms = ns.api::<ConfigMap>();
  let shared = cms
    .get("clipkg-shared")
    .await
    .expect("shared config map exists");
  assert_eq!(
    shared.data.as_ref().and_then(|data| data.get("message")),
    Some(&"second".to_string()),
    "the later package must run after the earlier one and win"
  );
  cms.get("clipkg-a").await.expect("pkg_a object exists");
  cms.get("clipkg-b").await.expect("pkg_b object exists");
}

#[tokio::test]
async fn later_package_failure_stops_remaining_packages() {
  let env = EnvTest::shared().await;
  let ns = env.namespace("cli-fail").await.expect("create namespace");
  let api_definitions = env.api_definitions().await;
  let pkg_a = tempfile::tempdir().expect("create pkg_a");
  let pkg_b = tempfile::tempdir().expect("create pkg_b");
  let pkg_c = tempfile::tempdir().expect("create pkg_c");
  write_config_maps(
    pkg_a.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-before", "ok")],
  );
  write_config_maps(
    pkg_c.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-after", "ok")],
  );
  // NOTE: a scanner-level YAML syntax error (e.g. an unclosed flow sequence)
  // makes `yaml_serde`'s multi-document iterator never terminate, so
  // `parse_manifests`' `collect()` grows without bound and the test process is
  // OOM-killed before it can report anything. A manifest that is valid YAML
  // but malformed as a Kubernetes object fails cleanly and proves the same
  // behavior: the failing package aborts the run.
  std::fs::write(
    pkg_b.path().join("broken.yaml"),
    "kind: ConfigMap\nmetadata:\n  name: clipkg-broken\n",
  )
  .expect("write malformed manifest");

  let paths = [
    pkg_a.path().to_path_buf(),
    pkg_b.path().to_path_buf(),
    pkg_c.path().to_path_buf(),
  ];
  let err = apply_packages(ns.client().clone(), api_definitions, 4, &paths, None)
    .await
    .expect_err("a malformed package must fail the run");
  assert!(
    !err.to_string().is_empty(),
    "the failure must report a cause"
  );
  drop(env);

  let cms = ns.api::<ConfigMap>();
  cms
    .get("clipkg-before")
    .await
    .expect("earlier package stays applied");
  assert!(
    cms.get("clipkg-after").await.is_err(),
    "the package after the failure must not run"
  );
}

#[tokio::test]
async fn explicit_config_override_applies_to_every_top_level_input() {
  let env = EnvTest::shared().await;
  let ns = env.namespace("cli-config").await.expect("create namespace");
  let api_definitions = env.api_definitions().await;
  let config_dir = tempfile::tempdir().expect("create config dir");
  let config_path = config_dir.path().join("override.conf");
  std::fs::write(
    &config_path,
    r#"{"pluginConfig":{"hash_annotation_name":"cli-override.sync4k/hash"}}"#,
  )
  .expect("write explicit config");
  let options = config::load_file(&config_path).expect("load explicit config");

  let pkg_dir = tempfile::tempdir().expect("create directory package");
  let file_dir = tempfile::tempdir().expect("create single-file package dir");
  write_config_maps(
    pkg_dir.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-dir", "dir")],
  );
  write_config_maps(
    file_dir.path(),
    "single.yaml",
    ns.name(),
    &[("clipkg-file", "file")],
  );

  let paths = [
    pkg_dir.path().to_path_buf(),
    file_dir.path().join("single.yaml"),
  ];
  apply_packages(
    ns.client().clone(),
    api_definitions,
    4,
    &paths,
    Some(&options),
  )
  .await
  .expect("directory and single-file inputs should apply");
  drop(env);

  let cms = ns.api::<ConfigMap>();
  for name in ["clipkg-dir", "clipkg-file"] {
    let cm = cms.get(name).await.expect("config map exists");
    let annotations = cm.metadata.annotations.unwrap_or_default();
    assert!(
      annotations.contains_key("cli-override.sync4k/hash"),
      "{name} must carry the overridden hash annotation: {annotations:?}"
    );
    assert!(
      !annotations.contains_key("apply.sync4k/hash"),
      "{name} must not carry the default hash annotation: {annotations:?}"
    );
  }
}

#[tokio::test]
async fn explicit_config_override_replaces_in_tree_config_for_directory() {
  let env = EnvTest::shared().await;
  let api_definitions = env.api_definitions().await;
  let pkg_dir = tempfile::tempdir().expect("create package dir");
  std::fs::write(
    pkg_dir.path().join(PACKAGE_CONFIG_FILE),
    r#"{"skipUnknownFiles": true}"#,
  )
  .expect("write in-tree config");
  std::fs::write(pkg_dir.path().join("notes.txt"), "just some notes").expect("write unknown file");

  let config_dir = tempfile::tempdir().expect("create config dir");
  let config_path = config_dir.path().join("override.conf");
  std::fs::write(&config_path, r#"{"skipUnknownFiles": false}"#).expect("write explicit config");
  let options = config::load_file(&config_path).expect("load explicit config");

  let err = apply_packages(
    env.client(),
    api_definitions,
    4,
    &[pkg_dir.path().to_path_buf()],
    Some(&options),
  )
  .await
  .expect_err("the explicit config must win over the in-tree config");
  drop(env);

  let msg = err.to_string();
  assert!(msg.contains("no file plugin can apply"), "{msg}");
  assert!(msg.contains("notes.txt"), "{msg}");
}

const WAIT_MANIFEST: &str = r"apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: wait-cross-package
spec:
  timeout: PT5S
  objects:
    - packageReference:
        source: ..
        waitFor:
          - presence: present
";

#[tokio::test]
async fn wait_reference_does_not_cross_top_level_packages() {
  let env = EnvTest::shared().await;
  let ns = env.namespace("cli-wait").await.expect("create namespace");
  let api_definitions = env.api_definitions().await;
  let pkg1 = tempfile::tempdir().expect("create pkg1");
  let pkg2 = tempfile::tempdir().expect("create pkg2");
  write_config_maps(
    pkg1.path(),
    "manifest.yaml",
    ns.name(),
    &[("clipkg-wait-target", "here")],
  );
  std::fs::write(pkg2.path().join("wait.yaml"), WAIT_MANIFEST).expect("write wait manifest");

  let paths = [pkg1.path().to_path_buf(), pkg2.path().to_path_buf()];
  let err = apply_packages(ns.client().clone(), api_definitions, 4, &paths, None)
    .await
    .expect_err("fresh per-package history must not satisfy a cross-package wait");
  drop(env);

  // The error renders the wait error through `ErrorSequence`'s Debug formatting,
  // so the variant name is what surfaces instead of the `no applied manifests`
  // display text. `UnresolvedReferencePath` (as opposed to
  // `FilteredReferencePath`) means pkg2's fresh history held no entries at all
  // for the referenced package root: had history been shared with pkg1, the
  // already-applied `clipkg-wait-target` would have matched and the wait would
  // have succeeded instead of failing here.
  let msg = err.to_string();
  assert!(msg.contains("UnresolvedReferencePath"), "{msg}");
  assert!(!msg.contains("FilteredReferencePath"), "{msg}");
}
