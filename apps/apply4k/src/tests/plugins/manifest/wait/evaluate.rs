use crate::plugins::manifest::wait::model::{
    EvaluationResult, JsonPathCondition, PerResourceStatusCondition, PresenceCondition,
    StatusCondition, WaitConditionKind, WaitTarget,
};
use jsonpath_rust::JsonPath;
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::json;

fn make_object(status: serde_json::Value) -> DynamicObject {
    let mut obj = DynamicObject {
        types: Some(kube::core::TypeMeta {
            api_version: "apps/v1".to_string(),
            kind: "Deployment".to_string(),
        }),
        metadata: k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta::default(),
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
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
    };
    let obj = make_object(json!({}));

    assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_present_fails_when_object_absent() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
    };

    let result = target.evaluate(None);
    assert!(
        matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitConditionKind::Presence(PresenceCondition::Present)))
    );
}

#[test]
fn evaluate_absent_succeeds_when_object_absent() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Absent)],
    };

    assert_eq!(target.evaluate(None), EvaluationResult::Success);
}

#[test]
fn evaluate_absent_fails_when_object_exists() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Absent)],
    };
    let obj = make_object(json!({}));

    let result = target.evaluate(Some(&obj));
    assert!(
        matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitConditionKind::Presence(PresenceCondition::Absent)))
    );
}

#[test]
fn evaluate_status_condition_succeeds_when_true() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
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
        conditions: vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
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
        conditions: vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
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
        conditions: vec![WaitConditionKind::StatusCondition(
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
        conditions: vec![WaitConditionKind::StatusCondition(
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
        conditions: vec![WaitConditionKind::JsonPath(JsonPathCondition {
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
        conditions: vec![WaitConditionKind::JsonPath(JsonPathCondition {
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
        conditions: vec![WaitConditionKind::JsonPath(JsonPathCondition {
            expression: ".status.phase".to_string(),
            path,
        })],
    };

    assert!(matches!(
        target.evaluate(None),
        EvaluationResult::Failure { .. }
    ));
}
