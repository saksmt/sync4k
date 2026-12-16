//! Sequential application of multiple top-level packages.

use crate::api_definitions::ApiDefinitions;
use crate::apply_context::BaseApplyContext;
use crate::history::History;
use crate::package::FSPackage;
use crate::package::meta::PackageOptions;
use crate::package_path::PathBuilder;
use crate::plugins::file::{ExecutableFilePlugin, ManifestFilePlugin};
use crate::plugins::manifest::wait::WaitPlugin;
use crate::plugins::manifest::{HashingPlugin, SkipAlreadyAppliedPlugin};
use crate::plugins::package::NullContentHandler;
use crate::service::Service;
use std::path::PathBuf;

/// Applies each top-level package path in `packages`, strictly one after
/// another in the given order.
///
/// Every package gets its own `Service` (with a semaphore of `parallelism`),
/// its own fresh `History`, and the standard apply pipeline, so `Wait`
/// references and recorded paths only ever see manifests from that package's
/// own tree, starting at the package root. `options_override`, when given,
/// replaces the in-tree package config of every top-level package.
///
/// A failure aborts the remaining packages and propagates; packages applied
/// before the failure stay applied.
///
/// # Errors
///
/// Returns the package construction error when a path cannot be opened as a
/// package, or the apply error reported by the pipeline for the failing
/// package.
pub async fn apply_packages(
  client: kube::Client,
  api_definitions: &ApiDefinitions,
  parallelism: usize,
  packages: &[PathBuf],
  options_override: Option<&PackageOptions>,
) -> anyhow::Result<()> {
  for path in packages {
    let service = Service::<BaseApplyContext<_, _, _>>::new(
      parallelism,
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
    let package = FSPackage::from_with_options(path.clone(), options_override.cloned())?;
    service
      .apply(&context, &*package, PathBuilder::new())
      .await?;
  }
  Ok(())
}
