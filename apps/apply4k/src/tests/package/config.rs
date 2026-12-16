use crate::package::config::{self, Error};
use crate::package::meta::{Extractor, PackageOptions, SortOptions};
use std::error::Error as StdError;
use tempfile::tempdir;

#[test]
fn test_load_valid_config_maps_to_options() {
  let dir = tempdir().unwrap();
  std::fs::write(
    dir.path().join("apply4k.conf"),
    r#"{
            "parallelBy": { "separator": "-", "numeric": false },
            "sort": {
                "by": { "separator": "[0-9]+", "numeric": true },
                "ascending": false,
                "nullsFirst": false
            },
            "skipUnknownFiles": false,
            "pluginConfig": { "hashing": { "algo": "xxh3" } }
        }"#,
  )
  .unwrap();

  let options = config::load(dir.path()).unwrap();

  assert_eq!(
    options,
    PackageOptions {
      sort: SortOptions {
        by: Extractor::prefix("[0-9]+", true).unwrap(),
        ascending: false,
        nulls_first: false,
      },
      parallel_by: Extractor::prefix("-", false).unwrap(),
      skip_unknown_files: false,
      extra_configuration: serde_json::json!({ "hashing": { "algo": "xxh3" } }),
    }
  );
  assert!(matches!(options.parallel_by, Extractor::Alphabetical(_)));
  assert!(matches!(options.sort.by, Extractor::Numeric(_)));
}

#[test]
fn test_load_empty_conf_reproduces_default_option_values() {
  let dir = tempdir().unwrap();
  std::fs::write(dir.path().join("apply4k.conf"), "{}").unwrap();

  let options = config::load(dir.path()).unwrap();
  let defaults = PackageOptions::default();

  assert!(options.sort.ascending);
  assert!(options.sort.nulls_first);
  assert!(options.skip_unknown_files);
  assert_eq!(options.extra_configuration, serde_json::json!({}));
  assert!(matches!(options.parallel_by, Extractor::Alphabetical(_)));
  assert!(matches!(options.sort.by, Extractor::Alphabetical(_)));
  // The configured default extractors differ from `PackageOptions::default()`
  // in regex spelling (`^(.*)` vs `(.*)`) but capture identically.
  assert_eq!(
    options.parallel_by.extract("a/b.yaml"),
    defaults.parallel_by.extract("a/b.yaml")
  );
  assert_eq!(
    options.sort.by.extract("a/b.yaml"),
    defaults.sort.by.extract("a/b.yaml")
  );
}

#[test]
fn test_load_missing_conf_yields_default_options() {
  let dir = tempdir().unwrap();
  assert_eq!(config::load(dir.path()).unwrap(), PackageOptions::default());
}

#[test]
fn test_load_malformed_json_reports_file_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("apply4k.conf");
  std::fs::write(&path, "{ not json").unwrap();

  let error = config::load(dir.path()).unwrap_err();
  assert!(matches!(error, Error::Parse { .. }));

  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));
}

#[test]
fn test_load_invalid_separator_regex_reports_field_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("apply4k.conf");

  std::fs::write(&path, r#"{ "parallelBy": { "separator": "(" } }"#).unwrap();
  let error = config::load(dir.path()).unwrap_err();
  match &error {
    Error::InvalidRegex { field, .. } => assert_eq!(*field, "parallelBy.separator"),
    other => panic!("expected InvalidRegex, got {other:?}"),
  }
  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  assert!(message.contains("parallelBy.separator"));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));

  std::fs::write(&path, r#"{ "sort": { "by": { "separator": "(" } } }"#).unwrap();
  let error = config::load(dir.path()).unwrap_err();
  match &error {
    Error::InvalidRegex { field, .. } => assert_eq!(*field, "sort.by.separator"),
    other => panic!("expected InvalidRegex, got {other:?}"),
  }
}

#[test]
fn test_load_read_failure_reports_file_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("apply4k.conf");
  // A directory in place of the config file makes the read fail.
  std::fs::create_dir(&path).unwrap();

  let error = config::load(dir.path()).unwrap_err();
  assert!(matches!(error, Error::Read { .. }));

  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));
}

const VALID_CONF: &str = r#"{
        "parallelBy": { "separator": "-", "numeric": false },
        "sort": {
            "by": { "separator": "[0-9]+", "numeric": true },
            "ascending": false,
            "nullsFirst": false
        },
        "skipUnknownFiles": false,
        "pluginConfig": { "hashing": { "algo": "xxh3" } }
    }"#;

#[test]
fn test_load_file_valid_config_matches_load() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("apply4k.conf");
  std::fs::write(&path, VALID_CONF).unwrap();

  // The explicit loader reads exactly the given path and yields the same
  // options as the in-tree loader for the same content.
  assert_eq!(
    config::load_file(&path).unwrap(),
    config::load(dir.path()).unwrap()
  );
}

#[test]
fn test_load_file_missing_path_reports_file_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("no-such-config.json");

  let error = config::load_file(&path).unwrap_err();
  assert!(matches!(error, Error::Read { .. }));

  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));
}

#[test]
fn test_load_file_directory_path_reports_file_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("some-dir");
  std::fs::create_dir(&path).unwrap();

  // A directory cannot be read as a config file.
  let error = config::load_file(&path).unwrap_err();
  assert!(matches!(error, Error::Read { .. }));

  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));
}

#[test]
fn test_load_file_malformed_json_reports_file_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("explicit-config.json");
  std::fs::write(&path, "{ not json").unwrap();

  let error = config::load_file(&path).unwrap_err();
  assert!(matches!(error, Error::Parse { .. }));

  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));
}

#[test]
fn test_load_file_invalid_separator_regex_reports_field_and_cause() {
  let dir = tempdir().unwrap();
  let path = dir.path().join("explicit-config.json");

  std::fs::write(&path, r#"{ "parallelBy": { "separator": "(" } }"#).unwrap();
  let error = config::load_file(&path).unwrap_err();
  match &error {
    Error::InvalidRegex { field, .. } => assert_eq!(*field, "parallelBy.separator"),
    other => panic!("expected InvalidRegex, got {other:?}"),
  }
  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  assert!(message.contains("parallelBy.separator"));
  let cause = error.source().unwrap().to_string();
  assert_ne!(cause, "");
  assert!(message.contains(&cause));

  std::fs::write(&path, r#"{ "sort": { "by": { "separator": "(" } } }"#).unwrap();
  let error = config::load_file(&path).unwrap_err();
  match &error {
    Error::InvalidRegex { field, .. } => assert_eq!(*field, "sort.by.separator"),
    other => panic!("expected InvalidRegex, got {other:?}"),
  }
  let message = error.to_string();
  assert!(message.contains(path.to_str().unwrap()));
  assert!(message.contains("sort.by.separator"));
}
