use crate::plugins::manifest::wait::model::conditions::{
    EvaluationResult, WaitCondition, WaitConditionKind,
};
use jsonpath_rust::JsonPath;
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JsonPathCondition {
    pub expression: String,
    pub path: JsonPath<Value>,
}

impl WaitCondition for JsonPathCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        _target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        let Some(object) = object else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::JsonPath(self.clone()),
                reason: "object is absent".to_string(),
            };
        };

        let value = match serde_json::to_value(object) {
            Ok(value) => value,
            Err(source) => {
                return EvaluationResult::Failure {
                    condition: WaitConditionKind::JsonPath(self.clone()),
                    reason: format!("failed to serialize object: {source}"),
                };
            }
        };

        let result = self.path.find(&value);
        if json_path_result_is_truthy(&result) {
            EvaluationResult::Success
        } else {
            EvaluationResult::Failure {
                condition: WaitConditionKind::JsonPath(self.clone()),
                reason: format!(
                    "JSONPath expression {} returned empty or falsy result",
                    self.expression
                ),
            }
        }
    }
}

fn json_path_result_is_truthy(value: &Value) -> bool {
    match value {
        Value::Array(results) => !results.is_empty(),
        Value::Null | Value::Bool(false) => false,
        _ => true,
    }
}
