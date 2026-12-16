use crate::package::config::PACKAGE_CONFIG_FILE;
use crate::package::meta::{Extractor, PackageOptions, SortOptions};
use crate::package::{FSPackage, Package};
use crate::plugins::package::NullContentHandler;
use either::Either;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use tempfile::tempdir;

/// In-tree config deliberately conflicting with [`supplied_options`].
const IN_TREE_CONF: &str = r#"{
        "parallelBy": { "separator": "_", "numeric": false },
        "sort": { "by": { "separator": "__", "numeric": false } },
        "skipUnknownFiles": true,
        "pluginConfig": { "inTree": true }
    }"#;

fn in_tree_options() -> PackageOptions {
  PackageOptions {
    sort: SortOptions {
      by: Extractor::prefix("__", false).unwrap(),
      ascending: true,
      nulls_first: true,
    },
    parallel_by: Extractor::prefix("_", false).unwrap(),
    skip_unknown_files: true,
    extra_configuration: serde_json::json!({ "inTree": true }),
  }
}

fn supplied_options() -> PackageOptions {
  PackageOptions {
    sort: SortOptions {
      by: Extractor::prefix("-", false).unwrap(),
      ascending: false,
      nulls_first: false,
    },
    parallel_by: Extractor::prefix("[0-9]+", true).unwrap(),
    skip_unknown_files: false,
    extra_configuration: serde_json::json!({ "supplied": { "value": 42 } }),
  }
}

/// Serializes tests that set the process-wide current directory and restores
/// the previous one on drop (also on panic).
static CWD_LOCK: Mutex<()> = Mutex::new(());
struct CwdGuard {
  _lock: MutexGuard<'static, ()>,
  original: PathBuf,
}
impl CwdGuard {
  fn enter(dir: &Path) -> Self {
    let lock = CWD_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let original = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir).unwrap();
    Self {
      _lock: lock,
      original,
    }
  }
}
impl Drop for CwdGuard {
  fn drop(&mut self) {
    std::env::set_current_dir(&self.original).unwrap();
  }
}

#[tokio::test]
async fn test_list_omits_config_file() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), "{}").unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();
  std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();

  let package = FSPackage::from_dir(dir.path());
  let mut files = package.list().await.unwrap();
  files.sort();

  assert_eq!(files, ["a.yaml", "notes.txt"]);
}

#[tokio::test]
async fn test_list_without_config_file_is_unaffected() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();
  std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();

  let package = FSPackage::from_dir(dir.path());
  let mut files = package.list().await.unwrap();
  files.sort();

  assert_eq!(files, ["a.yaml", "notes.txt"]);
}

#[tokio::test]
async fn test_from_config_file_uses_parent_dir_as_package_root() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), "{}").unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();
  std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();

  let package = FSPackage::from(dir.path().join(PACKAGE_CONFIG_FILE)).unwrap();
  let mut files = package.list().await.unwrap();
  files.sort();

  // The config file addresses its containing package: the siblings apply,
  // the config itself does not.
  assert_eq!(files, ["a.yaml", "notes.txt"]);
  let meta = package.package_meta().await;
  assert_eq!(
    meta.name,
    dir
      .path()
      .file_name()
      .unwrap()
      .to_str()
      .unwrap()
      .to_string()
  );
}

#[tokio::test]
async fn test_from_plain_file_is_single_file_package() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();
  std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();

  let package = FSPackage::from(dir.path().join("a.yaml")).unwrap();
  let files = package.list().await.unwrap();

  // A path to a non-config file stays a single-file package.
  assert_eq!(files, ["a.yaml"]);
  let meta = package.package_meta().await;
  assert_eq!(meta.name, "a.yaml");
}

#[tokio::test]
async fn test_from_relative_config_file_uses_containing_dir() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), "{}").unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  // `apply4k ./apply4k.conf`-style path: the dotted relative path resolves
  // to the containing package, with a real directory name.
  let package = {
    let _cwd = CwdGuard::enter(dir.path());
    FSPackage::from(PathBuf::from(".").join(PACKAGE_CONFIG_FILE)).unwrap()
  };

  let mut files = package.list().await.unwrap();
  files.sort();
  assert_eq!(files, ["a.yaml"]);
  let meta = package.package_meta().await;
  assert_eq!(
    meta.name,
    dir
      .path()
      .file_name()
      .unwrap()
      .to_str()
      .unwrap()
      .to_string()
  );
}

#[test]
fn test_from_missing_config_file_errors_instead_of_routing() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  // A relative `./apply4k.conf` that does not exist must error, not route
  // to the current directory.
  {
    let _cwd = CwdGuard::enter(dir.path());
    assert!(FSPackage::from(PathBuf::from(".").join(PACKAGE_CONFIG_FILE)).is_err());
  }

  // An absolute conf-named path that does not exist must error, not route
  // to its parent directory.
  assert!(FSPackage::from(dir.path().join(PACKAGE_CONFIG_FILE)).is_err());
}

#[tokio::test]
async fn test_from_bare_relative_file_resolves_parent_dir() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join("foo.yaml"), "kind: ConfigMap").unwrap();

  // `apply4k foo.yaml`-style path: the single-file package's parent resolves
  // to the real directory, not an empty path (the `read_dir("")` edge).
  let package = {
    let _cwd = CwdGuard::enter(dir.path());
    FSPackage::from(PathBuf::from("foo.yaml")).unwrap()
  };

  assert_eq!(package.list().await.unwrap(), ["foo.yaml"]);
  let meta = package.package_meta().await;
  assert_eq!(meta.name, "foo.yaml");
  let content = package.get_content("foo.yaml").await;
  assert_eq!(
    content.fs_path(),
    Some(dir.path().canonicalize().unwrap().join("foo.yaml"))
  );
}

#[tokio::test]
async fn test_from_with_options_directory_uses_supplied_options_verbatim() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), IN_TREE_CONF).unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  let supplied = supplied_options();
  let package =
    FSPackage::from_with_options(dir.path().to_path_buf(), Some(supplied.clone())).unwrap();

  let meta = package.package_meta().await;
  assert_eq!(meta.options, supplied);
  assert_eq!(meta.name, dir.path().file_name().unwrap().to_str().unwrap());

  // The config file configures the package, it is not an apply candidate.
  let mut files = package.list().await.unwrap();
  files.sort();
  assert_eq!(files, ["a.yaml"]);
}

#[tokio::test]
async fn test_from_with_options_directory_ignores_malformed_in_tree_config() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), "{ not json").unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  let supplied = supplied_options();
  let package =
    FSPackage::from_with_options(dir.path().to_path_buf(), Some(supplied.clone())).unwrap();

  // The in-tree config is never read, so its malformation cannot fail or
  // degrade the package: the supplied options win verbatim.
  let meta = package.package_meta().await;
  assert_eq!(meta.options, supplied);
}

#[tokio::test]
async fn test_from_with_options_config_file_path_routes_to_containing_dir() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), IN_TREE_CONF).unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  let supplied = supplied_options();
  let package =
    FSPackage::from_with_options(dir.path().join(PACKAGE_CONFIG_FILE), Some(supplied.clone()))
      .unwrap();

  // The config file path still addresses its containing directory, now with
  // the supplied options instead of the in-tree ones.
  let meta = package.package_meta().await;
  assert_eq!(meta.options, supplied);
  assert_eq!(meta.name, dir.path().file_name().unwrap().to_str().unwrap());
}

#[tokio::test]
async fn test_from_with_options_single_file_exposes_supplied_options() {
  let dir = tempdir().unwrap();
  // Sibling config is malformed: consulting it would fail the construction.
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), "{ not json").unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  let supplied = supplied_options();
  let package =
    FSPackage::from_with_options(dir.path().join("a.yaml"), Some(supplied.clone())).unwrap();

  let meta = package.package_meta().await;
  assert_eq!(meta.options, supplied);
  assert_eq!(
    meta.options.extra_configuration,
    serde_json::json!({ "supplied": { "value": 42 } })
  );
  assert_eq!(meta.name, "a.yaml");
  assert_eq!(package.list().await.unwrap(), ["a.yaml"]);
}

#[tokio::test]
async fn test_from_with_options_single_file_none_keeps_defaults() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), IN_TREE_CONF).unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  // Without an override the single-file package still exposes defaults even
  // though its sibling directory carries an in-tree config.
  let package = FSPackage::from_with_options(dir.path().join("a.yaml"), None).unwrap();

  let meta = package.package_meta().await;
  assert_eq!(meta.options, PackageOptions::default());
  assert_eq!(meta.name, "a.yaml");
  assert_eq!(package.list().await.unwrap(), ["a.yaml"]);
}

#[tokio::test]
async fn test_no_override_keeps_in_tree_config_options() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join(PACKAGE_CONFIG_FILE), IN_TREE_CONF).unwrap();
  std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();

  let from_default = FSPackage::from(dir.path().to_path_buf()).unwrap();
  assert_eq!(from_default.package_meta().await.options, in_tree_options());

  let from_none = FSPackage::from_with_options(dir.path().to_path_buf(), None).unwrap();
  assert_eq!(from_none.package_meta().await.options, in_tree_options());
}

#[tokio::test]
async fn test_from_with_options_nested_dir_inherits_override() {
  let dir = tempdir().unwrap();
  let nested = dir.path().join("nested");
  std::fs::create_dir(&nested).unwrap();
  std::fs::write(nested.join(PACKAGE_CONFIG_FILE), "{ not json").unwrap();

  let supplied = supplied_options();
  let package =
    FSPackage::from_with_options(dir.path().to_path_buf(), Some(supplied.clone())).unwrap();

  // A nested directory is handled before any registry content handling, so
  // the null handler is enough to reach it; it inherits the top-level
  // override instead of its own (malformed) in-tree config.
  let opened = package.open(&NullContentHandler, "nested").await;
  let nested_package = match opened {
    Either::Right(package) => package,
    Either::Left(_) => panic!("expected a nested directory package"),
  };
  assert_eq!(nested_package.package_meta().await.options, supplied);
}
