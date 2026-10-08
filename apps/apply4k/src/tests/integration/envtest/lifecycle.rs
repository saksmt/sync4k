use k8s_openapi::api::core::v1::Namespace;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::Api;
use kube::Client;

/// Create a namespace with the given name.
///
/// Returns the created object. If the namespace already exists the call fails; use
/// `ensure_namespace` if you need idempotent creation.
pub async fn create_namespace(client: &Client, name: &str) -> Result<Namespace, kube::Error> {
    let api: Api<Namespace> = Api::all(client.clone());
    let ns = Namespace {
        metadata: ObjectMeta {
            name: Some(name.to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    api.create(&Default::default(), &ns).await
}

/// Delete a namespace by name.
///
/// Note: because envtest has no controller-manager, the namespace will be removed
/// immediately from etcd rather than going through the usual Terminating phase.
#[allow(dead_code)]
pub async fn delete_namespace(client: &Client, name: &str) -> Result<(), kube::Error> {
    let api: Api<Namespace> = Api::all(client.clone());
    api.delete(name, &Default::default()).await?;
    Ok(())
}
