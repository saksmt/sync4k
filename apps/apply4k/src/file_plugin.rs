use crate::configurable::{Configurable, NoConfig};
use crate::{k8s_parse, source};
use crate::k8s_parse::KubeObject;
use crate::source::{ByteSource, FileSource, Source};
use async_trait::async_trait;
use futures::TryFutureExt;
use k8s_parse::KubeObjectParser;
use optfield::optfield;
use serde::Deserialize;
use serde_json::Value;
use std::backtrace::Backtrace;
use std::fmt::Display;
use std::fs::Permissions;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("File plugin IO error: {cause}")]
    IOError {
        #[from]
        cause: std::io::Error,
        backtrace: Backtrace,
    },
    #[error("Parse error: {0}")]
    ParseError(k8s_parse::ParseError),
    #[error(transparent)]
    ExecutionError {
        #[from] #[backtrace] cause: ExecutionError,
    }
}
#[derive(Error, Debug)]
pub enum ExecutionError {
    #[error("Failed executing {script}: command exited with {exit_code}, stderr:\n {stderr}")]
    ScriptFailure {
        script: String,
        exit_code: i32,
        stderr: String,
        #[backtrace] backtrace: Backtrace
    },
    #[error("Failed executing {script} due to: {cause}, temp file: {temp_path}")]
    IOError {
        #[source]
        cause: std::io::Error,
        script: String,
        temp_path: PathBuf,
        #[backtrace] backtrace: Backtrace
    },
}
impl From<k8s_parse::ParseError> for Error {
    fn from(err: k8s_parse::ParseError) -> Self {
        Error::ParseError(err)
    }
}

#[async_trait]
pub trait FilePlugin {
    async fn can_apply(&self, source: &dyn Source) -> bool;
    async fn apply(&self, source: &dyn Source) -> Result<Vec<KubeObject>, Error>;
}

#[async_trait]
impl<A: FilePlugin + Sync> FilePlugin for Box<A> {
    async fn can_apply(&self, source: &dyn Source) -> bool {
        self.deref().can_apply(source).await
    }

    async fn apply(&self, source: &dyn Source) -> Result<Vec<KubeObject>, Error> {
        self.deref().apply(source).await
    }
}

#[async_trait]
impl<A: FilePlugin + Sync, B: FilePlugin + Sync> FilePlugin for (A, B) {
    async fn can_apply(&self, source: &dyn Source) -> bool {
        self.0.can_apply(source).await || self.1.can_apply(source).await
    }

    async fn apply(&self, source: &dyn Source) -> Result<Vec<KubeObject>, Error> {
        if self.0.can_apply(source).await {
            self.0.apply(source).await
        } else {
            self.1.apply(source).await
        }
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
    fn configure(&mut self, json: &serde_json::Value) -> Result<(), crate::configurable::Error> {
        let update = _ManifestFilePluginConfigUpdate::deserialize(json)
            .map_err(|e| crate::configurable::Error::ConfigurationError())?;
        self.config.apply_from(update);
        Ok(())
    }
}
#[async_trait]
impl FilePlugin for ManifestFilePlugin {
    async fn can_apply(&self, source: &dyn Source) -> bool {
        let ext = source.extension();
        ext == "yaml" || ext == "yml" || ext == "json"
    }

    async fn apply(&self, source: &dyn Source) -> Result<Vec<KubeObject>, Error> {
        source.parse().await.map_err(Error::from)
    }
}

#[derive(Debug, Clone)]
pub struct ExecutableFilePlugin();

impl NoConfig for ExecutableFilePlugin {}

impl Default for ExecutableFilePlugin {
    fn default() -> Self {
        Self()
    }
}
impl ExecutableFilePlugin {
    async fn run_command(&self, script_name: &str, original_meta: source::SourceMetadata, command_path: &PathBuf) -> Result<Vec<KubeObject>, Error> {
        let io_error = |e: std::io::Error| -> ExecutionError {
            ExecutionError::IOError {
                script: script_name.to_string(),
                temp_path: command_path.to_path_buf(),
                cause: e,
                backtrace: Backtrace::capture()
            }
        };
        let out =
            tokio::process::Command::from(std::process::Command::new(command_path.to_path_buf()))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .map_err(io_error)
                .await?;
        if !out.status.success() {
            // todo
            Err(ExecutionError::ScriptFailure {
                script: script_name.to_string(),
                exit_code: out.status.code().unwrap_or(-1),
                stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                backtrace: Backtrace::capture()
            }
                .into())
        } else {
            let source = ByteSource::new(script_name.to_string(), String::from("yaml"), original_meta, out.stdout);
            ManifestFilePlugin::default().apply(&source).await
        }
    }
}
#[async_trait]
impl FilePlugin for ExecutableFilePlugin {
    async fn can_apply(&self, source: &dyn Source) -> bool {
        // check if file is readable & executable
        source
            .attributes()
            .await
            .is_ok_and(|meta| meta.permissions & 0o555 == 0o555)
    }

    async fn apply(&self, source: &dyn Source) -> Result<Vec<KubeObject>, Error> {
        let name = source.symbolic_name();
        let original_meta = source
            .attributes()
            .await?
            // drop executable bit
            .with_permissions_mask(0o666);

        if let Some(path) = source.fs_path() {
            self.run_command(&name, original_meta, &path).await
        } else {
            let temp_dir = tempfile::tempdir()?;
            let temp_file_path = temp_dir.path().join(name.to_string());
            let io_error = |e: std::io::Error| -> ExecutionError {
                ExecutionError::IOError {
                    script: name.to_string(),
                    temp_path: temp_file_path.to_path_buf(),
                    cause: e,
                    backtrace: Backtrace::capture()
                }
            };

            {
                let mut contents = source.open().map_err(io_error).await?;
                let mut temp_file = tokio::fs::File::create(temp_file_path.to_path_buf())
                    .map_err(io_error)
                    .await?;
                tokio::io::copy(&mut contents, &mut temp_file).await?;
                temp_file
                    .set_permissions(Permissions::from_mode(0o755))
                    .await
                    .map_err(io_error)?;
            }

            self.run_command(&name, original_meta, &temp_file_path).await
        }
    }
}
