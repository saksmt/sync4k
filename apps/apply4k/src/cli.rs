//! Command-line parsing for apply4k: the [`CliCommand`] ADT and domain
//! validation.

mod text;

pub(crate) mod parse;

use std::path::PathBuf;

use thiserror::Error;

pub use text::{help_text, short_usage, version_text};

/// Parallelism used when neither `--parallelism` nor `PARALLELISM` is set.
pub const DEFAULT_PARALLELISM: usize = 4;

/// The validated command line the rest of the crate acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
  /// Print [`help_text`] and exit.
  Help,
  /// Print [`version_text`] and exit.
  Version,
  /// Print the known client-side CRD names and exit.
  ListCrds,
  /// Print the YAML for one client-side CRD and exit.
  PrintCrd(String),
  /// Apply the listed packages with the given options.
  Apply(ApplyArgs),
}

/// Package paths and options for [`CliCommand::Apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyArgs {
  /// Top-level package paths, preserved in command-line order.
  pub paths: Vec<PathBuf>,
  /// Strictly validated `--parallelism` value when given.
  pub parallelism: Option<usize>,
  /// `--config` value: an explicit package config for every top-level package.
  pub config: Option<PathBuf>,
  /// `--kubeconfig` value: a file overriding `KUBECONFIG` and the default.
  pub kubeconfig: Option<PathBuf>,
  /// `--kubecontext` value: a context overriding the current one.
  pub kubecontext: Option<String>,
}

/// A readable command-line failure.
#[derive(Debug, Error)]
pub enum CliError {
  /// A parser complaint carrying bpaf's monochrome message.
  #[error("{0}")]
  Arguments(String),
  /// No package path was given.
  #[error("missing package path; pass at least one PACKAGE path or run `apply4k --help`")]
  MissingPath,
  /// A package path does not exist.
  #[error("invalid path: {}", path.display())]
  InvalidPath { path: PathBuf },
  /// `--list-crds` and `--print-crd` were combined.
  #[error("--list-crds and --print-crd cannot be used together")]
  ConflictingCrdModes,
  /// Package paths were combined with a CRD mode.
  #[error("package paths cannot be combined with --list-crds or --print-crd")]
  CrdModeWithPath,
  /// An apply-only option was combined with a CRD mode.
  #[error("{option} cannot be combined with --list-crds or --print-crd")]
  CrdModeWithApplyOption { option: &'static str },
  /// `--print-crd` was given an unknown CRD name.
  #[error("unknown CRD {name}; known CRDs: {}", known.join(", "))]
  UnknownCrd { name: String, known: Vec<String> },
}

/// Parses the full command line (including `argv[0]`) into a [`CliCommand`].
///
/// A bare `-h`/`--help` wins over everything else before a `--` separator; a
/// bare `--version` has the next highest precedence. Everything else runs
/// through the bpaf grammar — which validates option values such as
/// `--parallelism` and rejects empty values — and then the domain validation
/// order: CRD mode conflicts, and finally apply-mode path checks.
///
/// # Errors
///
/// Returns a [`CliError`] naming the offending option, path, CRD, or token.
pub fn parse_cli(args: &[String]) -> Result<CliCommand, CliError> {
  let tokens = args.get(1..).unwrap_or_default();
  if let Some(command) = prescan(tokens) {
    return Ok(command);
  }
  if tokens.is_empty() {
    return Err(CliError::MissingPath);
  }
  match parse::parse_tokens(tokens)? {
    parse::Parsed::Help => Ok(CliCommand::Help),
    parse::Parsed::Args(raw) => convert(raw),
  }
}

/// Finds a bare help or version token before the first `--` separator.
fn prescan(tokens: &[String]) -> Option<CliCommand> {
  let mut version = false;
  for token in tokens {
    match token.as_str() {
      "--" => break,
      "-h" | "--help" => return Some(CliCommand::Help),
      "--version" => version = true,
      _ => {}
    }
  }
  version.then_some(CliCommand::Version)
}

/// Runs the domain validation order on a parsed token set; option values are
/// already validated by bpaf itself.
fn convert(raw: parse::RawArgs) -> Result<CliCommand, CliError> {
  if raw.list_crds || raw.print_crd.is_some() {
    return crd_mode(raw);
  }
  apply_mode(raw)
}

/// Validates standalone CRD modes: no conflicts, no paths, no apply options.
fn crd_mode(raw: parse::RawArgs) -> Result<CliCommand, CliError> {
  if raw.list_crds && raw.print_crd.is_some() {
    return Err(CliError::ConflictingCrdModes);
  }
  if !raw.paths.is_empty() {
    return Err(CliError::CrdModeWithPath);
  }
  let apply_options = [
    ("--parallelism", raw.parallelism.is_some()),
    ("--config", raw.config.is_some()),
    ("--kubeconfig", raw.kubeconfig.is_some()),
    ("--kubecontext", raw.kubecontext.is_some()),
  ];
  for (option, present) in apply_options {
    if present {
      return Err(CliError::CrdModeWithApplyOption { option });
    }
  }
  match raw.print_crd {
    Some(name) => {
      if crate::crds::find(&name).is_none() {
        return Err(CliError::UnknownCrd {
          known: crate::crds::known_names(),
          name,
        });
      }
      Ok(CliCommand::PrintCrd(name))
    }
    None => Ok(CliCommand::ListCrds),
  }
}

/// Validates apply mode: at least one path and every path on disk, then
/// assembles [`ApplyArgs`] in path order. `--parallelism` is already a
/// validated positive integer at this point.
fn apply_mode(raw: parse::RawArgs) -> Result<CliCommand, CliError> {
  if raw.paths.is_empty() {
    return Err(CliError::MissingPath);
  }
  for path in &raw.paths {
    if !path.is_file() && !path.is_dir() {
      return Err(CliError::InvalidPath { path: path.clone() });
    }
  }
  Ok(CliCommand::Apply(ApplyArgs {
    paths: raw.paths,
    parallelism: raw.parallelism,
    config: raw.config,
    kubeconfig: raw.kubeconfig,
    kubecontext: raw.kubecontext,
  }))
}

/// Parse the `PARALLELISM` input: an optional raw string value.
///
/// Unparseable, zero, or negative values fall back to [`DEFAULT_PARALLELISM`] with a
/// warning; an unset value silently uses the default.
pub fn parse_parallelism(value: Option<&str>) -> usize {
  value
    .map(str::trim)
    .and_then(|s| s.parse::<usize>().ok())
    .filter(|&n| n > 0)
    .unwrap_or_else(|| {
      if value.is_some() {
        tracing::warn!("invalid PARALLELISM {value:?}; using {DEFAULT_PARALLELISM}");
      }
      DEFAULT_PARALLELISM
    })
}

/// Resolve the parallelism for this run: a CLI value wins over the
/// environment and short-circuits its parsing and warning.
#[must_use]
pub fn resolve_parallelism(cli: Option<usize>, env: Option<&str>) -> usize {
  cli.unwrap_or_else(|| parse_parallelism(env))
}
