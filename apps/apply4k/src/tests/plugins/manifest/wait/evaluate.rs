use crate::plugins::manifest::wait::model::{
  EvaluationResult, JsonPathCondition, PerResourceStatusCondition, PresenceCondition,
  StatusCondition, WaitConditionKind, WaitTarget,
};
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
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::Presence(PresenceCondition::Present)],
  );
  let obj = make_object(json!({}));

  assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_present_fails_when_object_absent() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::Presence(PresenceCondition::Present)],
  );

  let result = target.evaluate(None);
  assert!(
    matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitConditionKind::Presence(PresenceCondition::Present)))
  );
}

#[test]
fn evaluate_absent_succeeds_when_object_absent() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::Presence(PresenceCondition::Absent)],
  );

  assert_eq!(target.evaluate(None), EvaluationResult::Success);
}

#[test]
fn evaluate_absent_fails_when_object_exists() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::Presence(PresenceCondition::Absent)],
  );
  let obj = make_object(json!({}));

  let result = target.evaluate(Some(&obj));
  assert!(
    matches!(result, EvaluationResult::Failure { ref condition, .. } if matches!(condition, WaitConditionKind::Presence(PresenceCondition::Absent)))
  );
}

#[test]
fn evaluate_status_condition_succeeds_when_true() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
      "Ready".to_string(),
    ))],
  );
  let obj = make_object(json!({
      "conditions": [
          { "type": "Ready", "status": "True" }
      ]
  }));

  assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_status_condition_fails_when_false() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
      "Ready".to_string(),
    ))],
  );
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
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
      "Ready".to_string(),
    ))],
  );
  let obj = make_object(json!({}));

  assert!(matches!(
    target.evaluate(Some(&obj)),
    EvaluationResult::Failure { .. }
  ));
}

#[test]
fn evaluate_per_resource_status_condition_uses_gvk_mapping() {
  let pod_gvk = GroupVersionKind::gvk("", "v1", "Pod");
  let target = WaitTarget::new(
    pod_gvk.clone(),
    vec![],
    vec![WaitConditionKind::StatusCondition(
      StatusCondition::PerResource(vec![PerResourceStatusCondition {
        resource_type: pod_gvk,
        required_value: "Ready".to_string(),
      }]),
    )],
  );
  let obj = make_object(json!({
      "conditions": [
          { "type": "Ready", "status": "True" }
      ]
  }));

  assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_per_resource_status_condition_fails_without_mapping() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("apps", "v1", "Deployment"),
    vec![],
    vec![WaitConditionKind::StatusCondition(
      StatusCondition::PerResource(vec![PerResourceStatusCondition {
        resource_type: GroupVersionKind::gvk("", "v1", "Pod"),
        required_value: "Ready".to_string(),
      }]),
    )],
  );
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
  let target = WaitTarget::new(
    GroupVersionKind::gvk("", "v1", "Pod"),
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new(".status.phase").expect("valid expression"),
    )],
  );
  let obj = make_object(json!({ "phase": "Running" }));

  assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}

#[test]
fn evaluate_json_path_fails_on_empty_result() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("", "v1", "Pod"),
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new(".status.missing").expect("valid expression"),
    )],
  );
  let obj = make_object(json!({ "phase": "Running" }));

  assert!(matches!(
    target.evaluate(Some(&obj)),
    EvaluationResult::Failure { .. }
  ));
}

#[test]
fn evaluate_json_path_fails_when_object_absent() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("", "v1", "Pod"),
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new(".status.phase").expect("valid expression"),
    )],
  );

  assert!(matches!(
    target.evaluate(None),
    EvaluationResult::Failure { .. }
  ));
}

#[test]
fn evaluate_json_path_leading_dot_matches_dollar_form() {
  let gvk = GroupVersionKind::gvk("", "v1", "Pod");
  let leading_dot = WaitTarget::new(
    gvk.clone(),
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new(".status.phase").expect("valid expression"),
    )],
  );
  let dollar_prefixed = WaitTarget::new(
    gvk,
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new("$.status.phase").expect("valid expression"),
    )],
  );
  let present = make_object(json!({ "phase": "Running" }));
  let missing = make_object(json!({}));

  assert_eq!(
    leading_dot.evaluate(Some(&present)),
    EvaluationResult::Success
  );
  assert_eq!(
    dollar_prefixed.evaluate(Some(&present)),
    EvaluationResult::Success
  );
  assert!(matches!(
    leading_dot.evaluate(Some(&missing)),
    EvaluationResult::Failure { .. }
  ));
  assert!(matches!(
    dollar_prefixed.evaluate(Some(&missing)),
    EvaluationResult::Failure { .. }
  ));
}

#[test]
fn try_new_rejects_empty_expression() {
  assert!(JsonPathCondition::try_new("").is_err());
  assert!(JsonPathCondition::try_new("   ").is_err());
}

#[test]
fn try_new_trims_surrounding_whitespace() {
  let target = WaitTarget::new(
    GroupVersionKind::gvk("", "v1", "Pod"),
    vec![],
    vec![WaitConditionKind::JsonPath(
      JsonPathCondition::try_new("  .status.phase  ").expect("trimmed expression"),
    )],
  );
  let obj = make_object(json!({ "phase": "Running" }));

  assert_eq!(target.evaluate(Some(&obj)), EvaluationResult::Success);
}
