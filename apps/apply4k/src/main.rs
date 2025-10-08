#![feature(error_generic_member_access)]
#![feature(backtrace_frames)]

mod configurable;
mod file_plugin;
mod k8s_parse;
mod kube_package;
mod manifest_plugin;
pub mod source;
mod tar_package;
mod zip_package;

use std::any::Any;
use std::error::Error;
use std::fmt;
use crate::configurable::{Configurable, ImmutableConfigurable};
use crate::file_plugin::FilePlugin;
use crate::kube_package::{ContentBasedHandler, FSPackage, Package, PackageMeta};
use crate::manifest_plugin::ManifestPlugin;
use async_trait::async_trait;
use either::Either;
use futures::{StreamExt, TryFutureExt};
use itertools::Itertools;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::PathBuf;
use tokio;
use tokio::task::JoinSet;
use anyhow::Result;
use thiserror::Error;

trait Context: Sized + Send + Sync {
    type Handler: ContentBasedHandler;
    type FilePlugin: FilePlugin;
    type ManifestPlugin: ManifestPlugin;

    fn for_package(
        &self,
        package: &PackageMeta,
    ) -> impl Future<Output = Result<Self>> + Send;

    fn handler(&self) -> &Self::Handler;
    fn file_plugin(&self) -> &Self::FilePlugin;
    fn manifest_plugin(&self) -> &Self::ManifestPlugin;
}

struct _Context<
    Handler: ContentBasedHandler + ImmutableConfigurable,
    FPlugin: FilePlugin + ImmutableConfigurable,
    MPlugin: ManifestPlugin + ImmutableConfigurable,
> {
    content_handler: Handler,
    file_plugin: FPlugin,
    manifest_plugin: MPlugin,
}
impl<
    Handler: ContentBasedHandler + ImmutableConfigurable + Send + Sync,
    FPlugin: FilePlugin + ImmutableConfigurable + Send + Sync,
    MPlugin: ManifestPlugin + ImmutableConfigurable + Send + Sync,
> Context for _Context<Handler, FPlugin, MPlugin>
{
    type Handler = Handler;
    type FilePlugin = FPlugin;
    type ManifestPlugin = MPlugin;

    async fn for_package(
        &self,
        package: &PackageMeta,
    ) -> Result<_Context<Handler, FPlugin, MPlugin>> {
        let config = &package.options.extra_configuration;

        let content_handler = self.content_handler.with_configuration(&config)?;
        let file_plugin = self.file_plugin.with_configuration(&config)?;
        let manifest_plugin = self.manifest_plugin.with_configuration(&config)?;

        Ok(_Context {
            content_handler,
            file_plugin,
            manifest_plugin,
        })
    }

    fn handler(&self) -> &Self::Handler {
        &self.content_handler
    }

    fn file_plugin(&self) -> &Self::FilePlugin {
        &self.file_plugin
    }

    fn manifest_plugin(&self) -> &Self::ManifestPlugin {
        &self.manifest_plugin
    }
}

use std::fmt::Display;
use anyhow::__private::kind::AdhocKind;
use backtrace::Backtrace;

#[derive(Error, Debug)]
struct MultiError(Vec<anyhow::Error>);
impl Display for MultiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Multiple errors: ")?;
        for err in &self.0 {
            write!(f, "  {}", err)?;
        }
        Ok(())
    }
}

struct Service<C: Context> {
    task_limit: tokio::sync::Semaphore,
    phantom: PhantomData<C>,
}
impl<C: Context> Service<C> {
    fn new(parallelism: usize) -> Self {
        Self {
            task_limit: tokio::sync::Semaphore::new(parallelism),
            phantom: PhantomData,
        }
    }

    async fn apply(&self, context: &C, package: &dyn Package) -> Result<()> {
        let meta = package.package_meta().await;
        let ctx = context.for_package(&meta).await?;
        let parallel_by = &meta.options.parallel_by;
        let sort = &meta.options.sort;

        let children = package.list().await?;
        let grouped = children
            .into_iter()
            .sorted_by(|a, b| parallel_by.compare(a, b))
            .chunk_by(|it| parallel_by.extract(it));

        let sorted = grouped
            .into_iter()
            .sorted_by(|a, b| sort.compare(&a.0, &b.0))
            .map(|it| it.1.collect::<Vec<_>>())
            .collect::<Vec<_>>();

        for group in sorted {
            if group.len() == 1 {
                self.apply_file(&ctx, package.deref(), &meta, &group[0])
                    .await?;
            } else {
                let results = futures::future::join_all(
                    group
                        .iter()
                        .map(|file| self.apply_file(&ctx, package.deref(), &meta, file)),
                )
                .await;

                let errors = results
                    .into_iter()
                    .flat_map(|it| it.err().into_iter())
                    .collect::<Vec<_>>();
                if !errors.is_empty() {
                    // todo
                    return Err(anyhow::Error::from(MultiError(errors)));
                }
            }
        }

        Ok(())
    }

    async fn apply_file(
        &self,
        context: &C,
        package: &dyn Package,
        meta: &PackageMeta,
        file: &str,
    ) -> Result<()> {
        let file = package.open(context.handler(), file).await;
        if let Either::Right(pkg) = file {
            return Box::pin(self.apply(context, pkg.deref())).await;
        }
        let file = file.left().unwrap();
        if !context.file_plugin().can_apply(file.deref()).await {
            return if meta.options.skip_unknown_files {
                Ok(())
            } else {
                Err(anyhow::Error::from(MultiError(Vec::new())))
            };
        }
        let _permit = self.task_limit.acquire().await.unwrap();
        let manifests = context.file_plugin().apply(file.deref()).map_err(|e| anyhow::Error::from(e)).await?;
        let manifests = futures::stream::iter(manifests)
            .then(|manifest| context.manifest_plugin().apply(manifest))
            .flat_map(|it| futures::stream::iter(it))
            .collect::<Vec<_>>()
            .await;
        for manifest in manifests {
            println!(
                "APPLYING {}@{}",
                manifest
                    .raw_object
                    .metadata
                    .name
                    .unwrap_or(String::from("UNKNOWN")),
                manifest.source_document_name
            );
            manifest.raw_object.metadata.annotations.iter().flatten().for_each(|(k, v)| {
                println!("  {}: {}", k, v);
            })
        }
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    let content_handlers = (
        tar_package::TarContent {},
        (zip_package::ZipContent {}, zip_package::ZipContent {}),
    );
    let file_plugins = (
        (file_plugin::ExecutableFilePlugin::default()),
        (file_plugin::ManifestFilePlugin::default()),
    );
    let manifest_plugins = manifest_plugin::HashPlugin::default();
    let context = _Context {
        content_handler: content_handlers,
        file_plugin: file_plugins,
        manifest_plugin: manifest_plugins,
    };
    let root_pkg = FSPackage::from(PathBuf::from(path.clone()));
    let service = Service::new(5);
    service.apply(&context, &root_pkg).await?;
    Ok(())
}

// todo: snaffu + error_stack
