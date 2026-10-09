use crate::api_definitions::ApiDefinitions;
use crate::history::{AppliedManifest, History};
use crate::k8s_parse::KubeObject;
use crate::package_path::{RelativePath, ResolvedPath};
use crate::plugins::manifest::ManifestPlugin;
use async_trait::async_trait;
use backtrace::Backtrace;
use kube::core::dynamic::ParseDynamicObjectError;
use snafu::prelude::*;

pub mod crd;
pub(crate) mod model;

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
    #[snafu(display("PackageReference wait targets are not yet supported"))]
    UnsupportedPackageReference { backtrace: Backtrace },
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

        let targets: Vec<_> = wait_cr
            .objects
            .0
            .iter()
            .map(model::from_crd)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();

        let (_metadata_based, _complex): (Vec<_>, Vec<_>) =
            targets.iter().partition(|target| target.is_metadata_only());

        // kube::runtime::wait::await_condition()
        // kube::runtime::metadata_watcher()

        todo!()
    }
}

impl<'a> WaitPlugin<'a> {
    /// Phase 4 placeholder for materializing a `PackageReference` target into
    /// concrete `WaitTarget` objects by resolving the referenced manifest.
    #[allow(dead_code)]
    fn materialize(
        &self,
        _this_manifest_path: &ResolvedPath,
        _target_manifest_file_path: &RelativePath,
        _take_from_original: &crd::WaitObjectMatchRefSpec,
        _filter_manifests: &Option<Vec<crd::ObjectSelector>>,
        _conditions: &[crd::WaitTarget],
    ) -> Vec<model::WaitTarget> {
        todo!()
    }
}

/// Phase 4 placeholder for applying manifest filters to an `AppliedManifest`.
#[allow(dead_code)]
fn manifest_matches(_manifest: &AppliedManifest, _filters: &[crd::ObjectSelector]) -> bool {
    todo!()
}
