use async_trait::async_trait;
use optfield::optfield;
use serde::Deserialize;
use thiserror::Error;

use crate::k8s_parse;
use crate::k8s_parse::{KubeObject, KubeObjectParser};
use crate::package::Content;
use crate::plugins::Configurable;
use crate::plugins::file::FilePlugin;

#[derive(Debug, Clone)]
pub struct ManifestFilePlugin {
    config: ManifestFilePluginConfig,
}
impl Default for ManifestFilePlugin {
    fn default() -> Self {
        Self {
            config: ManifestFilePluginConfig::default(),
        }
    }
}
impl Configurable for ManifestFilePlugin {
    fn configure(
        &mut self,
        json: &serde_json::Value,
    ) -> Result<(), crate::plugins::configurable::Error> {
        let update = _ManifestFilePluginConfigUpdate::deserialize(json)
            .map_err(|e| crate::plugins::configurable::Error::ConfigurationError())?;
        self.config.apply_from(update);
        Ok(())
    }
}
#[async_trait]
impl FilePlugin for ManifestFilePlugin {
    type Error = Error;

    async fn can_apply(&self, source: &dyn Content) -> bool {
        let ext = source.extension();
        ext == "yaml" || ext == "yml" || ext == "json"
    }

    async fn apply(&self, source: &dyn Content) -> Result<Vec<KubeObject>, Self::Error> {
        source.parse().await.map_err(Error::from)
    }
}

#[derive(Error, Debug)]
pub enum Error {
    #[error("Parse error: {0}")]
    ParseError(k8s_parse::ParseError),
}
impl From<k8s_parse::ParseError> for Error {
    fn from(err: k8s_parse::ParseError) -> Self {
        Error::ParseError(err)
    }
}

pub const DEFAULT_SUPPORTED_EXTENSIONS: &[&str] = &["yaml", "yml", "json"];

#[optfield(_ManifestFilePluginConfigUpdate, attrs, field_attrs=add(serde(default)), merge_fn=apply_from)]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFilePluginConfig {
    supported_extensions: Vec<String>,
}
impl Default for ManifestFilePluginConfig {
    fn default() -> Self {
        Self {
            supported_extensions: DEFAULT_SUPPORTED_EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}
