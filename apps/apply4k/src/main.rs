extern crate core;

use anyhow::Result;
use apply4k::api_definitions::ApiDefinitions;
use apply4k::apply_context::BaseApplyContext;
use apply4k::history::History;
use apply4k::package::FSPackage;
use apply4k::package_path::PathBuilder;
use apply4k::service::Service;
use std::ops::Deref;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    use kube::CustomResourceExt;

    let crd = apply4k::plugins::manifest::wait::crd::Wait::crd();
    let ser = serde_yaml::to_string(&crd)?;
    println!("{}", ser);

    use apply4k::util::timeout::Timeout;

    println!("{}", Timeout::try_from("P1W25DT12H31.5S")?);
    println!("{}", Timeout::try_from("P1W25DT12H31.5S")?.to_iso8601());

    println!();

    // 1 hour 7 minutes 2 seconds 3 microseconds 5 nanoseconds
    println!(
        "{}",
        Timeout::try_from("1h 2s3micro 7 minutes 5nanoseconds 60minutes")?
    );
    println!(
        "{}",
        Timeout::try_from("1h 2s3micro 7 minutes 5nanoseconds")?.to_iso8601()
    );

    Ok(())
}

async fn run() -> Result<()> {
    let path = std::env::args().nth(1).unwrap();
    let content_handlers = (
        apply4k::plugins::package::TarHandler {},
        (
            apply4k::plugins::package::ZipHandler {},
            apply4k::plugins::package::ZipHandler {},
        ),
    );
    let file_plugins = (
        (apply4k::plugins::file::ExecutableFilePlugin::default()),
        (apply4k::plugins::file::ManifestFilePlugin::default()),
    );

    let kube_config_options = kube::config::KubeConfigOptions::default();
    let kube_config = kube::Config::from_kubeconfig(&kube_config_options).await?;
    let kube_client = kube::Client::try_from(kube_config)?;
    let discovery = kube::Discovery::new(kube_client.clone());
    let mut api_definitions = ApiDefinitions::new();
    api_definitions.init_from_k8s(kube_client.clone()).await?;

    kube_client.apiserver_version().await?;

    let service = Service::<BaseApplyContext<_, _, _>>::new(
        5,
        kube_client.clone(),
        &api_definitions,
        History::new(),
    );

    let manifest_plugins = (
        apply4k::plugins::manifest::HashingPlugin::default(),
        (
            apply4k::plugins::manifest::wait::WaitPlugin::new(
                kube_client.clone(),
                &api_definitions,
                service.history(),
            ),
            apply4k::plugins::manifest::SkipAlreadyAppliedPlugin::new_default(
                kube_client.clone(),
                &api_definitions,
            ),
        ),
    );
    let context = BaseApplyContext {
        content_handler: content_handlers,
        file_plugin: file_plugins,
        manifest_plugin: manifest_plugins,
    };
    let pkg = FSPackage::from(PathBuf::from(path.clone()))?;
    service
        .apply(&context, pkg.deref(), PathBuilder::new())
        .await?;

    Ok(())
}
