//! Unit tests for the CLI parser grammar, precedence, validation order, error
//! content, and the single-path compatibility bridge.

mod text;

use crate::cli::{
  ApplyArgs, CliCommand, CliError, DEFAULT_PARALLELISM, parse_cli, parse_parallelism,
  resolve_apply_path, resolve_parallelism,
};
use std::fs;
use std::path::PathBuf;
use tempfile::{TempDir, tempdir};

/// Builds a full argument vector with the program name in `argv[0]`.
fn argv(rest: &[&str]) -> Vec<String> {
  std::iter::once("apply4k".to_string())
    .chain(rest.iter().map(|token| (*token).to_string()))
    .collect()
}

/// Parses a command line given without the program name.
fn parse(rest: &[&str]) -> Result<CliCommand, CliError> {
  parse_cli(&argv(rest))
}

/// Creates a manifest file inside `dir` and returns its path.
fn manifest(dir: &TempDir, name: &str) -> PathBuf {
  let path = dir.path().join(name);
  fs::write(&path, "kind: Pod").unwrap();
  path
}

/// An `Apply` command with every option left unset.
fn apply_args(paths: Vec<PathBuf>, parallelism: Option<usize>) -> ApplyArgs {
  ApplyArgs {
    paths,
    parallelism,
    config: None,
    kubeconfig: None,
    kubecontext: None,
  }
}

#[test]
fn parser_positional_invariants_hold() {
  crate::cli::parse::raw_args().check_invariants(false);
}

#[test]
fn single_existing_path_maps_to_apply() {
  let dir = tempdir().unwrap();
  let file = manifest(&dir, "one.yaml");
  let file_arg = file.display().to_string();
  let dir_arg = dir.path().display().to_string();
  assert_eq!(
    parse(&[file_arg.as_str()]).unwrap(),
    CliCommand::Apply(apply_args(vec![file], None))
  );
  assert_eq!(
    parse(&[dir_arg.as_str()]).unwrap(),
    CliCommand::Apply(apply_args(vec![PathBuf::from(dir.path())], None))
  );
}

#[test]
fn multiple_paths_keep_command_line_order() {
  let dir = tempdir().unwrap();
  let b_file = manifest(&dir, "b.yaml");
  let a_file = manifest(&dir, "a.yaml");
  let b_arg = b_file.display().to_string();
  let a_arg = a_file.display().to_string();
  assert_eq!(
    parse(&[b_arg.as_str(), a_arg.as_str()]).unwrap(),
    CliCommand::Apply(apply_args(vec![b_file, a_file], None))
  );
}

#[test]
fn every_value_option_accepts_both_forms() {
  let dir = tempdir().unwrap();
  let path = manifest(&dir, "pkg.yaml");
  let path_arg = path.display().to_string();

  let spaced = parse(&[
    path_arg.as_str(),
    "--parallelism",
    "3",
    "--config",
    "/tmp/apply4k.conf",
    "--kubeconfig",
    "/tmp/kubeconfig",
    "--kubecontext",
    "staging",
  ])
  .unwrap();
  let attached = parse(&[
    path_arg.as_str(),
    "--parallelism=3",
    "--config=/tmp/apply4k.conf",
    "--kubeconfig=/tmp/kubeconfig",
    "--kubecontext=staging",
  ])
  .unwrap();
  assert_eq!(spaced, attached);
  assert_eq!(
    spaced,
    CliCommand::Apply(ApplyArgs {
      parallelism: Some(3),
      config: Some(PathBuf::from("/tmp/apply4k.conf")),
      kubeconfig: Some(PathBuf::from("/tmp/kubeconfig")),
      kubecontext: Some("staging".to_string()),
      ..apply_args(vec![path], None)
    })
  );

  assert_eq!(
    parse(&["--print-crd", "wait"]).unwrap(),
    CliCommand::PrintCrd("wait".to_string())
  );
  assert_eq!(
    parse(&["--print-crd=wait"]).unwrap(),
    CliCommand::PrintCrd("wait".to_string())
  );
  assert_eq!(parse(&["--list-crds"]).unwrap(), CliCommand::ListCrds);
}

#[test]
fn options_may_appear_between_or_after_paths() {
  let dir = tempdir().unwrap();
  let one = manifest(&dir, "one.yaml");
  let two = manifest(&dir, "two.yaml");
  let one_arg = one.display().to_string();
  let two_arg = two.display().to_string();

  let between = parse(&[one_arg.as_str(), "--parallelism", "2", two_arg.as_str()]).unwrap();
  assert_eq!(
    between,
    CliCommand::Apply(apply_args(vec![one.clone(), two.clone()], Some(2)))
  );

  let after = parse(&[one_arg.as_str(), two_arg.as_str(), "--kubecontext", "ctx"]).unwrap();
  assert_eq!(
    after,
    CliCommand::Apply(ApplyArgs {
      kubecontext: Some("ctx".to_string()),
      ..apply_args(vec![one, two], None)
    })
  );
}

#[test]
fn double_dash_protects_dash_prefixed_paths() {
  let dir = tempdir().unwrap();
  let dash = manifest(&dir, "-dash.yaml");
  let dash_arg = dash.display().to_string();
  assert_eq!(
    parse(&["--", dash_arg.as_str()]).unwrap(),
    CliCommand::Apply(apply_args(vec![dash], None))
  );
}

#[test]
fn option_values_may_contain_equals_signs() {
  let dir = tempdir().unwrap();
  let path = manifest(&dir, "pkg.yaml");
  let path_arg = path.display().to_string();

  let spaced = parse(&[path_arg.as_str(), "--kubecontext", "front=back"]).unwrap();
  assert_eq!(
    spaced,
    CliCommand::Apply(ApplyArgs {
      kubecontext: Some("front=back".to_string()),
      ..apply_args(vec![path.clone()], None)
    })
  );

  let attached = parse(&[
    path_arg.as_str(),
    "--kubecontext=front=back",
    "--config=/tmp/a=b.conf",
  ])
  .unwrap();
  assert_eq!(
    attached,
    CliCommand::Apply(ApplyArgs {
      kubecontext: Some("front=back".to_string()),
      config: Some(PathBuf::from("/tmp/a=b.conf")),
      ..apply_args(vec![path], None)
    })
  );
}

#[test]
fn bare_help_overrides_every_other_token() {
  for rest in [
    &["--help"][..],
    &["-h"][..],
    &["--unknown-option", "--help"][..],
    &["--help", "--unknown-option"][..],
    &["--parallelism", "--help"][..],
    &["--config", "--help"][..],
    &["--list-crds", "--print-crd", "wait", "--help"][..],
    &["--help", "missing.yaml"][..],
    &["--version", "--help"][..],
    &["--help", "--version"][..],
  ] {
    assert_eq!(parse(rest).unwrap(), CliCommand::Help, "{rest:?}");
  }
}

#[test]
fn bare_version_overrides_every_other_token() {
  for rest in [
    &["--version"][..],
    &["--unknown-option", "--version"][..],
    &["--version", "--unknown-option"][..],
    &["--parallelism", "--version"][..],
    &["--version", "missing.yaml"][..],
    &["--list-crds", "--version"][..],
  ] {
    assert_eq!(parse(rest).unwrap(), CliCommand::Version, "{rest:?}");
  }
}

#[test]
fn help_after_double_dash_is_treated_as_a_path() {
  assert!(matches!(
    parse(&["--", "--help"]),
    Err(CliError::InvalidPath { .. })
  ));
  assert!(matches!(
    parse(&["--", "--version"]),
    Err(CliError::InvalidPath { .. })
  ));
  assert!(matches!(
    parse(&["--", "-h"]),
    Err(CliError::InvalidPath { .. })
  ));
}

#[test]
fn attached_help_forms_return_help_or_a_usage_error_without_bpaf_prose() {
  for rest in [&["-hV"][..], &["-Vh"][..], &["--help=1"][..]] {
    match parse(rest) {
      Ok(CliCommand::Help) => {}
      Err(CliError::Arguments(message)) => {
        assert!(
          !message.contains("Available options"),
          "{rest:?}: {message}"
        );
        assert!(
          !message.contains("Prints help information"),
          "{rest:?}: {message}"
        );
      }
      other => panic!("{rest:?}: unexpected result {other:?}"),
    }
  }
}

#[test]
fn repeated_single_valued_options_are_rejected() {
  for rest in [
    &["--config", "a", "--config", "b"][..],
    &["--kubeconfig=a", "--kubeconfig=b"][..],
    &["--parallelism=1", "--parallelism=2"][..],
    &["--kubecontext=a", "--kubecontext=b"][..],
    &["--print-crd=wait", "--print-crd=nope"][..],
    &["--list-crds", "--list-crds"][..],
  ] {
    assert!(
      matches!(parse(rest), Err(CliError::Arguments(_))),
      "{rest:?}"
    );
  }
}

#[test]
fn crd_modes_reject_conflicts_paths_and_apply_options() {
  assert!(matches!(
    parse(&["--list-crds", "--print-crd", "wait"]),
    Err(CliError::ConflictingCrdModes)
  ));
  assert!(matches!(
    parse(&["--list-crds", "pkg.yaml"]),
    Err(CliError::CrdModeWithPath)
  ));
  assert!(matches!(
    parse(&["--print-crd", "wait", "pkg.yaml"]),
    Err(CliError::CrdModeWithPath)
  ));
  for (option, value) in [
    ("--parallelism", "2"),
    ("--config", "/tmp/c"),
    ("--kubeconfig", "/tmp/k"),
    ("--kubecontext", "ctx"),
  ] {
    assert!(
      matches!(
        parse(&["--list-crds", option, value]),
        Err(CliError::CrdModeWithApplyOption { option: actual }) if actual == option
      ),
      "--list-crds {option}"
    );
    assert!(
      matches!(
        parse(&["--print-crd=wait", option, value]),
        Err(CliError::CrdModeWithApplyOption { option: actual }) if actual == option
      ),
      "--print-crd {option}"
    );
  }
}

#[test]
fn unknown_crd_error_lists_the_known_names() {
  assert!(matches!(
    parse(&["--print-crd", "nope"]),
    Err(CliError::UnknownCrd { name, known }) if name == "nope" && known == ["wait"]
  ));
}

#[test]
fn missing_paths_are_rejected() {
  assert!(matches!(parse_cli(&[]), Err(CliError::MissingPath)));
  assert!(matches!(
    parse_cli(&["apply4k".to_string()]),
    Err(CliError::MissingPath)
  ));
  assert!(matches!(
    parse(&["--parallelism", "2"]),
    Err(CliError::MissingPath)
  ));
  assert!(matches!(
    parse(&["--kubeconfig", "/tmp/k"]),
    Err(CliError::MissingPath)
  ));
}

#[test]
fn the_first_invalid_path_is_reported() {
  let dir = tempdir().unwrap();
  let good = manifest(&dir, "good.yaml");
  let missing_one = dir.path().join("missing-one.yaml");
  let missing_two = dir.path().join("missing-two.yaml");
  let good_arg = good.display().to_string();
  let one_arg = missing_one.display().to_string();
  let two_arg = missing_two.display().to_string();
  assert!(matches!(
    parse(&[one_arg.as_str(), good_arg.as_str()]),
    Err(CliError::InvalidPath { path }) if path == missing_one
  ));
  assert!(matches!(
    parse(&[good_arg.as_str(), two_arg.as_str()]),
    Err(CliError::InvalidPath { path }) if path == missing_two
  ));
}

#[test]
fn empty_option_values_are_rejected_by_bpaf() {
  for (form, option) in [
    ("--config=", "--config"),
    ("--kubeconfig=", "--kubeconfig"),
    ("--kubecontext=", "--kubecontext"),
    ("--print-crd=", "--print-crd"),
  ] {
    assert!(
      matches!(
        parse(&[form]),
        Err(CliError::Arguments(message))
          if message.contains("expected a non-empty value") && message.contains(option)
      ),
      "{form}"
    );
  }
  for option in ["--config", "--kubeconfig", "--kubecontext", "--print-crd"] {
    assert!(
      matches!(
        parse(&[option, ""]),
        Err(CliError::Arguments(message))
          if message.contains("expected a non-empty value") && message.contains(option)
      ),
      "{option} with an empty separate value"
    );
  }
  // An empty --parallelism never reaches a value check: FromStr rejects it.
  assert!(matches!(
    parse(&["--parallelism="]),
    Err(CliError::Arguments(message)) if message.contains("--parallelism")
  ));
}

#[test]
fn value_options_reject_a_missing_value() {
  for option in [
    "--config",
    "--kubeconfig",
    "--kubecontext",
    "--parallelism",
    "--print-crd",
  ] {
    assert!(
      matches!(
        parse(&[option]),
        Err(CliError::Arguments(message)) if message.contains("requires an argument")
      ),
      "{option} without a value"
    );
  }
}

#[test]
fn parallelism_is_validated_by_bpaf() {
  let dir = tempdir().unwrap();
  let path = manifest(&dir, "pkg.yaml");
  let path_arg = path.display().to_string();

  for (form, expected) in [
    ("--parallelism=0", "positive integer"),
    ("--parallelism=-1", "invalid digit"),
    ("--parallelism=abc", "abc"),
    ("--parallelism=1.5", "1.5"),
    (
      "--parallelism=99999999999999999999999999999999",
      "99999999999999999999999999999999",
    ),
  ] {
    assert!(
      matches!(
        parse(&[path_arg.as_str(), form]),
        Err(CliError::Arguments(message)) if message.contains(expected)
      ),
      "{form}"
    );
  }
  // A space-separated negative never reaches the value parser.
  assert!(matches!(
    parse(&[path_arg.as_str(), "--parallelism", "-1"]),
    Err(CliError::Arguments(_))
  ));
  assert_eq!(
    parse(&[path_arg.as_str(), "--parallelism", "8"]).unwrap(),
    CliCommand::Apply(apply_args(vec![path.clone()], Some(8)))
  );
  assert_eq!(
    parse(&[path_arg.as_str(), "--parallelism=1"]).unwrap(),
    CliCommand::Apply(apply_args(vec![path], Some(1)))
  );
}

#[test]
fn resolve_parallelism_prefers_the_cli_value() {
  assert_eq!(resolve_parallelism(Some(9), Some("bogus")), 9);
  assert_eq!(resolve_parallelism(Some(4), None), 4);
  assert_eq!(resolve_parallelism(None, Some("5")), 5);
  assert_eq!(
    resolve_parallelism(None, Some("bogus")),
    DEFAULT_PARALLELISM
  );
  assert_eq!(resolve_parallelism(None, None), DEFAULT_PARALLELISM);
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

#[test]
fn error_display_shows_the_offending_value() {
  let dir = tempdir().unwrap();
  let missing = dir.path().join("gone.yaml");
  assert!(
    CliError::InvalidPath {
      path: missing.clone()
    }
    .to_string()
    .contains(&missing.display().to_string())
  );
  assert!(CliError::MissingPath.to_string().contains("path"));
  assert!(
    CliError::CrdModeWithApplyOption {
      option: "--kubeconfig"
    }
    .to_string()
    .contains("--kubeconfig")
  );
  let unknown = CliError::UnknownCrd {
    name: "nope".to_string(),
    known: vec!["wait".to_string()],
  }
  .to_string();
  assert!(unknown.contains("nope"));
  assert!(unknown.contains("wait"));
  assert!(
    CliError::ConflictingCrdModes
      .to_string()
      .contains("--print-crd")
  );
}

#[test]
fn bridge_accepts_the_legacy_single_path_invocation() {
  let dir = tempdir().unwrap();
  let file = manifest(&dir, "one.yaml");
  let file_arg = file.display().to_string();
  let dir_arg = dir.path().display().to_string();
  assert_eq!(
    resolve_apply_path(&argv(&[file_arg.as_str()])).unwrap(),
    file
  );
  assert_eq!(
    resolve_apply_path(&argv(&[dir_arg.as_str()])).unwrap(),
    PathBuf::from(dir.path())
  );
}

#[test]
fn bridge_requires_exactly_one_path() {
  assert!(matches!(
    resolve_apply_path(&[]),
    Err(CliError::MissingPath)
  ));
  assert!(matches!(
    resolve_apply_path(&["apply4k".to_string()]),
    Err(CliError::MissingPath)
  ));
  let dir = tempdir().unwrap();
  let one = manifest(&dir, "one.yaml");
  let two = manifest(&dir, "two.yaml");
  let one_arg = one.display().to_string();
  let two_arg = two.display().to_string();
  let error = resolve_apply_path(&argv(&[one_arg.as_str(), two_arg.as_str()])).unwrap_err();
  match error {
    CliError::Arguments(message) => {
      assert!(message.contains("single"), "{message}");
      assert!(message.contains("path"), "{message}");
    }
    other => panic!("unexpected {other:?}"),
  }
}

#[test]
fn bridge_rejects_new_options_and_offline_modes() {
  let dir = tempdir().unwrap();
  let file = manifest(&dir, "one.yaml");
  let file_arg = file.display().to_string();
  for rest in [
    &[file_arg.as_str(), "--parallelism", "2"][..],
    &[file_arg.as_str(), "--config", "/tmp/c"][..],
    &[file_arg.as_str(), "--kubeconfig", "/tmp/k"][..],
    &[file_arg.as_str(), "--kubecontext", "ctx"][..],
    &["--list-crds"][..],
    &["--print-crd", "wait"][..],
    &["--help"][..],
    &["--version"][..],
  ] {
    let error = resolve_apply_path(&argv(rest)).unwrap_err();
    match error {
      CliError::Arguments(message) => assert!(!message.is_empty(), "{rest:?}"),
      other => panic!("{rest:?}: unexpected {other:?}"),
    }
  }
}
