use crate::plugins::manifest::wait::crd;
use crate::plugins::manifest::wait::model;
use crate::plugins::manifest::wait::model::{
    EvaluationResult, JsonPathCondition, PerResourceStatusCondition, PresenceCondition,
    StatusCondition, WaitCondition, WaitTarget,
};
use crate::plugins::manifest::wait::{build_watcher_config, event_matches_annotations};
use jsonpath_rust::JsonPath;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelectorRequirement, ObjectMeta};
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

fn parse_wait(yaml: &str) -> crd::Wait {
    serde_yaml::from_str(yaml).expect("wait manifest should parse")
}

fn targets_from_wait(yaml: &str) -> Vec<model::WaitTarget> {
    let wait = parse_wait(yaml);
    wait.spec
        .objects
        .0
        .iter()
        .map(model::from_crd)
        .collect::<Result<Vec<_>, _>>()
        .expect("conversion should succeed")
        .into_iter()
        .flatten()
        .collect()
}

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
    assert_eq!(
        resource.api_resource.api_version.as_deref(),
        Some("apps/v1")
    );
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
    assert_eq!(
        overrides[0].resource_type.api_version.as_deref(),
        Some("v1")
    );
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
    let targets = targets_from_wait(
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
        target.gvk,
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.selectors.len(), 1);
    assert!(matches!(
        target.selectors[0],
        model::ObjectSelector::Namespace(ref ns) if ns == "default"
    ));
    assert_eq!(target.conditions.len(), 1);
    assert!(matches!(
        target.conditions[0],
        model::WaitCondition::Presence(model::PresenceCondition::Present)
    ));
}

#[test]
fn convert_full_object_resource_with_status_condition() {
    let targets = targets_from_wait(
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
        target.gvk,
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.selectors.len(), 1);
    assert!(matches!(
        target.selectors[0],
        model::ObjectSelector::Name(ref name) if name == "my-deploy"
    ));
    assert_eq!(target.conditions.len(), 1);
    assert!(matches!(
        target.conditions[0],
        model::WaitCondition::StatusCondition(model::StatusCondition::Type(ref t)) if t == "Ready"
    ));
}

#[test]
fn convert_full_object_resource_with_json_path() {
    let targets = targets_from_wait(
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
    assert_eq!(target.gvk, GroupVersionKind::gvk("", "v1", "ConfigMap"));
    assert!(target.selectors.is_empty());
    assert_eq!(target.conditions.len(), 1);
    assert!(matches!(
        target.conditions[0],
        model::WaitCondition::JsonPath(model::JsonPathCondition { ref expression, .. }) if expression == ".data.foo"
    ));
}

#[test]
fn convert_mixed_wait_targets_on_same_object() {
    let targets = targets_from_wait(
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
    assert_eq!(target.gvk, GroupVersionKind::gvk("", "v1", "Pod"));
    assert_eq!(target.selectors.len(), 2);
    assert_eq!(target.conditions.len(), 2);
    assert!(matches!(
        target.conditions[0],
        model::WaitCondition::Presence(model::PresenceCondition::Present)
    ));
    assert!(matches!(
        target.conditions[1],
        model::WaitCondition::StatusCondition(model::StatusCondition::Type(ref t)) if t == "Ready"
    ));
}

#[test]
fn classify_metadata_only_vs_full_object_targets() {
    let targets = targets_from_wait(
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
    let targets = targets_from_wait(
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
        target.gvk,
        GroupVersionKind::gvk("apps", "v1", "Deployment")
    );
    assert_eq!(target.conditions.len(), 1);
    assert!(matches!(
        target.conditions[0],
        model::WaitCondition::Presence(model::PresenceCondition::Present)
    ));
}

#[test]
fn convert_package_reference_returns_unsupported_error() {
    let wait = parse_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: unsupported-ref-wait
spec:
  timeout: 1m
  objects:
    - packageReference:
        source: ./base.yaml
        waitFor:
          - presence: present
"#,
    );

    assert_eq!(wait.spec.objects.0.len(), 1);
    let result = model::from_crd(&wait.spec.objects.0[0]);
    assert!(matches!(
        result,
        Err(crate::plugins::manifest::wait::Error::UnsupportedPackageReference { .. })
    ));
}

fn make_object(status: serde_json::Value) -> DynamicObject {
    let mut obj = DynamicObject {
        types: Some(kube::core::TypeMeta {
            api_version: "apps/v1".to_string(),
            kind: "Deployment".to_string(),
        }),
        metadata: ObjectMeta::default(),
        data: serde_json::Value::Object(serde_json::Map::default()),
    };
    obj.data["status"] = status;
    obj
}

#[test]
fn evaluate_present_succeeds_when_object_exists() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::Presence(PresenceCondition::Present)],
    };
    let obj = make_object(json!({}));

    assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_present_fails_when_object_absent() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::Presence(PresenceCondition::Present)],
    };

    let result = target.evaluate(None);
    assert!(
        matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitCondition::Presence(PresenceCondition::Present)))
    );
}

#[test]
fn evaluate_absent_succeeds_when_object_absent() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::Presence(PresenceCondition::Absent)],
    };

    assert_eq!(target.evaluate(None), EvaluationResult::Success);
}

#[test]
fn evaluate_absent_fails_when_object_exists() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::Presence(PresenceCondition::Absent)],
    };
    let obj = make_object(json!({}));

    let result = target.evaluate(Some(&obj));
    assert!(
        matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitCondition::Presence(PresenceCondition::Absent)))
    );
}

#[test]
fn evaluate_status_condition_succeeds_when_true() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(StatusCondition::Type(
            "Ready".to_string(),
        ))],
    };
    let obj = make_object(json!({
        "conditions": [
            { "type": "Ready", "status": "True" }
        ]
    }));

    assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_status_condition_fails_when_false() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(StatusCondition::Type(
            "Ready".to_string(),
        ))],
    };
    let obj = make_object(json!({
        "conditions": [
            { "type": "Ready", "status": "False" }
        ]
    }));

    assert!(matches!(
        target.evaluate(Some(&obj)),
        EvaluationResult::Failure { .. }
    ));
}

#[test]
fn evaluate_status_condition_fails_when_missing() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(StatusCondition::Type(
            "Ready".to_string(),
        ))],
    };
    let obj = make_object(json!({}));

    assert!(matches!(
        target.evaluate(Some(&obj)),
        EvaluationResult::Failure { .. }
    ));
}

#[test]
fn evaluate_per_resource_status_condition_uses_gvk_mapping() {
    let pod_gvk = GroupVersionKind::gvk("", "v1", "Pod");
    let target = WaitTarget {
        gvk: pod_gvk.clone(),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(
            StatusCondition::PerResource(vec![PerResourceStatusCondition {
                resource_type: pod_gvk,
                required_value: "Ready".to_string(),
            }]),
        )],
    };
    let obj = make_object(json!({
        "conditions": [
            { "type": "Ready", "status": "True" }
        ]
    }));

    assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_per_resource_status_condition_fails_without_mapping() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(
            StatusCondition::PerResource(vec![PerResourceStatusCondition {
                resource_type: GroupVersionKind::gvk("", "v1", "Pod"),
                required_value: "Ready".to_string(),
            }]),
        )],
    };
    let obj = make_object(json!({
        "conditions": [
            { "type": "Ready", "status": "True" }
        ]
    }));

    assert!(matches!(
        target.evaluate(Some(&obj)),
        EvaluationResult::Failure { .. }
    ));
}

#[test]
fn evaluate_json_path_succeeds_on_truthy_result() {
    let path = JsonPath::try_from(".status.phase").unwrap();
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("", "v1", "Pod"),
        selectors: vec![],
        conditions: vec![WaitCondition::JsonPath(JsonPathCondition {
            expression: ".status.phase".to_string(),
            path,
        })],
    };
    let obj = make_object(json!({ "phase": "Running" }));

    assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_json_path_fails_on_empty_result() {
    let path = JsonPath::try_from(".status.missing").unwrap();
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("", "v1", "Pod"),
        selectors: vec![],
        conditions: vec![WaitCondition::JsonPath(JsonPathCondition {
            expression: ".status.missing".to_string(),
            path,
        })],
    };
    let obj = make_object(json!({ "phase": "Running" }));

    assert!(matches!(
        target.evaluate(Some(&obj)),
        EvaluationResult::Failure { .. }
    ));
}

#[test]
fn evaluate_json_path_fails_when_object_absent() {
    let path = JsonPath::try_from(".status.phase").unwrap();
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("", "v1", "Pod"),
        selectors: vec![],
        conditions: vec![WaitCondition::JsonPath(JsonPathCondition {
            expression: ".status.phase".to_string(),
            path,
        })],
    };

    assert!(matches!(
        target.evaluate(None),
        EvaluationResult::Failure { .. }
    ));
}

#[test]
fn watcher_classification_metadata_only_for_presence() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::Presence(PresenceCondition::Present)],
    };

    assert!(target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_status_condition() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitCondition::StatusCondition(StatusCondition::Type(
            "Ready".to_string(),
        ))],
    };

    assert!(!target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_json_path() {
    let path = JsonPath::try_from(".status.phase").unwrap();
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("", "v1", "Pod"),
        selectors: vec![],
        conditions: vec![WaitCondition::JsonPath(JsonPathCondition {
            expression: ".status.phase".to_string(),
            path,
        })],
    };

    assert!(!target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_mixed_conditions() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![
            WaitCondition::Presence(PresenceCondition::Present),
            WaitCondition::StatusCondition(StatusCondition::Type("Ready".to_string())),
        ],
    };

    assert!(!target.is_metadata_only());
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

    let result = model::from_crd(&wait.spec.objects.0[0]);
    assert!(matches!(
        result,
        Err(crate::plugins::manifest::wait::Error::InvalidJsonPath { .. })
    ));
}

#[test]
fn watcher_config_uses_first_name_only() {
    let selectors = vec![
        model::ObjectSelector::Name("first".to_string()),
        model::ObjectSelector::Name("second".to_string()),
    ];
    let config = build_watcher_config(&selectors);
    assert_eq!(
        config.field_selector,
        Some("metadata.name=first".to_string())
    );
    assert_eq!(config.label_selector, None);
}

#[test]
fn watcher_config_empty_in_label_selector_is_contradiction() {
    let req = LabelSelectorRequirement {
        key: "env".to_string(),
        operator: "In".to_string(),
        values: Some(vec![]),
    };
    let selectors = vec![model::ObjectSelector::LabelSelector(req)];
    let config = build_watcher_config(&selectors);
    assert_eq!(config.label_selector, Some("env,!env".to_string()));
}

#[test]
fn watcher_config_empty_not_in_label_selector_is_omitted() {
    let req = LabelSelectorRequirement {
        key: "env".to_string(),
        operator: "NotIn".to_string(),
        values: Some(vec![]),
    };
    let selectors = vec![model::ObjectSelector::LabelSelector(req)];
    let config = build_watcher_config(&selectors);
    assert_eq!(config.label_selector, None);
}

#[test]
fn watcher_config_label_selector_operators() {
    let selectors = vec![
        model::ObjectSelector::LabelSelector(LabelSelectorRequirement {
            key: "env".to_string(),
            operator: "In".to_string(),
            values: Some(vec!["prod".to_string(), "staging".to_string()]),
        }),
        model::ObjectSelector::LabelSelector(LabelSelectorRequirement {
            key: "tier".to_string(),
            operator: "NotIn".to_string(),
            values: Some(vec!["frontend".to_string()]),
        }),
        model::ObjectSelector::LabelSelector(LabelSelectorRequirement {
            key: "monitored".to_string(),
            operator: "Exists".to_string(),
            values: None,
        }),
        model::ObjectSelector::LabelSelector(LabelSelectorRequirement {
            key: "legacy".to_string(),
            operator: "DoesNotExist".to_string(),
            values: Some(vec![]),
        }),
    ];
    let config = build_watcher_config(&selectors);
    assert_eq!(
        config.label_selector,
        Some("env in (prod, staging),tier notin (frontend),monitored,!legacy".to_string())
    );
}

fn apply_event_with_annotations(
    annotations: Option<BTreeMap<String, String>>,
) -> kube::runtime::watcher::Event<DynamicObject> {
    let obj = DynamicObject {
        types: Some(kube::core::TypeMeta {
            api_version: "apps/v1".to_string(),
            kind: "Deployment".to_string(),
        }),
        metadata: ObjectMeta {
            annotations,
            ..ObjectMeta::default()
        },
        data: serde_json::Value::Object(serde_json::Map::default()),
    };
    kube::runtime::watcher::Event::Apply(obj)
}

#[test]
fn annotation_filter_passes_when_all_required_match() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    annotations.insert("apply.sync4k/hash".to_string(), "abc123".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [
        ("sync4k.io/managed-by", "apply4k"),
        ("apply.sync4k/hash", "abc123"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert!(event_matches_annotations(&event, &required));
}

#[test]
fn annotation_filter_filters_out_missing_annotation() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [
        ("sync4k.io/managed-by", "apply4k"),
        ("apply.sync4k/hash", "abc123"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert!(!event_matches_annotations(&event, &required));
}

#[test]
fn annotation_filter_filters_out_wrong_value() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    annotations.insert("apply.sync4k/hash".to_string(), "wrong".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [("apply.sync4k/hash", "abc123")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert!(!event_matches_annotations(&event, &required));
}
