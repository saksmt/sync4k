// TEMPORARY SOLUTION, TO BE CHANGED
//! Temporary `apply4k.conf` JSON loader. The schema is not stable; this module
//! exists only to bootstrap `PackageOptions` from a package directory until the
//! real configuration design lands.

use crate::package::meta::{Extractor, PackageOptions, SortOptions};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// File name of the per-package configuration.
///
/// Configuration, not a manifest: it must never enter the apply set, so
/// [`crate::package::FSPackage::list`] skips it (root and nested packages
/// alike) and [`crate::package::FSPackage::from`] treats a path pointing at it
/// as the package that contains it.
pub const PACKAGE_CONFIG_FILE: &str = "apply4k.conf";

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
struct ExtractorConfig {
  separator: String,
  numeric: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
struct SortConfig {
  by: ExtractorConfig,
  ascending: bool,
  nulls_first: bool,
}
impl Default for SortConfig {
  fn default() -> Self {
    Self {
      by: ExtractorConfig::default(),
      ascending: true,
      nulls_first: true,
    }
  }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
struct Apply4kConf {
  parallel_by: ExtractorConfig,
  sort: SortConfig,
  skip_unknown_files: bool,
  plugin_config: serde_json::Value,
}
impl Default for Apply4kConf {
  fn default() -> Self {
    Self {
      parallel_by: ExtractorConfig::default(),
      sort: SortConfig::default(),
      skip_unknown_files: true,
      plugin_config: serde_json::Value::Object(serde_json::Map::new()),
    }
  }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
  #[error("failed to read config file {path}: {source}")]
  Read {
    path: PathBuf,
    source: std::io::Error,
  },
  #[error("failed to parse config file {path}: {source}")]
  Parse {
    path: PathBuf,
    source: serde_json::Error,
  },
  #[error("invalid regex for field `{field}` in config file {path}: {source}")]
  InvalidRegex {
    path: PathBuf,
    field: &'static str,
    source: regex::Error,
  },
}

/// Loads the [`PACKAGE_CONFIG_FILE`] in `dir` into [`PackageOptions`].
///
/// A missing config file yields [`PackageOptions::default()`]; malformed
/// content or an invalid separator regex yields [`Error`] naming the file
/// and cause.
///
/// # Errors
///
/// Returns [`Error::Read`] when the config file exists but cannot be read,
/// [`Error::Parse`] when its content is not valid JSON, and
/// [`Error::InvalidRegex`] when a separator is not a valid regular expression.
pub fn load(dir: &Path) -> Result<PackageOptions, Error> {
  let path = dir.join(PACKAGE_CONFIG_FILE);
  let contents = match std::fs::read_to_string(&path) {
    Ok(contents) => contents,
    Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
      return Ok(PackageOptions::default());
    }
    Err(source) => return Err(Error::Read { path, source }),
  };
  parse(&contents, &path)
}

/// Loads the package config at the exact file `path` into [`PackageOptions`].
///
/// Unlike [`load`], there is no missing-file fallback: the file must exist
/// and be readable, and its content must be a valid config. Every failure
/// names `path` and the underlying cause.
///
/// # Errors
///
/// Returns [`Error::Read`] when `path` cannot be read (a missing file or a
/// directory in its place), [`Error::Parse`] when its content is not valid
/// JSON, and [`Error::InvalidRegex`] when a separator is not a valid regular
/// expression.
pub fn load_file(path: &Path) -> Result<PackageOptions, Error> {
  let contents = std::fs::read_to_string(path).map_err(|source| Error::Read {
    path: path.to_path_buf(),
    source,
  })?;
  parse(&contents, path)
}

fn parse(contents: &str, path: &Path) -> Result<PackageOptions, Error> {
  let conf: Apply4kConf = serde_json::from_str(contents).map_err(|source| Error::Parse {
    path: path.to_path_buf(),
    source,
  })?;
  into_options(conf, path)
}

fn into_options(conf: Apply4kConf, path: &Path) -> Result<PackageOptions, Error> {
  let parallel_by = Extractor::prefix(&conf.parallel_by.separator, conf.parallel_by.numeric)
    .map_err(|source| Error::InvalidRegex {
      path: path.to_path_buf(),
      field: "parallelBy.separator",
      source,
    })?;
  let sort_by =
    Extractor::prefix(&conf.sort.by.separator, conf.sort.by.numeric).map_err(|source| {
      Error::InvalidRegex {
        path: path.to_path_buf(),
        field: "sort.by.separator",
        source,
      }
    })?;

  Ok(PackageOptions {
    sort: SortOptions {
      by: sort_by,
      ascending: conf.sort.ascending,
      nulls_first: conf.sort.nulls_first,
    },
    parallel_by,
    skip_unknown_files: conf.skip_unknown_files,
    extra_configuration: conf.plugin_config,
  })
}
