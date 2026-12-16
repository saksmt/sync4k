use crate::package::config::PACKAGE_CONFIG_FILE;
use crate::package::{Content, meta};
use crate::package::{ContentBasedHandler, Error, Package, PackageMeta, package_default_open};

use crate::package::content;

use async_trait::async_trait;
use either::Either;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FSPackage {
  dir: PathBuf,
  package_meta: PackageMeta,
}
impl FSPackage {
  /// Builds a package from a user-supplied path without an explicit config
  /// override, so an in-tree [`PACKAGE_CONFIG_FILE`] still configures the
  /// package when present. See [`FSPackage::from_with_options`] for how the
  /// path is resolved and routed.
  ///
  /// # Errors
  ///
  /// Returns an IO error when `path` cannot be canonicalized, and
  /// [`Error::InvalidPackage`] when the path cannot be mapped to a package.
  pub fn from(path: PathBuf) -> Result<Box<dyn Package>, Error> {
    Self::from_with_options(path, None)
  }

  /// Builds a package from a user-supplied path, optionally with explicit
  /// [`meta::PackageOptions`] that replace the in-tree package config. The
  /// path is resolved to an absolute form first, so package roots and names
  /// always derive from a real directory: bare relative files
  /// (`apply4k foo.yaml`) and dotted segments (`./apply4k.conf`) can no
  /// longer produce empty or `.` parents. A path that does not exist fails
  /// with the usual IO error instead of being routed anywhere. A path
  /// pointing at an existing package config file ([`PACKAGE_CONFIG_FILE`])
  /// addresses the package that contains it, so `apply4k ./apply4k.conf`
  /// applies the containing directory.
  ///
  /// When `options` is [`Some`], the supplied options are used verbatim for
  /// the top-level package and its in-tree [`PACKAGE_CONFIG_FILE`] is never
  /// read; directories opened from it inherit the same options. When
  /// [`None`], the in-tree config is loaded as [`FSPackage::from`] does,
  /// falling back to default options with a warning on error.
  ///
  /// # Errors
  ///
  /// Returns an IO error when `path` cannot be canonicalized, and
  /// [`Error::InvalidPackage`] when the path cannot be mapped to a package.
  pub fn from_with_options(
    path: PathBuf,
    options: Option<meta::PackageOptions>,
  ) -> Result<Box<dyn Package>, Error> {
    let path = std::fs::canonicalize(path)?;
    if path.is_dir() {
      Ok(Box::new(Self::from_dir_with_options(&path, options)))
    } else if path.is_file() && path.file_name() == Some(std::ffi::OsStr::new(PACKAGE_CONFIG_FILE))
    {
      let dir = path.parent().ok_or(Error::InvalidPackage)?.to_path_buf();
      Ok(Box::new(Self::from_dir_with_options(&dir, options)))
    } else {
      let pkg = SingleFilePackage::from_file_with_options(&path, options)?;
      Ok(Box::new(pkg))
    }
  }

  /// # Panics
  ///
  /// Panics when `dir` has no file name or its file name is not valid UTF-8;
  /// user-supplied paths are normalized in [`FSPackage::from`] so package
  /// roots derived from them always have a name.
  #[must_use]
  pub fn from_dir(dir: &Path) -> Self {
    Self::from_dir_with_options(dir, None)
  }

  fn from_dir_with_options(dir: &Path, options: Option<meta::PackageOptions>) -> Self {
    let options = options.unwrap_or_else(|| match crate::package::config::load(dir) {
      Ok(options) => options,
      Err(error) => {
        tracing::warn!(
          "{error}; falling back to default package options for {}",
          dir.display()
        );
        meta::PackageOptions::default()
      }
    });
    Self {
      dir: dir.to_path_buf(),
      package_meta: PackageMeta {
        // User-supplied paths are normalized in [`FSPackage::from`],
        // so package roots derived from them always have a name.
        name: dir.file_name().unwrap().to_str().unwrap().to_string(),
        options,
      },
    }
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

    let dir_stream =
      tokio_stream::wrappers::ReadDirStream::new(tokio::fs::read_dir(self.dir.clone()).await?);

    // Skip the package config while walking the entries: it configures the
    // package, it is not a manifest to apply (root and nested packages
    // alike).
    let (results, errors): (Vec<String>, Vec<std::io::Error>) = dir_stream
      .filter(|it| {
        it.as_ref()
          .map_or(true, |entry| entry.file_name() != PACKAGE_CONFIG_FILE)
      })
      .map(|it| it.map(|t| t.file_name().to_string_lossy().to_string()))
      .collect::<Vec<_>>()
      .await
      .into_iter()
      .partition_result();

    if errors.is_empty() {
      Ok(results)
    } else {
      Err(Error::MultiError(
        errors.into_iter().map(Error::from).collect(),
      ))
    }
  }

  async fn get_content(&self, path: &str) -> Box<dyn Content> {
    Box::new(content::FromFile::from(self.dir.join(path)))
  }

  async fn open(
    &self,
    registry: &dyn ContentBasedHandler,
    path_str: &str,
  ) -> Either<Box<dyn Content>, Box<dyn Package>> {
    let path = self.dir.join(path_str);
    if path.exists() && path.is_dir() {
      Either::Right(Box::new(Self {
        dir: path,
        package_meta: PackageMeta {
          name: format!("{}/{}", self.package_meta.name, path_str),
          options: self.package_meta.options.clone(),
        },
      }))
    } else {
      package_default_open(self, registry, path_str).await
    }
  }
}

struct SingleFilePackage {
  parent: FSPackage,
  path: String,
  options: meta::PackageOptions,
}
impl SingleFilePackage {
  pub fn from_file_with_options(
    path: &Path,
    options: Option<meta::PackageOptions>,
  ) -> Result<Self, Error> {
    let parent_dir = path.parent().map(std::path::Path::to_path_buf);
    let parent_dir = parent_dir.unwrap_or_else(|| PathBuf::from("/"));
    // An explicit override also replaces the parent directory's in-tree
    // config, which is never read in that case.
    let parent = FSPackage::from_dir_with_options(&parent_dir, options.clone());
    let path_name = path
      .file_name()
      .ok_or(Error::InvalidPackage)?
      .to_string_lossy();
    Ok(Self {
      parent,
      path: path_name.to_string(),
      options: options.unwrap_or_default(),
    })
  }
}
#[async_trait]
impl Package for SingleFilePackage {
  async fn package_meta(&self) -> PackageMeta {
    PackageMeta {
      name: self.path.clone(),
      options: self.options.clone(),
    }
  }

  async fn list(&self) -> Result<Vec<String>, Error> {
    Ok(vec![self.path.clone()])
  }

  async fn get_content(&self, path: &str) -> Box<dyn Content> {
    Box::new(content::FromFile::from(self.parent.dir.join(path)))
  }

  async fn open(
    &self,
    registry: &dyn ContentBasedHandler,
    path: &str,
  ) -> Either<Box<dyn Content>, Box<dyn Package>> {
    self.parent.open(registry, path).await
  }
}
