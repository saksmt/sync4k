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

        let (_metadata_based, _complex): (Vec<_>, Vec<_>) = wait_cr
            .objects
            .0
            .iter()
            .partition(|it| metadata_is_enough(it));

        // kube::runtime::wait::await_condition()
        // kube::runtime::metadata_watcher()

        todo!()
    }
}

fn metadata_is_enough(cr: &crd::WaitObjectSpec) -> bool {
    fn only_presence_matchers(matchers: &Vec<crd::WaitTarget>) -> bool {
        matchers
            .iter()
            .all(|it| matches!(it, crd::WaitTarget::Presence(..)))
    }
    match cr {
        crd::WaitObjectSpec::Resource(resource) => only_presence_matchers(&resource.wait_for),
        crd::WaitObjectSpec::PackageReference(reference) => {
            only_presence_matchers(&reference.wait_for)
        }
    }
}

impl<'a> WaitPlugin<'a> {
    #[allow(dead_code)]
    fn materialize(
        &self,
        _this_manifest_path: &ResolvedPath,
        _target_manifest_file_path: &RelativePath,
        _take_from_original: &crd::WaitObjectMatchRefSpec,
        _filter_manifests: &Option<Vec<crd::ObjectSelector>>,
        _conditions: &Vec<crd::WaitTarget>,
    ) -> Vec<MaterializedWaitOptions> {
        todo!()
    }
}

#[allow(dead_code)]
fn manifest_matches(_manifest: &AppliedManifest, _filters: &Vec<crd::ObjectSelector>) -> bool {
    todo!()
}

#[allow(dead_code)]
struct MaterializedWaitOptions {
    api_resource: crd::GVK,
    object_selector: Vec<crd::ObjectSelector>,
    wait_for: Vec<crd::WaitTarget>,
}
