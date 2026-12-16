//! bpaf-backed token parser: turns the tokens after `argv[0]` into [`RawArgs`]
//! before any domain validation happens in the parent module.

use std::path::PathBuf;

use bpaf::{Bpaf, ParseFailure};

use super::CliError;

/// Outcome of running the bpaf grammar over the command line.
#[derive(Debug)]
pub enum Parsed {
  /// bpaf produced its own help output on stdout; the caller must print
  /// [`super::help_text`] instead of the generated prose.
  Help,
  /// Every token parsed into a raw, not-yet-validated option set.
  Args(RawArgs),
}

/// The full CLI grammar straight from bpaf, with no domain validation applied.
///
/// Named options are declared before the trailing positional so bpaf's
/// positional invariants hold. Every value-taking option rejects an empty
/// value and `--parallelism` must be a positive integer through bpaf's
/// `parse` combinator, so malformed input is reported by bpaf itself.
#[derive(Debug, Clone, Bpaf)]
#[bpaf(options)]
pub struct RawArgs {
  #[bpaf(long("list-crds"), switch)]
  pub list_crds: bool,
  #[bpaf(long("print-crd"), argument("NAME"), parse(non_empty_text), optional)]
  pub print_crd: Option<String>,
  #[bpaf(long("parallelism"), argument("N"), parse(positive), optional)]
  pub parallelism: Option<usize>,
  #[bpaf(long("config"), argument("PATH"), parse(non_empty_path), optional)]
  pub config: Option<PathBuf>,
  #[bpaf(long("kubeconfig"), argument("PATH"), parse(non_empty_path), optional)]
  pub kubeconfig: Option<PathBuf>,
  #[bpaf(long("kubecontext"), argument("NAME"), parse(non_empty_text), optional)]
  pub kubecontext: Option<String>,
  #[bpaf(positional("PACKAGE"))]
  pub paths: Vec<PathBuf>,
}

/// Rejects a text option declared with an empty value; bpaf renders the
/// offending `--option ""` or `--option=` form next to this message.
fn non_empty_text(value: String) -> Result<String, &'static str> {
  if value.is_empty() {
    Err("expected a non-empty value")
  } else {
    Ok(value)
  }
}

/// Rejects a path option declared with an empty value.
fn non_empty_path(value: PathBuf) -> Result<PathBuf, &'static str> {
  if value.as_os_str().is_empty() {
    Err("expected a non-empty value")
  } else {
    Ok(value)
  }
}

/// Rejects a non-positive `--parallelism`; bpaf's `FromStr` already rejected
/// non-numeric, negative, and out-of-range values before this runs.
const fn positive(value: usize) -> Result<usize, &'static str> {
  if value > 0 {
    Ok(value)
  } else {
    Err("expected a positive integer for --parallelism")
  }
}

/// Runs the bpaf grammar on `tokens` (the arguments after `argv[0]`).
///
/// bpaf's own help output is never rendered: a stdout failure maps to
/// [`Parsed::Help`] so the caller can print the curated help text instead.
///
/// # Errors
///
/// Returns [`CliError::Arguments`] carrying bpaf's monochrome message for any
/// unknown, missing, duplicate, or invalid token.
pub fn parse_tokens(tokens: &[String]) -> Result<Parsed, CliError> {
  match raw_args().run_inner(tokens) {
    Ok(raw) => Ok(Parsed::Args(raw)),
    Err(ParseFailure::Stdout(..)) => Ok(Parsed::Help),
    Err(ParseFailure::Stderr(message)) => Err(CliError::Arguments(message.monochrome(true))),
    Err(ParseFailure::Completion(message)) => Err(CliError::Arguments(message)),
  }
}
