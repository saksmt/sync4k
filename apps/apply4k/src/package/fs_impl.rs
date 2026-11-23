use crate::package::config::PACKAGE_CONFIG_FILE;
use crate::package::{Content, meta};
use crate::package::{ContentBasedHandler, Error, Package, PackageMeta, package_default_open};

use crate::package::content;

use async_trait::async_trait;
use either::Either;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct FSPackage {
    dir: PathBuf,
    package_meta: PackageMeta,
}
impl FSPackage {
    /// Builds a package from a user-supplied path. The path is resolved to an
    /// absolute form first, so package roots and names always derive from a
    /// real directory: bare relative files (`apply4k foo.yaml`) and dotted
    /// segments (`./apply4k.conf`) can no longer produce empty or `.`
    /// parents. A path that does not exist fails with the usual IO error
    /// instead of being routed anywhere. A path pointing at an existing
    /// package config file ([`PACKAGE_CONFIG_FILE`]) addresses the package
    /// that contains it, so `apply4k ./apply4k.conf` applies the containing
    /// directory.
    pub fn from(path: PathBuf) -> Result<Box<dyn Package>, Error> {
        let path = std::fs::canonicalize(path)?;
        if path.is_dir() {
            Ok(Box::new(Self::from_dir(path)))
        } else if path.is_file()
            && path.file_name() == Some(std::ffi::OsStr::new(PACKAGE_CONFIG_FILE))
        {
            let dir = path.parent().ok_or(Error::InvalidPackage)?.to_path_buf();
            Ok(Box::new(Self::from_dir(dir)))
        } else {
            let pkg = SingleFilePackage::from_file(path)?;
            Ok(Box::new(pkg))
        }
    }

    pub fn from_dir(dir: PathBuf) -> Self {
        let options = match crate::package::config::load(&dir) {
            Ok(options) => options,
            Err(error) => {
                tracing::warn!(
                    "{error}; falling back to default package options for {}",
                    dir.display()
                );
                meta::PackageOptions::default()
            }
        };
        Self {
            dir: dir.clone(),
            package_meta: PackageMeta {
                // User-supplied paths are normalized in [`FSPackage::from`],
                // so package roots derived from them always have a name.
                name: dir.file_name().unwrap().to_str().unwrap().to_string(),
                options,
            },
        }
    }

    pub fn new(dir: PathBuf, package_meta: PackageMeta) -> Box<dyn Package> {
        Box::new(Self { dir, package_meta })
    }
}
#[async_trait]
impl Package for FSPackage {
    async fn package_meta(&self) -> PackageMeta {
        self.package_meta.clone()
    }

    async fn list(&self) -> Result<Vec<String>, Error> {
        use itertools::Itertools;
        use tokio_stream::StreamExt;

        let dir_stream = tokio_stream::wrappers::ReadDirStream::new(
            tokio::fs::read_dir(self.dir.clone()).await?,
        );

        // Skip the package config while walking the entries: it configures the
        // package, it is not a manifest to apply (root and nested packages
        // alike).
        let (results, errors): (Vec<String>, Vec<std::io::Error>) = dir_stream
            .filter(|it| match it {
                Ok(entry) => entry.file_name() != PACKAGE_CONFIG_FILE,
                Err(_) => true,
            })
            .map(|it| it.map(|t| t.file_name().to_string_lossy().to_string()))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .partition_result();

        if !errors.is_empty() {
            Err(Error::MultiError(
                errors.into_iter().map(Error::from).collect(),
            ))
        } else {
            Ok(results)
        }
    }

    async fn get_content(&self, path: &str) -> Box<dyn Content> {
        content::FromFile::new(self.dir.join(path))
    }

    async fn open(
        &self,
        registry: &dyn ContentBasedHandler,
        path_str: &str,
    ) -> Either<Box<dyn Content>, Box<dyn Package>> {
        let path = self.dir.join(path_str);
        if path.exists() && path.is_dir() {
            Either::Right(Self::new(
                path,
                PackageMeta {
                    name: format!("{}/{}", self.package_meta.name, path_str),
                    options: self.package_meta.options.clone(),
                },
            ))
        } else {
            package_default_open(self, registry, path_str).await
        }
    }
}

struct SingleFilePackage {
    parent: FSPackage,
    path: String,
}
impl SingleFilePackage {
    pub fn from_file(path: PathBuf) -> Result<Self, Error> {
        let parent_pkg = path.parent().map(|it| it.to_path_buf());
        let parent_pkg = parent_pkg.unwrap_or(PathBuf::from("/"));
        let parent_pkg = FSPackage::from_dir(parent_pkg);
        let path_name = path
            .file_name()
            .ok_or(Error::InvalidPackage)?
            .to_string_lossy();
        Ok(Self {
            parent: parent_pkg,
            path: path_name.to_string(),
        })
    }
}
#[async_trait]
impl Package for SingleFilePackage {
    async fn package_meta(&self) -> PackageMeta {
        PackageMeta {
            name: self.path.clone(),
            options: meta::PackageOptions::default(),
        }
    }

    async fn list(&self) -> Result<Vec<String>, Error> {
        Ok(vec![self.path.clone()])
    }

    async fn get_content(&self, path: &str) -> Box<dyn Content> {
        content::FromFile::new(self.parent.dir.join(path))
    }

    async fn open(
        &self,
        registry: &dyn ContentBasedHandler,
        path: &str,
    ) -> Either<Box<dyn Content>, Box<dyn Package>> {
        self.parent.open(registry, path).await
    }
}
