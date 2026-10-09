use crate::package::PackageMeta;
use crate::package::handler::CanHandle;
use crate::package::{Content, ContentBasedHandler};

use async_trait::async_trait;
use either::Either;
use thiserror::Error;

#[async_trait]
pub trait Package: Send + Sync {
    async fn package_meta(&self) -> PackageMeta;
    async fn list(&self) -> Result<Vec<String>, Error>;

    async fn get_content(&self, path: &str) -> Box<dyn Content>;

    async fn open(
        &self,
        registry: &dyn ContentBasedHandler,
        path: &str,
    ) -> Either<Box<dyn Content>, Box<dyn Package>>;
}

// todo: this needs refinement, maybe make it more dynamic...
#[derive(Error, Debug)]
pub enum Error {
    #[error("IO Error: {0}")]
    IOError(#[from] std::io::Error),
    #[error("Error: {0:?}")]
    MultiError(Vec<Error>),
    #[error("Invalid package provided")]
    InvalidPackage,
}
impl From<Vec<Error>> for Error {
    fn from(e: Vec<Error>) -> Self {
        Self::MultiError(e)
    }
}

pub async fn package_default_open<T: Package>(
    s: &T,
    registry: &dyn ContentBasedHandler,
    path: &str,
) -> Either<Box<dyn Content>, Box<dyn Package>> {
    let content = s.get_content(path).await;
    match registry.handles(path) {
        CanHandle::Yes => {
            let result = registry.open(path, content.as_ref()).await;
            Either::Right(result)
        }
        CanHandle::No => Either::Left(content),
        CanHandle::DependsOnContent => {
            if registry.handles_content(path, content.as_ref()) {
                let content = s.get_content(path).await;
                Either::Right(registry.open(path, content.as_ref()).await)
            } else {
                let content = s.get_content(path).await;
                Either::Left(content)
            }
        }
    }
}
