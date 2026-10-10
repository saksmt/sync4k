use crate::plugins::manifest::wait::crd;
use crate::plugins::manifest::wait::model;
use crate::tests::plugins::manifest::wait::parse_wait;
use kube::api::GroupVersionKind;

#[test]
fn parse_resource_with_presence_present() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: resource-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - namespace: default
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::Resource(resource) = &wait.spec.objects.0[0] else {
        panic!("expected Resource wait object");
    };

    assert_eq!(resource.api_resource.kind, "Deployment");
    assert_eq!(resource.api_resource.group, "apps");
    assert_eq!(resource.api_resource.version, "v1");
    assert_eq!(resource.api_resource.api_version(), "apps/v1");
    assert_eq!(resource.selectors.len(), 1);
    assert!(matches!(
        resource.selectors[0],
        crd::ObjectSelector::InNamespace { .. }
    ));
    assert_eq!(resource.wait_for.len(), 1);
    assert!(matches!(
        resource.wait_for[0],
        crd::WaitTarget::Presence(crd::ResourceState::Present)
    ));
}

#[test]
fn parse_package_reference_with_per_resource_status_condition() {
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
          - statusCondition:
              perResource:
                - resourceType:
                    apiVersion: v1
                    kind: Pod
                  requiredValue: Ready
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::PackageReference(reference) = &wait.spec.objects.0[0] else {
        panic!("expected PackageReference wait object");
    };

    let crd::WaitObjectRefSpec::Manifest(path) = &reference.source else {
        panic!("expected Manifest source");
    };
    let path_str: String = path.clone().into();
    assert_eq!(path_str, "base.yaml");

    assert_eq!(reference.wait_for.len(), 1);
    let crd::WaitTarget::StatusCondition(status_condition) = &reference.wait_for[0] else {
        panic!("expected StatusCondition target");
    };
    let crd::StatusConditionSpec::PerResource {
        per_resource: overrides,
    } = status_condition
    else {
        panic!("expected per-resource status condition spec");
    };
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0].resource_type.kind, "Pod");
    assert_eq!(overrides[0].resource_type.group, "");
    assert_eq!(overrides[0].resource_type.version, "v1");
    assert_eq!(overrides[0].resource_type.api_version(), "v1");
    assert_eq!(overrides[0].required_value, "Ready");
}

#[test]
fn parse_package_reference_with_configured_source() {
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
            matchName: true
            matchNamespace: false
            labels:
              - sync4k.io/managed-by
            annotations:
              - apply.sync4k/hash
            additionalFilters:
              - namespace: default
          manifestFilters:
            - apiVersion: apps/v1
              kind: Deployment
              name: my-deploy
              namespace: default
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::PackageReference(reference) = &wait.spec.objects.0[0] else {
        panic!("expected PackageReference wait object");
    };

    let crd::WaitObjectRefSpec::Configured {
        package,
        match_by,
        manifest_filters,
    } = &reference.source
    else {
        panic!("expected Configured source");
    };

    let package_str: String = package.clone().into();
    assert_eq!(package_str, "base");

    let match_by = match_by.as_ref().expect("matchBy should be present");
    assert_eq!(match_by.match_name, Some(true));
    assert_eq!(match_by.match_namespace, Some(false));
    assert_eq!(
        match_by.labels,
        Some(vec!["sync4k.io/managed-by".to_string()])
    );
    assert_eq!(
        match_by.annotations,
        Some(vec!["apply.sync4k/hash".to_string()])
    );

    let additional_filters = match_by
        .additional_filters
        .as_ref()
        .expect("additionalFilters should be present");
    assert_eq!(additional_filters.len(), 1);
    assert!(matches!(
        additional_filters[0],
        crd::ObjectSelector::InNamespace { .. }
    ));

    let manifest_filters = manifest_filters
        .as_ref()
        .expect("manifestFilters should be present");
    assert_eq!(manifest_filters.len(), 1);
    let crd::ObjectSelector::ByNamespacedName {
        api_version,
        kind,
        name,
        namespace,
    } = &manifest_filters[0]
    else {
        panic!(
            "expected ByNamespacedName manifest filter, got {:?}",
            manifest_filters[0]
        );
    };
    assert_eq!(api_version, "apps/v1");
    assert_eq!(kind, "Deployment");
    assert_eq!(name, "my-deploy");
    assert_eq!(namespace, "default");
}

#[test]
fn parse_json_path_target() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: jsonpath-wait
spec:
  timeout: 10s
  objects:
    - resource:
        apiResource:
          kind: ConfigMap
        selectors: []
        waitFor:
          - jsonPath:
              expression: ".data.foo"
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::Resource(resource) = &wait.spec.objects.0[0] else {
        panic!("expected Resource wait object");
    };

    assert_eq!(resource.wait_for.len(), 1);
    let crd::WaitTarget::JsonPath(json_path) = &resource.wait_for[0] else {
        panic!("expected JsonPath target");
    };
    assert_eq!(json_path.expression, ".data.foo");
}

#[test]
fn parse_selector_by_name() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: by-name-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::Resource(resource) = &wait.spec.objects.0[0] else {
        panic!("expected Resource wait object");
    };

    assert_eq!(resource.selectors.len(), 1);
    let crd::ObjectSelector::ByName {
        api_version,
        kind,
        name,
    } = &resource.selectors[0]
    else {
        panic!("expected ByName selector, got {:?}", resource.selectors[0]);
    };
    assert_eq!(api_version, "apps/v1");
    assert_eq!(kind, "Deployment");
    assert_eq!(name, "my-deploy");
}

#[test]
fn parse_selector_by_namespaced_name() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: by-namespaced-name-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let crd::WaitObjectSpec::Resource(resource) = &wait.spec.objects.0[0] else {
        panic!("expected Resource wait object");
    };

    assert_eq!(resource.selectors.len(), 1);
    let crd::ObjectSelector::ByNamespacedName {
        api_version,
        kind,
        name,
        namespace,
    } = &resource.selectors[0]
    else {
        panic!(
            "expected ByNamespacedName selector, got {:?}",
            resource.selectors[0]
        );
    };
    assert_eq!(api_version, "apps/v1");
    assert_eq!(kind, "Deployment");
    assert_eq!(name, "my-deploy");
    assert_eq!(namespace, "default");
}

#[test]
fn convert_metadata_only_resource_target() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: metadata-only-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - namespace: default
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert!(target.is_metadata_only());
    assert_eq!(
        target.gvk(),
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.selectors().len(), 1);
    assert!(matches!(
        target.selectors()[0],
        model::ObjectSelector::Namespace(ref ns) if ns == "default"
    ));
    assert_eq!(target.conditions().len(), 1);
    assert!(matches!(
        target.conditions()[0],
        model::WaitConditionKind::Presence(model::PresenceCondition::Present)
    ));
}

#[test]
fn convert_full_object_resource_with_status_condition() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: status-condition-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
        waitFor:
          - statusCondition: Ready
"#,
    );

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert!(!target.is_metadata_only());
    assert_eq!(
        target.gvk(),
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.selectors().len(), 1);
    assert!(matches!(
        target.selectors()[0],
        model::ObjectSelector::Name(ref name) if name == "my-deploy"
    ));
    assert_eq!(target.conditions().len(), 1);
    assert!(matches!(
        target.conditions()[0],
        model::WaitConditionKind::StatusCondition(model::StatusCondition::Type(ref t)) if t == "Ready"
    ));
}

#[test]
fn convert_full_object_resource_with_json_path() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: jsonpath-wait
spec:
  timeout: 10s
  objects:
    - resource:
        apiResource:
          kind: ConfigMap
        selectors: []
        waitFor:
          - jsonPath:
              expression: ".data.foo"
"#,
    );

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert!(!target.is_metadata_only());
    assert_eq!(target.gvk(), GroupVersionKind::gvk("", "v1", "ConfigMap"));
    assert!(target.selectors().is_empty());
    assert_eq!(target.conditions().len(), 1);
    assert!(matches!(
        target.conditions()[0],
        model::WaitConditionKind::JsonPath(model::JsonPathCondition { ref expression, .. }) if expression == ".data.foo"
    ));
}

#[test]
fn convert_mixed_wait_targets_on_same_object() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: mixed-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: v1
          kind: Pod
        selectors:
          - namespace: default
          - apiVersion: v1
            kind: Pod
            name: my-pod
        waitFor:
          - presence: present
          - statusCondition: Ready
"#,
    );

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert!(!target.is_metadata_only());
    assert_eq!(target.gvk(), GroupVersionKind::gvk("", "v1", "Pod"));
    assert_eq!(target.selectors().len(), 2);
    assert_eq!(target.conditions().len(), 2);
    assert!(matches!(
        target.conditions()[0],
        model::WaitConditionKind::Presence(model::PresenceCondition::Present)
    ));
    assert!(matches!(
        target.conditions()[1],
        model::WaitConditionKind::StatusCondition(model::StatusCondition::Type(ref t)) if t == "Ready"
    ));
}

#[test]
fn classify_metadata_only_vs_full_object_targets() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: classify-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - namespace: default
        waitFor:
          - presence: present
    - resource:
        apiResource:
          apiVersion: v1
          kind: Pod
        selectors:
          - apiVersion: v1
            kind: Pod
            name: my-pod
        waitFor:
          - jsonPath:
              expression: ".status.phase"
"#,
    );

    assert_eq!(targets.len(), 2);
    assert!(targets[0].is_metadata_only());
    assert!(!targets[1].is_metadata_only());
}

#[test]
fn convert_resource_with_empty_wait_for_defaults_to_present() {
    let targets = super::targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: default-present-wait
spec:
  timeout: 30s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - namespace: default
        waitFor: []
"#,
    );

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert!(target.is_metadata_only());
    assert_eq!(
        target.gvk(),
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.conditions().len(), 1);
    assert!(matches!(
        target.conditions()[0],
        model::WaitConditionKind::Presence(model::PresenceCondition::Present)
    ));
}

#[test]
fn invalid_json_path_returns_error() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: invalid-jsonpath-wait
spec:
  timeout: 10s
  objects:
    - resource:
        apiResource:
          kind: ConfigMap
        selectors: []
        waitFor:
          - jsonPath:
              expression: "[invalid"
"#,
    );

    let history = crate::history::History::new();
    let plugin = crate::plugins::manifest::wait::WaitPlugin::new_with_driver(
        &history,
        std::sync::Arc::new(super::driver::NoOpWatchDriver),
    );
    let path = crate::package_path::ResolvedPath(vec![crate::package_path::ResolvedPathElement(
        "wait".to_string(),
    )]);
    let result = model::WaitTarget::from_crd(plugin.history(), &path, &wait.spec.objects.0[0]);
    assert!(matches!(
        result,
        Err(crate::plugins::manifest::wait::Error::InvalidJsonPath { .. })
    ));
}
