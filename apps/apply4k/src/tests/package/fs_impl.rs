use crate::package::config::PACKAGE_CONFIG_FILE;
use crate::package::{FSPackage, Package};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use tempfile::tempdir;

/// Serializes tests that set the process-wide current directory and restores
/// the previous one on drop (also on panic).
static CWD_LOCK: Mutex<()> = Mutex::new(());
struct CwdGuard {
    _lock: MutexGuard<'static, ()>,
    original: PathBuf,
}
impl CwdGuard {
    fn enter(dir: &Path) -> Self {
        let lock = CWD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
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

    let package = FSPackage::from_dir(dir.path().to_path_buf());
    let mut files = package.list().await.unwrap();
    files.sort();

    assert_eq!(files, ["a.yaml", "notes.txt"]);
}

#[tokio::test]
async fn test_list_without_config_file_is_unaffected() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.yaml"), "kind: ConfigMap").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();

    let package = FSPackage::from_dir(dir.path().to_path_buf());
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
        dir.path()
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
        dir.path()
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
