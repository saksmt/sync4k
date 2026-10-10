use crate::history::History;
use crate::package_path::{ResolvedPath, ResolvedPathElement};
use crate::plugins::manifest::wait::WaitPlugin;
use crate::plugins::manifest::wait::model;
use crate::tests::plugins::manifest::wait::{
    applied_manifest, manifest_with_labels_annotations, parse_wait,
};
use kube::api::GroupVersionKind;
use std::sync::Arc;

fn plugin_with_history(history: &History) -> WaitPlugin<'_> {
    WaitPlugin::new_with_driver(history, Arc::new(super::driver::NoOpWatchDriver))
}

#[test]
fn materialize_package_reference_to_file() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base.yaml".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("apps", "v1", "Deployment"),
            "my-deploy",
            Some("default"),
        )],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source: ./base.yaml
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert_eq!(
        target.gvk(),
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert!(
        target
            .selectors()
            .contains(&model::ObjectSelector::Name("my-deploy".to_string()))
    );
    assert!(
        target
            .selectors()
            .contains(&model::ObjectSelector::Namespace("default".to_string()))
    );
    assert!(target.is_metadata_only());
}

#[test]
fn materialize_configured_package_reference_with_match_by() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![
            applied_manifest(
                GroupVersionKind::gvk("apps", "v1", "Deployment"),
                "my-deploy",
                Some("default"),
            ),
            applied_manifest(
                GroupVersionKind::gvk("", "v1", "ConfigMap"),
                "my-config",
                Some("kube-system"),
            ),
        ],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: configured-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source:
          package: ./base
          matchBy:
            matchName: false
            matchNamespace: false
            labels:
              - sync4k.io/managed-by
            annotations:
              - apply.sync4k/hash
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 2);
    for target in &targets {
        assert!(
            !target
                .selectors()
                .iter()
                .any(|s| matches!(s, model::ObjectSelector::Name(_)))
        );
        assert!(
            !target
                .selectors()
                .iter()
                .any(|s| matches!(s, model::ObjectSelector::Namespace(_)))
        );
        let labels = target
            .selectors()
            .iter()
            .find_map(|s| match s {
                model::ObjectSelector::Labels(labels) => Some(labels),
                _ => None,
            })
            .expect("labels selector should be present");
        assert_eq!(
            labels.get("sync4k.io/managed-by"),
            Some(&"apply4k".to_string())
        );
        let annotations = target
            .selectors()
            .iter()
            .find_map(|s| match s {
                model::ObjectSelector::Annotations(annotations) => Some(annotations),
                _ => None,
            })
            .expect("annotations selector should be present");
        assert_eq!(
            annotations.get("apply.sync4k/hash"),
            Some(&"abc123".to_string())
        );
    }
}

#[test]
fn materialize_package_reference_with_manifest_filters() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![
            applied_manifest(
                GroupVersionKind::gvk("apps", "v1", "Deployment"),
                "my-deploy",
                Some("default"),
            ),
            applied_manifest(
                GroupVersionKind::gvk("", "v1", "ConfigMap"),
                "my-config",
                Some("default"),
            ),
        ],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: filtered-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source:
          package: ./base
          manifestFilters:
            - apiVersion: apps/v1
              kind: Deployment
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets[0].gvk(),
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert!(
        targets[0]
            .selectors()
            .contains(&model::ObjectSelector::Name("my-deploy".to_string()))
    );
}

#[test]
fn materialize_package_reference_to_unapplied_path_fails() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let history = History::new();
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: missing-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source: ./base.yaml
        waitFor:
          - presence: present
"#,
    );

    let result = model::WaitTarget::from_crd(plugin.history(), &wait_path, &wait.spec.objects.0[0]);
    assert!(matches!(
        result,
        Err(crate::plugins::manifest::wait::Error::UnresolvedReferencePath { .. })
    ));
}

#[test]
fn materialize_descendant_manifests_under_referenced_directory() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let base_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base".to_string()),
    ]);
    let child_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base".to_string()),
        ResolvedPathElement("child.yaml".to_string()),
    ]);
    let sibling_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("sibling".to_string()),
    ]);
    let history = History::new();
    history.add(
        base_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("apps", "v1", "Deployment"),
            "parent-deploy",
            Some("default"),
        )],
    );
    history.add(
        child_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("", "v1", "ConfigMap"),
            "child-config",
            Some("default"),
        )],
    );
    history.add(
        sibling_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("", "v1", "Secret"),
            "sibling-secret",
            Some("default"),
        )],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: descendant-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source:
          package: ./base
          matchBy:
            matchName: true
            matchNamespace: true
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 2);
    assert!(targets.iter().any(|t| {
        t.selectors()
            .contains(&model::ObjectSelector::Name("parent-deploy".to_string()))
    }));
    assert!(targets.iter().any(|t| {
        t.selectors()
            .contains(&model::ObjectSelector::Name("child-config".to_string()))
    }));
    assert!(!targets.iter().any(|t| {
        t.selectors()
            .contains(&model::ObjectSelector::Name("sibling-secret".to_string()))
    }));
}

#[test]
fn materialize_manifest_filters_yielding_zero_matches_fails() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("apps", "v1", "Deployment"),
            "my-deploy",
            Some("default"),
        )],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: zero-match-filter-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source:
          package: ./base
          manifestFilters:
            - apiVersion: v1
              kind: Pod
        waitFor:
          - presence: present
"#,
    );

    let result = model::WaitTarget::from_crd(plugin.history(), &wait_path, &wait.spec.objects.0[0]);
    assert!(matches!(
        result,
        Err(crate::plugins::manifest::wait::Error::FilteredReferencePath { .. })
    ));
}

#[test]
fn materialize_manifest_without_namespace_omits_namespace_selector() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base.yaml".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![applied_manifest(
            GroupVersionKind::gvk("rbac.authorization.k8s.io", "v1", "ClusterRole"),
            "my-role",
            None,
        )],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: cluster-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source: ./base.yaml
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 1);
    assert!(
        !targets[0]
            .selectors()
            .iter()
            .any(|s| matches!(s, model::ObjectSelector::Namespace(_)))
    );
}

#[test]
fn materialize_absent_label_and_annotation_keys_are_omitted() {
    let wait_path = ResolvedPath(vec![ResolvedPathElement("wait".to_string())]);
    let ref_path = ResolvedPath(vec![
        ResolvedPathElement("wait".to_string()),
        ResolvedPathElement("base.yaml".to_string()),
    ]);
    let history = History::new();
    history.add(
        ref_path,
        vec![manifest_with_labels_annotations(
            GroupVersionKind::gvk("apps", "v1", "Deployment"),
            "my-deploy",
            Some("default"),
            std::collections::BTreeMap::from([("env".to_string(), "prod".to_string())]),
            std::collections::BTreeMap::from([(
                "apply.sync4k/hash".to_string(),
                "abc123".to_string(),
            )]),
        )],
    );
    let plugin = plugin_with_history(&history);

    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: missing-keys-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source:
          package: ./base.yaml
          matchBy:
            matchName: false
            matchNamespace: false
            labels:
              - missing.label/key
            annotations:
              - missing.annotation/key
        waitFor:
          - presence: present
"#,
    );

    let targets: Vec<_> = wait
        .spec
        .objects
        .0
        .iter()
        .map(|spec| model::WaitTarget::from_crd(plugin.history(), &wait_path, spec))
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(targets.len(), 1);
    assert!(
        !targets[0]
            .selectors()
            .iter()
            .any(|s| matches!(s, model::ObjectSelector::Labels(_)))
    );
    assert!(
        !targets[0]
            .selectors()
            .iter()
            .any(|s| matches!(s, model::ObjectSelector::Annotations(_)))
    );
}
