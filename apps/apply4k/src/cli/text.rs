//! Static help, short usage, and version strings for the CLI.
//!
//! These are the only user-facing renderings of the command-line surface: the
//! parser never prints its own generated help.

/// Full `--help` text: purpose, usage line, option list, kubeconfig
/// resolution, and the ordering/parallelization rules. Ends with exactly one
/// newline.
#[must_use]
pub const fn help_text() -> &'static str {
  "\
apply4k applies Kubernetes manifests like `kubectl apply -f`, but orders
manifests explicitly by file name: files that share a parallel prefix run
concurrently, client-side waits and packages are supported, and package/config
metadata is read for ordering and plugin behavior.

Usage: apply4k [OPTIONS] <PACKAGE>...

Options:
  -h, --help             Print this help and exit
      --version          Print the version and exit
      --parallelism <N>  Apply at most N files concurrently (default: 4)
      --config <PATH>    Explicit package config for every top-level input package
      --kubeconfig <PATH>  Kubeconfig file overriding KUBECONFIG and the default
      --kubecontext <NAME>  Kubeconfig context overriding the current context
      --list-crds        List the known client-side CRDs and exit
      --print-crd <NAME> Print the YAML for one client-side CRD and exit

Kubeconfig resolution: by default apply4k honors the KUBECONFIG environment
variable and the default kubeconfig; --kubeconfig overrides both, and
--kubecontext overrides the current context.

Ordering and parallelization: files are applied in file name order, documents
within a file top to bottom; files that share a parallel prefix run
concurrently, groups run in order, and multiple package paths run sequentially
in CLI order. Parallelism comes from --parallelism, then the PARALLELISM
environment variable, then the default of 4.
"
}

/// Compact usage shown instead of the full help.
///
/// Lists the usage line, every option form on one line, and a pointer to
/// `apply4k --help`. Contains no positioning or ordering prose and ends with
/// exactly one newline.
#[must_use]
pub const fn short_usage() -> &'static str {
  "\
Usage: apply4k [OPTIONS] <PACKAGE>...
Options: -h, --help | --version | --parallelism <N> | --config <PATH> | --kubeconfig <PATH> | --kubecontext <NAME> | --list-crds | --print-crd <NAME>
Run `apply4k --help` for the full description.
"
}

/// `apply4k <version>` built from the crate name and version at compile time,
/// with no trailing newline and no hardcoded version literal.
#[must_use]
pub const fn version_text() -> &'static str {
  concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"))
}
