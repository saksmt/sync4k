use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::{RelativePath, ResolvedPath};
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use kube::api::GroupVersionKind;
use kube::core::dynamic::ParseDynamicObjectError;
use snafu::prelude::*;

pub mod crd;

#[derive(Debug, Snafu)]
#[snafu(module, context(suffix(false)))]
pub enum Error {
    #[snafu(display("Kube API error: {source:?}"))]
    KubeApi {
        source: kube::Error,
        backtrace: Backtrace,
    },
    #[snafu(display("Failed to parse wait manifest in {source_document_name}: {source:?}"))]
    Parse {
        source: ParseDynamicObjectError,
        backtrace: Backtrace,
        source_document_name: String,
    },
}

#[derive(Clone)]
pub struct WaitPlugin<'a> {
    kube: kube::Client,
    discovery: &'a ApiDefinitions,
    history: &'a History,
}

#[async_trait]
impl<'a> ManifestPlugin for WaitPlugin<'a> {
    type Error = Error;

    async fn apply(
        &self,
        manifest: KubeObject,
        _manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, Self::Error> {
        if crd::gvk() != &manifest.gvk {
            return Ok(Vec::default());
        }

        let wait_cr = manifest
            .raw_object
            .try_parse::<crd::Wait>()
            .context(error::Parse {
                source_document_name: manifest.source_document_name,
            })?
            .spec;

        let (metadata_based, complex): (Vec<_>, Vec<_>) = wait_cr
            .objects
            .iter()
            .partition(|it| metadata_is_enough(it));

        // kube::runtime::wait::await_condition()
        // kube::runtime::metadata_watcher()

        todo!()
    }
}

fn metadata_is_enough(cr: &crd::WaitObjectSpec) -> bool {
    fn only_state_matchers(matchers: &Vec<crd::StateMatcherSpec>) -> bool {
        matchers
            .iter()
            .all(|it| matches!(it, crd::StateMatcherSpec::State { .. }))
    }
    match cr {
        crd::WaitObjectSpec::ByGVK { to, .. } => only_state_matchers(to),
        crd::WaitObjectSpec::ByReference { to, .. } => only_state_matchers(to),
    }
}

impl<'a> WaitPlugin<'a> {
    fn materialize(
        &self,
        this_manifest_path: &ResolvedPath,
        target_manifest_file_path: &RelativePath,
        take_from_original: &crd::WaitObjectMatchRefSpec,
        filter_manifests: &Option<Vec<crd::ObjectFilter>>,
        conditions: &Vec<crd::StateMatcherSpec>,
    ) -> Vec<MaterializedWaitOptions> {
        let resolved_manifest_path = this_manifest_path.resolve(target_manifest_file_path);
        self.history.get_all(&resolved_manifest_path)
            .flat_map(|it| it.iter())
            .filter(|it| match filter_manifests {
                Some(filter) => manifest_matches(it, filter),
                None => true,
            })
            .map(|it| {
                
            });
        // self.history.get_all(file_reference);
        todo!()
    }
}

fn manifest_matches(manifest: &AppliedManifest, filters: &Vec<crd::ObjectFilter>) -> bool {
    todo!()
}

struct MaterializedWaitOptions {
    of_type: crd::GVK,
    object_filter: Vec<crd::ObjectFilter>,
    conditions: Vec<crd::StateMatcherSpec>,
}
