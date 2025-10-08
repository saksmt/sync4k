use std::pin::Pin;
use async_trait::async_trait;
use either::Either;
use tokio::io;
use crate::configurable::NoConfig;
use crate::kube_package;
use crate::kube_package::{ContentBasedHandler, Package};
use crate::source::{Source, SourceMetadata};

#[derive(Clone, Debug)]
pub struct ZipContent {}
impl NoConfig for ZipContent {}

#[async_trait]
impl ContentBasedHandler for ZipContent {
    fn handles(&self, file_name: &str) -> kube_package::CanHandle {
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
        Box::new(ZipPackage {})
    }
}

#[derive(Clone, Debug)]
struct ZipSource {
    // can have for example list of compressors or some other options
}
#[async_trait]
impl Source for ZipSource {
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

struct ZipPackage {}
impl ZipPackage {
    async fn open_source(&self, path: &str) -> ZipSource {
        return ZipSource {};
    }
}
#[async_trait]
impl Package for ZipPackage {
    async fn package_meta(&self) -> kube_package::PackageMeta {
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