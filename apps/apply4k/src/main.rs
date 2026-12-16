extern crate core;

use anyhow::{Result, anyhow};
use apply4k::api_definitions::ApiDefinitions;
use apply4k::cli::{self, ApplyArgs, CliCommand};
use apply4k::crds;
use apply4k::kube_config;
use apply4k::package::config;
use apply4k::runner;
use std::env;
use std::io::Write;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> Result<ExitCode> {
  tracing_subscriber::fmt::init();

  let args: Vec<String> = env::args().collect();
  let command = match cli::parse_cli(&args) {
    Ok(command) => command,
    Err(err) => {
      let mut stderr = std::io::stderr().lock();
      write!(stderr, "error: {err}\n\n{}", cli::short_usage())?;
      stderr.flush()?;
      return Ok(ExitCode::FAILURE);
    }
  };

  match command {
    CliCommand::Help => write_stdout(cli::help_text())?,
    CliCommand::Version => write_stdout(&format!("{}\n", cli::version_text()))?,
    CliCommand::ListCrds => {
      let mut stdout = std::io::stdout().lock();
      for name in crds::known_names() {
        writeln!(stdout, "{name}")?;
      }
      stdout.flush()?;
    }
    CliCommand::PrintCrd(name) => {
      let crd = crds::find(&name).ok_or_else(|| anyhow!("unknown CRD {name:?}"))?;
      write_stdout(&crds::render_yaml(&crd)?)?;
    }
    CliCommand::Apply(args) => return apply(args).await,
  }
  Ok(ExitCode::SUCCESS)
}

/// Writes `text` to stdout verbatim and flushes it, so the exact trailing
/// newlines of the static texts and rendered YAML survive unchanged.
fn write_stdout(text: &str) -> Result<()> {
  let mut stdout = std::io::stdout().lock();
  stdout.write_all(text.as_bytes())?;
  stdout.flush()?;
  Ok(())
}

/// Runs apply mode in the required order: the explicit `--config` override
/// loads first (before any kubeconfig or cluster access), then parallelism
/// resolves from CLI over `PARALLELISM`, then the kubeconfig/context
/// overrides, client and discovery setup, and finally every package path in
/// command-line order.
async fn apply(args: ApplyArgs) -> Result<ExitCode> {
  let ApplyArgs {
    paths,
    parallelism,
    config: config_path,
    kubeconfig,
    kubecontext,
  } = args;
  let options_override = config_path.as_deref().map(config::load_file).transpose()?;
  let parallelism = cli::resolve_parallelism(parallelism, env::var("PARALLELISM").ok().as_deref());

  let cluster_config = kube_config::load(kubeconfig.as_deref(), kubecontext.as_deref()).await?;
  let client = kube::Client::try_from(cluster_config)?;
  client.apiserver_version().await?;

  let api_definitions = ApiDefinitions::new();
  api_definitions.init_from_k8s(client.clone()).await?;

  runner::apply_packages(
    client,
    &api_definitions,
    parallelism,
    &paths,
    options_override.as_ref(),
  )
  .await?;

  Ok(ExitCode::SUCCESS)
}
