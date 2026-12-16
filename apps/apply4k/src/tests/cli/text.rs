//! Contract tests for the exported help, short usage, and version strings.

use crate::cli::{help_text, short_usage, version_text};

/// Every option form, in the order the help text must list them.
const OPTION_ORDER: [&str; 8] = [
  "-h, --help",
  "--version",
  "--parallelism <N>",
  "--config <PATH>",
  "--kubeconfig <PATH>",
  "--kubecontext <NAME>",
  "--list-crds",
  "--print-crd <NAME>",
];

#[test]
fn help_text_covers_the_documented_surface_in_order() {
  let help = help_text();
  assert!(help.contains("kubectl apply -f"));
  assert!(help.contains("explicitly by file name"));
  assert!(help.contains("share a parallel prefix"));
  assert!(help.contains("client-side waits and packages"));
  assert!(help.contains("package/config"));
  assert!(help.contains("Usage: apply4k [OPTIONS] <PACKAGE>..."));

  let mut cursor = 0;
  for option in OPTION_ORDER {
    let found = help[cursor..]
      .find(option)
      .unwrap_or_else(|| panic!("missing option {option}"));
    cursor += found + option.len();
  }
}

#[test]
fn help_text_explains_kubeconfig_and_parallelization_rules() {
  let help = help_text();
  assert!(help.contains("KUBECONFIG"));
  assert!(help.contains("--kubeconfig overrides both"));
  assert!(help.contains("--kubecontext overrides the current context"));
  assert!(help.contains("file name order"));
  assert!(help.contains("top to bottom"));
  assert!(help.contains("groups run in order"));
  assert!(help.contains("CLI order"));
  assert!(help.contains("Parallelism comes from --parallelism, then the PARALLELISM"));
  assert!(help.contains("the default of 4"));
}

#[test]
fn help_text_ends_with_exactly_one_newline() {
  let help = help_text();
  assert!(help.ends_with('\n'), "help must end with a newline");
  assert!(
    !help.ends_with("\n\n"),
    "help must end with exactly one newline"
  );
}

#[test]
fn short_usage_is_a_compact_distinct_usage_hint() {
  let short = short_usage();
  assert!(short.ends_with('\n'));
  assert!(!short.ends_with("\n\n"));
  assert!(short.contains("Usage: apply4k [OPTIONS] <PACKAGE>..."));
  for option in OPTION_ORDER {
    assert!(short.contains(option), "short usage missing {option}");
  }
  assert!(short.contains("apply4k --help"));
  assert_ne!(short, help_text());
  assert!(
    !short.contains("file name order"),
    "short usage must not carry the positioning prose"
  );
}

#[test]
fn version_text_is_name_space_version_without_a_newline() {
  assert_eq!(
    version_text(),
    concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"))
  );
  assert!(!version_text().contains('\n'));
}
