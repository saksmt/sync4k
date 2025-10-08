use std::ops::Deref;
use std::pin::Pin;
use async_trait::async_trait;
use either::Either;
use serde_json::Value;
use tokio::io;
use crate::configurable::NoConfig;
use crate::kube_package;
use crate::kube_package::{ContentBasedHandler, Package};
use crate::source::{Source, SourceMetadata};

#[derive(Clone, Debug)]
pub struct TarContent {}
impl NoConfig for TarContent {}

#[async_trait]
impl ContentBasedHandler for TarContent {
    fn handles(&self, file_name: &str) -> crate::kube_package::CanHandle {
        if file_name.ends_with(".tar") {
            crate::kube_package::CanHandle::Yes
        } else {
            crate::kube_package::CanHandle::No
        }
    }

    fn handles_content(&self, file_name: &str, content: &dyn Source) -> bool {
        todo!()
    }

    async fn open(&self, path: &str, content: &dyn Source) -> Box<dyn Package> {
        Box::new(TarPackage {})
    }
}

#[derive(Clone, Debug)]
struct TarSource {
    // can have for example list of compressors or some other options
}
#[async_trait]
impl Source for TarSource {
    async fn open(&self) -> Result<Pin<Box<dyn io::AsyncRead + Send>>, std::io::Error> {
        todo!()
    }

    fn extension(&self) -> String {
        todo!()
    }

    fn symbolic_name(&self) -> String {
        todo!()
    }

    async fn attributes(&self) -> Result<SourceMetadata, std::io::Error> {
        todo!()
    }
}

struct TarPackage {}
impl TarPackage {
    async fn open_source(&self, path: &str) -> TarSource {
        return TarSource {};
    }
}
#[async_trait]
impl crate::kube_package::Package for TarPackage {
    async fn package_meta(&self) -> crate::kube_package::PackageMeta {
        todo!()
    }

    async fn list(&self) -> Result<Vec<String>, kube_package::Error> {
        todo!()
    }

    async fn open_source(&self, path: &str) -> Box<dyn Source> {
        todo!()
    }

    async fn open(&self, registry: &dyn ContentBasedHandler, path: &str) -> Either<Box<dyn Source>, Box<dyn Package>> {
        kube_package::package_default_open(self, registry, path).await
    }
}