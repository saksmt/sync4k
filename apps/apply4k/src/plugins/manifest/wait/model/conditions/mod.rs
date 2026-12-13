use crate::plugins::manifest::wait::crd;
use jsonpath_rust::JsonPath;
use kube::api::{DynamicObject, GroupVersionKind};
use snafu::ResultExt;

pub mod json_path;
pub mod presence;
pub mod status;

pub use json_path::JsonPathCondition;
pub use presence::PresenceCondition;
#[cfg(test)]
pub use status::PerResourceStatusCondition;
pub use status::StatusCondition;

/// A condition that can be evaluated against an object's state.
pub trait WaitCondition: std::fmt::Debug + Send + Sync {
  /// Evaluate the condition against the provided object state.
  fn evaluate(
    &self,
    object: Option<&DynamicObject>,
    target_gvk: &GroupVersionKind,
  ) -> EvaluationResult;
}

/// A single resolved condition that must be satisfied by a selected object.
#[derive(Debug, Clone, PartialEq)]
pub enum WaitConditionKind {
  Presence(PresenceCondition),
  StatusCondition(StatusCondition),
  JsonPath(JsonPathCondition),
}

impl WaitCondition for WaitConditionKind {
  fn evaluate(
    &self,
    object: Option<&DynamicObject>,
    target_gvk: &GroupVersionKind,
  ) -> EvaluationResult {
    match self {
      Self::Presence(condition) => condition.evaluate(object, target_gvk),
      Self::StatusCondition(condition) => condition.evaluate(object, target_gvk),
      Self::JsonPath(condition) => condition.evaluate(object, target_gvk),
    }
  }
}

/// The outcome of evaluating a set of wait conditions against one object.
#[derive(Debug, Clone, PartialEq)]
pub enum EvaluationResult {
  Success,
  Failure {
    condition: WaitConditionKind,
    reason: String,
  },
}

impl TryFrom<&crd::WaitTarget> for WaitConditionKind {
  type Error = crate::plugins::manifest::wait::Error;

  fn try_from(condition: &crd::WaitTarget) -> Result<Self, Self::Error> {
    Ok(match condition {
      crd::WaitTarget::Presence(state) => Self::Presence(match state {
        crd::ResourceState::Present => PresenceCondition::Present,
        crd::ResourceState::Absent => PresenceCondition::Absent,
      }),
      crd::WaitTarget::StatusCondition(spec) => Self::StatusCondition(StatusCondition::from(spec)),
      crd::WaitTarget::JsonPath(spec) => Self::JsonPath(JsonPathCondition {
        expression: spec.expression.clone(),
        path: JsonPath::try_from(spec.expression.as_str()).context(
          crate::plugins::manifest::wait::error::InvalidJsonPath {
            expression: spec.expression.clone(),
          },
        )?,
      }),
    })
  }
}

impl WaitConditionKind {
  /// Resolve a manifest's `waitFor` entries into concrete conditions,
  /// defaulting to presence when none are specified.
  pub(crate) fn from_manifest(
    conditions: &[crd::WaitTarget],
  ) -> Result<Vec<Self>, crate::plugins::manifest::wait::Error> {
    let mut result: Vec<Self> = conditions
      .iter()
      .map(Self::try_from)
      .collect::<Result<Vec<_>, _>>()?;

    // Default to presence: present when no conditions are specified.
    if result.is_empty() {
      result.push(Self::Presence(PresenceCondition::Present));
    }

    Ok(result)
  }
}
