use crate::k8s_parse;
use crate::k8s_parse::KubeObject;
use crate::package::{Content, content};
use crate::plugins::configurable::NoConfig;
use crate::plugins::file::FilePlugin;
use crate::plugins::file::manifest;
use crate::plugins::file::manifest::ManifestFilePlugin;

use async_trait::async_trait;
use futures::TryFutureExt;
use std::backtrace::Backtrace;
use std::fs::Permissions;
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
        #[from]
        #[backtrace]
        cause: ExecutionError,
    },
}
#[derive(Error, Debug)]
pub enum ExecutionError {
    #[error("Failed executing {script}: command exited with {exit_code}, stderr:\n {stderr}")]
    ScriptFailure {
        script: String,
        exit_code: i32,
        stderr: String,
        #[backtrace]
        backtrace: Backtrace,
    },
    #[error("Failed executing {script} due to: {cause}, temp file: {temp_path}")]
    IOError {
        #[source]
        cause: std::io::Error,
        script: String,
        temp_path: PathBuf,
        #[backtrace]
        backtrace: Backtrace,
    },
}
impl From<k8s_parse::ParseError> for Error {
    fn from(err: k8s_parse::ParseError) -> Self {
        Error::ParseError(err)
    }
}

#[derive(Debug, Clone)]
pub struct ExecutableFilePlugin();

// todo: explicit enabling at least per-package
impl NoConfig for ExecutableFilePlugin {}

impl Default for ExecutableFilePlugin {
    fn default() -> Self {
        Self()
    }
}
impl ExecutableFilePlugin {
    async fn run_command(
        &self,
        script_name: &str,
        original_meta: content::Metadata,
        command_path: &PathBuf,
    ) -> Result<Vec<KubeObject>, Error> {
        let io_error = |e: std::io::Error| -> ExecutionError {
            ExecutionError::IOError {
                script: script_name.to_string(),
                temp_path: command_path.to_path_buf(),
                cause: e,
                backtrace: Backtrace::capture(),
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
                backtrace: Backtrace::capture(),
            }
            .into())
        } else {
            let source = content::FromBytes::new(
                script_name.to_string(),
                String::from("yaml"),
                original_meta,
                out.stdout,
            );
            ManifestFilePlugin::default()
                .apply(&source)
                .await
                .map_err(|e| match e {
                    manifest::Error::ParseError(e) => Error::ParseError(e),
                })
        }
    }
}
#[async_trait]
impl FilePlugin for ExecutableFilePlugin {
    type Error = Error;

    async fn can_apply(&self, source: &dyn Content) -> bool {
        // check if file is readable & executable
        source
            .attributes()
            .await
            .is_ok_and(|meta| meta.permissions & 0o555 == 0o555)
    }

    async fn apply(&self, source: &dyn Content) -> Result<Vec<KubeObject>, Error> {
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
                    backtrace: Backtrace::capture(),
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

            self.run_command(&name, original_meta, &temp_file_path)
                .await
        }
    }
}
