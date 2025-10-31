use async_trait::async_trait;
use either::Either;
use std::ops::Deref;

use crate::k8s_parse::KubeObject;
use crate::package::Content;

#[async_trait]
pub trait FilePlugin {
    type Error: std::error::Error + Send + Sync;

    async fn can_apply(&self, source: &dyn Content) -> bool;
    async fn apply(&self, source: &dyn Content) -> Result<Vec<KubeObject>, Self::Error>;
}

#[async_trait]
impl<A: FilePlugin + Sync> FilePlugin for Box<A> {
    type Error = A::Error;

    async fn can_apply(&self, source: &dyn Content) -> bool {
        self.deref().can_apply(source).await
    }

    async fn apply(&self, source: &dyn Content) -> Result<Vec<KubeObject>, A::Error> {
        self.deref().apply(source).await
    }
}

#[async_trait]
impl<A: FilePlugin + Sync, B: FilePlugin + Sync> FilePlugin for (A, B) {
    type Error = Either<A::Error, B::Error>;

    async fn can_apply(&self, source: &dyn Content) -> bool {
        self.0.can_apply(source).await || self.1.can_apply(source).await
    }

    async fn apply(&self, source: &dyn Content) -> Result<Vec<KubeObject>, Self::Error> {
        if self.0.can_apply(source).await {
            self.0.apply(source).await.map_err(Either::Left)
        } else {
            self.1.apply(source).await.map_err(Either::Right)
        }
    }
}
