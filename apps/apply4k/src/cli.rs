use std::path::PathBuf;

use thiserror::Error;

pub const DEFAULT_PARALLELISM: usize = 4;

#[derive(Error, Debug)]
pub enum CliError {
  #[error("missing path argument")]
  MissingPath,
  #[error("too many arguments: expected 1 path argument, got {count}")]
  TooManyArgs { count: usize },
  #[error("invalid path: {}", path.display())]
  InvalidPath { path: PathBuf },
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

/// Resolve the single positional path argument from the full argument vector
/// (including the program name at index 0).
///
/// The path must exist and be a regular file or a directory.
///
/// # Errors
///
/// Returns [`CliError::MissingPath`] when no path argument is given,
/// [`CliError::TooManyArgs`] when more than one path argument is given, and
/// [`CliError::InvalidPath`] when the path does not exist.
pub fn resolve_apply_path(args: &[String]) -> Result<PathBuf, CliError> {
  if args.len() < 2 {
    return Err(CliError::MissingPath);
  }
  if args.len() > 2 {
    return Err(CliError::TooManyArgs {
      count: args.len() - 1,
    });
  }
  let path = PathBuf::from(&args[1]);
  if path.is_file() || path.is_dir() {
    Ok(path)
  } else {
    Err(CliError::InvalidPath { path })
  }
}
