use crate::api_definitions::ApiDefinitions;
use crate::apply_context::ApplyContext;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package::{Package, PackageMeta};
use crate::package_path::PathBuilder;
use crate::plugins::file::FilePlugin;
use crate::plugins::manifest::ManifestPlugin;
use anyhow::{Context, Result, anyhow};
use either::Either;
use futures::TryFutureExt;
use itertools::Itertools;
use std::fmt;
use std::fmt::Display;
use std::marker::PhantomData;
use std::ops::Deref;
use thiserror::Error;
use tokio;

#[derive(Error, Debug)]
pub(crate) struct MultiError(Vec<anyhow::Error>);
impl Display for MultiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Multiple errors: ")?;
        for err in &self.0 {
            write!(f, "\n  {err}")?;
        }
        Ok(())
    }
}

pub struct Service<'a, C: ApplyContext> {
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
    pub fn new(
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

    pub fn history(&self) -> &History {
        &self.history
    }

    pub async fn apply(&self, context: &C, package: &dyn Package, path: PathBuilder) -> Result<()> {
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
                Err(anyhow!(
                    "no file plugin can apply {}/{}",
                    meta.name,
                    file_name
                ))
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

            let gvk = &manifest.gvk;
            let (api, scope) = self.api_definitions.resolve_gvk(gvk).await.ok_or_else(|| {
                anyhow!("failed to resolve gvk {gvk:?} (missing from discovery cache)")
            })?;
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

// todo: snaffu + error_stack

pub(crate) static PATCH_PARAMS: std::sync::LazyLock<kube::api::PatchParams> =
    std::sync::LazyLock::new(|| kube::api::PatchParams::apply("sync4k"));
