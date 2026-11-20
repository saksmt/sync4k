use crate::cli::{CliError, DEFAULT_PARALLELISM, parse_parallelism, resolve_apply_path};
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn resolve_apply_path_no_path_errors() {
    assert!(matches!(
        resolve_apply_path(&[]),
        Err(CliError::MissingPath)
    ));
    assert!(matches!(
        resolve_apply_path(&["apply4k".to_string()]),
        Err(CliError::MissingPath)
    ));
}

#[test]
fn resolve_apply_path_too_many_paths_errors() {
    let result = resolve_apply_path(&[
        "apply4k".to_string(),
        "a.yaml".to_string(),
        "b.yaml".to_string(),
    ]);
    assert!(matches!(result, Err(CliError::TooManyArgs { count: 2 })));
}

#[test]
fn resolve_apply_path_nonexistent_errors() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("does-not-exist.yaml");
    let result = resolve_apply_path(&["apply4k".to_string(), missing.display().to_string()]);
    assert!(matches!(result, Err(CliError::InvalidPath { .. })));
}

#[test]
fn resolve_apply_path_valid_file_ok() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("manifest.yaml");
    std::fs::write(&file, "kind: Pod").unwrap();
    let result = resolve_apply_path(&["apply4k".to_string(), file.display().to_string()]);
    assert_eq!(result.unwrap(), file);
}

#[test]
fn resolve_apply_path_valid_directory_ok() {
    let dir = tempdir().unwrap();
    let result = resolve_apply_path(&["apply4k".to_string(), dir.path().display().to_string()]);
    assert_eq!(result.unwrap(), PathBuf::from(dir.path()));
}

#[test]
fn parse_parallelism_unset_defaults() {
    assert_eq!(parse_parallelism(None), DEFAULT_PARALLELISM);
}

#[test]
fn parse_parallelism_valid_values() {
    assert_eq!(parse_parallelism(Some("8")), 8);
    assert_eq!(parse_parallelism(Some(" 12 ")), 12);
}

#[test]
fn parse_parallelism_invalid_falls_back_to_default() {
    assert_eq!(parse_parallelism(Some("0")), DEFAULT_PARALLELISM);
    assert_eq!(parse_parallelism(Some("-1")), DEFAULT_PARALLELISM);
    assert_eq!(parse_parallelism(Some("abc")), DEFAULT_PARALLELISM);
}
