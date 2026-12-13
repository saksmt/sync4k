use crate::plugins::manifest::wait::model::conditions::{
  EvaluationResult, WaitCondition, WaitConditionKind,
};
use jsonpath_rust::parser::errors::JsonPathError;
use jsonpath_rust::parser::model::JpQuery;
use jsonpath_rust::parser::parse_json_path;
use jsonpath_rust::query::{Queried, QueryRef, js_path_process};
use kube::api::{DynamicObject, GroupVersionKind};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct JsonPathCondition {
  pub expression: String,
  pub query: JpQuery,
}

impl JsonPathCondition {
  /// Parses `expression` once, normalising a missing `$` root (as in
  /// `.status.phase`) to the `$`-rooted form the RFC 9535 grammar requires.
  ///
  /// # Errors
  ///
  /// Returns an error when the expression is empty or whitespace-only, or
  /// when it does not parse.
  pub fn try_new(expression: &str) -> Result<Self, JsonPathError> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
      return Err(JsonPathError::InvalidJsonPath(
        "JSONPath expression is empty".to_string(),
      ));
    }

    let normalized = if trimmed.starts_with('$') {
      trimmed.to_string()
    } else {
      format!("${trimmed}")
    };

    Ok(Self {
      expression: expression.to_string(),
      query: parse_json_path(&normalized)?,
    })
  }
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

    let result = js_path_process(&self.query, &value);
    if query_result_is_truthy(result) {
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

/// Classifies a query outcome the way the removed `find()` result was
/// classified: any match (including a computed value) is truthy, an empty
/// result set is falsy.
///
/// `js_path_process` maps the query state onto references: a single match,
/// a non-empty match set and a no-match set all come back as `Ok`. A
/// computed top-level value carries no reference, so it comes back as `Err`;
/// the old `find()` reported it as a non-empty result and it stays truthy.
/// Nothing else can produce an error here because the query was parsed once
/// when the condition was built.
fn query_result_is_truthy(result: Queried<Vec<QueryRef<'_, Value>>>) -> bool {
  result.map_or(true, |matches| !matches.is_empty())
}
