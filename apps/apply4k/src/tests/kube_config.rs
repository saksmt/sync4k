use crate::kube_config::{build_config, error_context_message, load};
use kube::config::Kubeconfig;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const FIXTURE: &str = r"apiVersion: v1
kind: Config
current-context: alpha
clusters:
  - name: alpha-cluster
    cluster:
      server: https://127.0.0.1:6443
  - name: beta-cluster
    cluster:
      server: https://127.0.0.1:7443
contexts:
  - name: alpha
    context:
      cluster: alpha-cluster
      user: alpha-user
  - name: beta
    context:
      cluster: beta-cluster
      user: beta-user
users:
  - name: alpha-user
    user: {}
  - name: beta-user
    user: {}
";

fn fixture_file(dir: &TempDir) -> PathBuf {
  let path = dir.path().join("kubeconfig.yaml");
  std::fs::write(&path, FIXTURE).expect("write fixture kubeconfig");
  path
}

fn assert_server(config: &kube::Config, expected: &str) {
  let expected = expected
    .parse::<http::Uri>()
    .expect("fixture server is a URI");
  assert_eq!(config.cluster_url, expected, "selected cluster server");
}

/// Asserts the formatted error chain names every `needle` and keeps a
/// nonempty cause below the top context.
fn assert_chain_names(err: &anyhow::Error, needles: &[&str]) {
  let chain = format!("{err:#}");
  for needle in needles {
    assert!(
      chain.contains(needle),
      "error chain {chain:?} must contain {needle:?}"
    );
  }
  let mut sources = err.chain();
  sources.next();
  let cause = sources.next().expect("error must keep its cause");
  assert!(!cause.to_string().is_empty(), "cause must be nonempty");
}

#[tokio::test]
async fn explicit_path_without_context_selects_current_context() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = fixture_file(&dir);
  let config = load(Some(&path), None)
    .await
    .expect("fixture kubeconfig loads");
  assert_server(&config, "https://127.0.0.1:6443");
}

#[tokio::test]
async fn explicit_path_with_context_selects_named_context() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = fixture_file(&dir);
  let config = load(Some(&path), Some("beta"))
    .await
    .expect("beta context exists");
  assert_server(&config, "https://127.0.0.1:7443");
}

#[tokio::test]
async fn fixture_selects_named_and_current_context_without_env_mutation() {
  let config = build_config(
    Kubeconfig::from_yaml(FIXTURE).expect("fixture parses"),
    Some("beta"),
  )
  .await
  .expect("beta context exists");
  assert_server(&config, "https://127.0.0.1:7443");

  let config = build_config(
    Kubeconfig::from_yaml(FIXTURE).expect("fixture parses"),
    None,
  )
  .await
  .expect("current context resolves");
  assert_server(&config, "https://127.0.0.1:6443");
}

#[tokio::test]
async fn fixture_unknown_context_is_an_error() {
  let err = build_config(
    Kubeconfig::from_yaml(FIXTURE).expect("fixture parses"),
    Some("missing"),
  )
  .await
  .expect_err("no such context");
  assert!(err.to_string().contains("missing"), "{err}");
}

#[tokio::test]
async fn missing_explicit_file_errors_with_path_and_cause() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = dir.path().join("absent.yaml");
  let err = load(Some(&path), None)
    .await
    .expect_err("file does not exist");
  assert_chain_names(&err, &[path.display().to_string().as_str()]);
}

#[tokio::test]
async fn directory_as_explicit_file_errors_with_path_and_cause() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = dir.path().to_path_buf();
  let err = load(Some(&path), None)
    .await
    .expect_err("directories are not kubeconfigs");
  assert_chain_names(&err, &[path.display().to_string().as_str()]);
}

#[tokio::test]
async fn malformed_yaml_file_errors_with_path_and_cause() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = dir.path().join("broken.yaml");
  std::fs::write(&path, "[1, 2").expect("write malformed fixture");
  let err = load(Some(&path), None)
    .await
    .expect_err("malformed YAML fails");
  assert_chain_names(&err, &[path.display().to_string().as_str()]);
}

#[tokio::test]
async fn unknown_context_with_explicit_path_names_both_and_cause() {
  let dir = tempfile::tempdir().expect("fixture dir");
  let path = fixture_file(&dir);
  let err = load(Some(&path), Some("missing"))
    .await
    .expect_err("no such context");
  assert_chain_names(&err, &[path.display().to_string().as_str(), "missing"]);
  let cause = err.chain().nth(1).expect("cause").to_string();
  assert!(
    cause.contains("failed to load current context"),
    "cause must carry the underlying reason: {cause}"
  );
}

#[test]
fn error_context_message_names_the_requested_overrides() {
  let path = Path::new("/tmp/fixture-kubeconfig");

  assert!(error_context_message(None, None).is_none());

  let context_only = error_context_message(None, Some("beta")).expect("context-only message");
  assert!(context_only.contains("beta"), "{context_only}");

  let path_only = error_context_message(Some(path), None).expect("path-only message");
  assert!(path_only.contains("/tmp/fixture-kubeconfig"), "{path_only}");

  let combined = error_context_message(Some(path), Some("beta")).expect("combined message");
  assert!(
    combined.contains("/tmp/fixture-kubeconfig"),
    "combined message must name the path: {combined}"
  );
  assert!(
    combined.contains("beta"),
    "combined message must name the context: {combined}"
  );
}
