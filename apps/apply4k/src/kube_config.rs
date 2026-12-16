//! Kubeconfig resolution with optional explicit path and context overrides.

use anyhow::Context;
use kube::config::{KubeConfigOptions, Kubeconfig, KubeconfigError};
use std::path::Path;

/// Loads a [`kube::Config`] with optional explicit file and context overrides.
///
/// Without overrides the config comes from the default resolution
/// (`KUBECONFIG` / `~/.kube/config`) and the file's current context; with
/// them the explicit `kubeconfig` file and `kubecontext` name are used
/// instead.
///
/// When `kubeconfig` and/or `kubecontext` are supplied, read and build
/// failures are wrapped in a message naming the supplied path and/or context
/// so the error chain shows both what was requested and the underlying
/// reason. With no overrides the errors propagate unchanged, exactly as the
/// default `kube::Config::from_kubeconfig` resolution reports them.
///
/// # Errors
///
/// Returns the underlying kubeconfig error, wrapped with the override
/// context described above when any override was supplied.
pub async fn load(
  kubeconfig: Option<&Path>,
  kubecontext: Option<&str>,
) -> anyhow::Result<kube::Config> {
  let source = kubeconfig.map_or_else(Kubeconfig::read, Kubeconfig::read_from);
  let source = wrap_override_error(source, kubeconfig, kubecontext)?;
  wrap_override_error(
    build_config(source, kubecontext).await,
    kubeconfig,
    kubecontext,
  )
}

/// Builds a [`kube::Config`] from an already-read [`Kubeconfig`], selecting
/// `kubecontext` when given and the file's current context otherwise.
///
/// Crate-private so tests can exercise named-context selection against a
/// fixture [`Kubeconfig`] without mutating process environment variables.
///
/// # Errors
///
/// Returns [`KubeconfigError`] when the requested context is unknown or its
/// cluster/user cannot be resolved.
pub(crate) async fn build_config(
  kubeconfig: Kubeconfig,
  kubecontext: Option<&str>,
) -> Result<kube::Config, KubeconfigError> {
  kube::Config::from_custom_kubeconfig(
    kubeconfig,
    &KubeConfigOptions {
      context: kubecontext.map(str::to_owned),
      ..KubeConfigOptions::default()
    },
  )
  .await
}

/// The context message for the supplied overrides: the `--kubeconfig` path
/// and/or the `--kubecontext` name the user asked for, or [`None`] when
/// neither was given and errors must pass through without extra context.
pub(crate) fn error_context_message(
  kubeconfig: Option<&Path>,
  kubecontext: Option<&str>,
) -> Option<String> {
  match (kubeconfig, kubecontext) {
    (Some(path), Some(context)) => Some(format!(
      "failed to load kubeconfig {} with context {context}",
      path.display()
    )),
    (Some(path), None) => Some(format!("failed to load kubeconfig {}", path.display())),
    (None, Some(context)) => Some(format!("failed to load kubeconfig with context {context}")),
    (None, None) => None,
  }
}

/// Wraps a kubeconfig failure with [`error_context_message`] when an
/// override was supplied, and passes it through unchanged otherwise.
fn wrap_override_error<T>(
  result: Result<T, KubeconfigError>,
  kubeconfig: Option<&Path>,
  kubecontext: Option<&str>,
) -> anyhow::Result<T> {
  match error_context_message(kubeconfig, kubecontext) {
    Some(message) => result.context(message),
    None => Ok(result?),
  }
}
