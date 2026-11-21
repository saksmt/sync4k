extern crate core;

use anyhow::Result;
use apply4k::api_definitions::ApiDefinitions;
use apply4k::apply_context::BaseApplyContext;
use apply4k::cli::{parse_parallelism, resolve_apply_path};
use apply4k::history::History;
use apply4k::package::FSPackage;
use apply4k::package_path::PathBuilder;
use apply4k::plugins::file::{ExecutableFilePlugin, ManifestFilePlugin};
use apply4k::plugins::manifest::wait::WaitPlugin;
use apply4k::plugins::manifest::{HashingPlugin, SkipAlreadyAppliedPlugin};
use apply4k::plugins::package::NullContentHandler;
use apply4k::service::Service;
use kube::config::KubeConfigOptions;
use std::env;
use std::ops::Deref;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let path = resolve_apply_path(&env::args().collect::<Vec<_>>())?;
    let parallelism = parse_parallelism(env::var("PARALLELISM").ok().as_deref());

    let kube_config = kube::Config::from_kubeconfig(&KubeConfigOptions::default()).await?;
    let client = kube::Client::try_from(kube_config)?;
    client.apiserver_version().await?;

    let api_definitions = ApiDefinitions::new();
    api_definitions.init_from_k8s(client.clone()).await?;

    let service = Service::<BaseApplyContext<_, _, _>>::new(
        parallelism,
        client.clone(),
        &api_definitions,
        History::new(),
    );

    let context = BaseApplyContext {
        content_handler: NullContentHandler,
        file_plugin: (
            ExecutableFilePlugin::default(),
            ManifestFilePlugin::default(),
        ),
        manifest_plugin: (
            HashingPlugin::default(),
            (
                WaitPlugin::new(client.clone(), &api_definitions, service.history()),
                SkipAlreadyAppliedPlugin::new_default(client.clone(), &api_definitions),
            ),
        ),
    };

    let pkg = FSPackage::from(path)?;
    service
        .apply(&context, pkg.deref(), PathBuilder::new())
        .await?;

    Ok(())
}
