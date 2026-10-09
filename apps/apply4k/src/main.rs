#![feature(error_generic_member_access)]
#![feature(backtrace_frames)]
#![feature(never_type)]
#![feature(duration_constructors)]
#![feature(duration_constructors_lite)]
extern crate core;

mod api_definitions;
mod apply_context;
mod history;
mod k8s;
mod k8s_parse;
mod package;
mod package_path;
mod plugins;
mod util;

use crate::apply_context::{ApplyContext, BaseApplyContext};
use crate::history::{AppliedManifest, History};
use crate::package_path::{PathBuilder, ResolvedPath, ResolvedPathElement};
use crate::plugins::file::FilePlugin;
use anyhow::{Context, Result, anyhow};
use either::Either;
use futures::{StreamExt, TryFutureExt, TryStreamExt};
use itertools::Itertools;
use plugins::{Configurable, ImmutableConfigurable};
use std::any::Any;
use std::collections::{LinkedList, VecDeque};
use std::error::Error;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::PathBuf;
use thiserror::Error;
use tokio;

use crate::api_definitions::ApiDefinitions;
use crate::k8s_parse::KubeObject;
use crate::package::{ContentBasedHandler, FSPackage, Package, PackageMeta};
use crate::plugins::manifest::ManifestPlugin;
use anyhow::__private::kind::AdhocKind;
use kube::{Resource, ResourceExt};
use std::fmt::Display;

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

struct Service<'a, C: ApplyContext> {
    task_limit: tokio::sync::Semaphore,
    client: kube::Client,
    api_definitions: &'a ApiDefinitions,
    history: History,
    phantom: PhantomData<C>,
}
impl<'a, C: ApplyContext> Service<'a, C>
where
    <<C as ApplyContext>::ManifestPlugin as ManifestPlugin>::Error: 'static,
    <<C as ApplyContext>::FilePlugin as FilePlugin>::Error: 'static,
{
    fn new(
        parallelism: usize,
        client: kube::Client,
        api_definitions: &'a ApiDefinitions,
        history: History,
    ) -> Self {
        Self {
            task_limit: tokio::sync::Semaphore::new(parallelism),
            client,
            api_definitions,
            history,
            phantom: PhantomData,
        }
    }

    pub(crate) fn history(&self) -> &History {
        &self.history
    }

    async fn apply(&self, context: &C, package: &dyn Package, path: PathBuilder) -> Result<()> {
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
                self.apply_file(&ctx, package.deref(), &meta, &group[0], path.clone())
                    .await?;
            } else {
                let results =
                    futures::future::join_all(group.iter().map(|file| {
                        self.apply_file(&ctx, package.deref(), &meta, file, path.clone())
                    }))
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
        path: PathBuilder,
    ) -> Result<()> {
        let file_name = file;
        let child_path = path.add_child(file_name);
        let file = package.open(context.handler(), file).await;
        if let Either::Right(pkg) = file {
            return Box::pin(self.apply(context, pkg.deref(), child_path)).await;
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
        let manifests = context
            .file_plugin()
            .apply(file.deref())
            .map_err(|e| anyhow::Error::from(e))
            .await?;
        let manifests = futures::future::join_all(manifests.into_iter().map(|manifest| {
            context
                .manifest_plugin()
                .apply(manifest, child_path.clone().build())
                .map_err(|e| anyhow::Error::from(e))
        }))
        .await;
        let (manifests, errors) =
            manifests.into_iter().partition_result() as (Vec<Vec<KubeObject>>, Vec<anyhow::Error>);
        if !errors.is_empty() {
            // todo
            let package_name = &meta.name;
            let err = MultiError(errors);
            return Err(anyhow::anyhow!(
                "failed to process manifests of {package_name}/{file_name}: {err}"
            ));
        }
        let manifests = manifests.into_iter().flatten().collect_vec();
        let mut applied_manifests = Vec::new();
        for manifest in manifests {
            println!("APPLYING from {}", manifest.source_document_name);
            println!(
                "GVK: {}.{}/{}",
                &manifest.gvk.group, &manifest.gvk.version, &manifest.gvk.kind
            );
            println!(
                "NAME: {}",
                &manifest
                    .raw_object
                    .metadata
                    .name
                    .as_ref()
                    .unwrap_or(&String::from("UNKNOWN"))
            );
            println!(
                "NAMESPACE: {}",
                &manifest
                    .raw_object
                    .metadata
                    .namespace
                    .as_ref()
                    .unwrap_or(&String::from("UNKNOWN"))
            );
            manifest
                .raw_object
                .metadata
                .annotations
                .iter()
                .flatten()
                .for_each(|(k, v)| {
                    println!("  {}: {}", k, v);
                });

            let (api, scope) = self
                .api_definitions
                .resolve_gvk(&manifest.gvk)
                .await
                .ok_or(anyhow!("failed to resolve gvk"))?;
            println!("{api:?}");
            let api: kube::Api<kube::api::DynamicObject> =
                match (&scope, &manifest.raw_object.metadata.namespace) {
                    (kube::discovery::Scope::Cluster, _) => {
                        kube::api::Api::all_with(self.client.clone(), &api)
                    }
                    (_, Some(ns)) => {
                        kube::api::Api::namespaced_with(self.client.clone(), &ns, &api)
                    }
                    (_, None) => kube::api::Api::default_namespaced_with(self.client.clone(), &api),
                };
            let manifest_json = serde_json::to_value(&manifest.raw_object)?;
            let pkg_name = &meta.name;
            api.patch(
                &manifest
                    .raw_object
                    .metadata
                    .name
                    .as_ref()
                    .ok_or(anyhow!("missing name"))?,
                &PATCH_PARAMS,
                &kube::api::Patch::Apply(&manifest_json),
            )
            .await
            .context(format!(
                "failed to apply manifest of {pkg_name}/{file_name} (scope: {scope:?}): \n\n"
            ))?;
            self.api_definitions.add_from_dynobject(&manifest).await?;
            applied_manifests.push(AppliedManifest {
                gvk: manifest.gvk.clone(),
                name: manifest
                    .raw_object
                    .metadata
                    .name
                    .clone()
                    .unwrap_or_else(|| String::from("UNKNOWN")),
                namespace: manifest.raw_object.metadata.namespace.clone(),
                labels: manifest
                    .raw_object
                    .metadata
                    .labels
                    .clone()
                    .unwrap_or_default(),
                annotations: manifest
                    .raw_object
                    .metadata
                    .annotations
                    .clone()
                    .unwrap_or_default(),
            });
        }
        self.history.add(path.build(), applied_manifests);
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    use kube::CustomResourceExt;

    let crd = plugins::manifest::wait::crd::Wait::crd();
    let ser = serde_yaml::to_string(&crd)?;
    println!("{}", ser);

    use apply4k::util::timeout::Timeout;

    println!("{}", Timeout::try_from("P1W25DT12H31.5S")?);
    println!("{}", Timeout::try_from("P1W25DT12H31.5S")?.to_iso8601());

    println!();

    // 1 hour 7 minutes 2 seconds 3 microseconds 5 nanoseconds
    println!(
        "{}",
        Timeout::try_from("1h 2s3micro 7 minutes 5nanoseconds 60minutes")?
    );
    println!(
        "{}",
        Timeout::try_from("1h 2s3micro 7 minutes 5nanoseconds")?.to_iso8601()
    );

    Ok(())
}

async fn run() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    let content_handlers = (
        plugins::package::TarHandler {},
        (
            plugins::package::ZipHandler {},
            plugins::package::ZipHandler {},
        ),
    );
    let file_plugins = (
        (plugins::file::ExecutableFilePlugin::default()),
        (plugins::file::ManifestFilePlugin::default()),
    );

    let kube_config_options = kube::config::KubeConfigOptions::default();
    let kube_config = kube::Config::from_kubeconfig(&kube_config_options).await?;
    let kube_client = kube::Client::try_from(kube_config)?;
    let discovery = kube::Discovery::new(kube_client.clone());
    let mut api_definitions = ApiDefinitions::new();
    api_definitions.init_from_k8s(kube_client.clone()).await?;

    kube_client.apiserver_version().await?;

    let service = Service::<BaseApplyContext<_, _, _>>::new(
        5,
        kube_client.clone(),
        &api_definitions,
        History::new(),
    );

    let manifest_plugins = (
        plugins::manifest::HashingPlugin::default(),
        (
            plugins::manifest::SkipAlreadyAppliedPlugin::new_default(
                kube_client.clone(),
                &api_definitions,
            ),
            plugins::manifest::wait::WaitPlugin::new(
                kube_client.clone(),
                &api_definitions,
                service.history(),
            ),
        ),
    );
    let context = BaseApplyContext {
        content_handler: content_handlers,
        file_plugin: file_plugins,
        manifest_plugin: manifest_plugins,
    };
    let pkg = FSPackage::from(PathBuf::from(path.clone()))?;
    service
        .apply(&context, pkg.deref(), PathBuilder::new())
        .await?;

    Ok(())
}

// todo: snaffu + error_stack

static PATCH_PARAMS: std::sync::LazyLock<kube::api::PatchParams> =
    std::sync::LazyLock::new(|| kube::api::PatchParams::apply("sync4k"));
