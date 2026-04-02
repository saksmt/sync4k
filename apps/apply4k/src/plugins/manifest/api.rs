use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;

use async_trait::async_trait;
use futures::StreamExt;
use itertools::Itertools;
use thiserror::Error;

#[async_trait]
pub trait ManifestPlugin {
    type Error: std::error::Error + Send + Sync;

    async fn apply(
        &self,
        manifest: KubeObject,
        manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, Self::Error>;
}

#[derive(Error, Debug)]
pub enum ErrorSequence<Start: std::error::Error, Then: std::error::Error> {
    #[error("Left error: {0}")]
    Initial(Start),
    #[error("Right error: {0:?}")]
    Subsequent(Vec<Then>),
}

#[async_trait]
impl<A: ManifestPlugin + Sync, B: ManifestPlugin + Sync> ManifestPlugin for (A, B) {
    type Error = ErrorSequence<A::Error, B::Error>;

    async fn apply(
        &self,
        manifest: KubeObject,
        manifest_file_path: ResolvedPath,
    ) -> Result<Vec<KubeObject>, ErrorSequence<A::Error, B::Error>> {
        let result = self
            .0
            .apply(manifest, manifest_file_path.clone())
            .await
            .map_err(ErrorSequence::Initial)?;

        let results = futures::stream::iter(result)
            .then(|manifest| self.1.apply(manifest, manifest_file_path.clone()))
            .flat_map(|it| {
                futures::stream::iter(match it {
                    Ok(results) => results
                        .into_iter()
                        .map(|v| Ok(v))
                        .collect::<Vec<_>>()
                        .into_iter(),
                    Err(e) => vec![Err(e)].into_iter(),
                })
            })
            .collect::<Vec<_>>()
            .await;

        let (results, errors): (Vec<KubeObject>, Vec<B::Error>) =
            results.into_iter().partition_result();

        if errors.is_empty() {
            Ok(results)
        } else {
            Err(ErrorSequence::Subsequent(errors))
        }
    }
}
