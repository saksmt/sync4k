use crate::history::History;
use crate::k8s_parse::KubeObject;
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::ManifestPlugin;
use crate::plugins::manifest::wait::WaitPlugin;
use kube::api::GroupVersionKind;
use std::sync::Arc;

#[tokio::test]
async fn non_wait_manifest_passes_through_unchanged() {
    let gvk = GroupVersionKind::gvk("", "v1", "ConfigMap");
    let raw_object = super::object_with_name(&gvk, "my-config");
    let manifest = KubeObject {
        gvk: gvk.clone(),
        raw_object,
        source_document_name: "test.yaml".to_string(),
    };

    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, Arc::new(super::driver::NoOpWatchDriver));

    let result = plugin
        .apply(manifest, ResolvedPath(vec![]))
        .await
        .expect("non-wait manifest should pass through");

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].gvk, gvk);
    assert_eq!(
        result[0].raw_object.metadata.name.as_deref(),
        Some("my-config")
    );
}
