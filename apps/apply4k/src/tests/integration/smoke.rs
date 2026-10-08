use crate::tests::integration::envtest::EnvTest;
use k8s_openapi::api::core::v1::Namespace;
use kube::api::{Api, ListParams};

#[tokio::test]
async fn envtest_starts_and_lists_namespaces() {
    let env = EnvTest::shared().await;
    let ns = env
        .namespace("smoke")
        .await
        .expect("create test namespace");

    // The namespace should exist in the cluster.
    let namespaces: Api<Namespace> = Api::all(ns.client().clone());
    let list = namespaces.list(&ListParams::default()).await.expect("list namespaces");
    let created = list
        .items
        .into_iter()
        .find(|item| item.metadata.name.as_deref() == Some(ns.name()));
    assert!(created.is_some(), "expected created namespace to be listed");
}
