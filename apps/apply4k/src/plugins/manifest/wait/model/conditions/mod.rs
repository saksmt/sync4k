use crate::plugins::manifest::wait::crd;
use jsonpath_rust::JsonPath;
use kube::api::{DynamicObject, GroupVersionKind};
use snafu::ResultExt;

pub(crate) mod json_path;
pub(crate) mod presence;
pub(crate) mod status;

pub(crate) use json_path::JsonPathCondition;
pub(crate) use presence::PresenceCondition;
pub(crate) use status::{PerResourceStatusCondition, StatusCondition};

/// A condition that can be evaluated against an object's state.
pub(crate) trait WaitCondition: std::fmt::Debug + Send + Sync {
    /// Evaluate the condition against the provided object state.
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        target_gvk: &GroupVersionKind,
    ) -> EvaluationResult;
}

/// A single resolved condition that must be satisfied by a selected object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WaitConditionKind {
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
            WaitConditionKind::Presence(condition) => condition.evaluate(object, target_gvk),
            WaitConditionKind::StatusCondition(condition) => condition.evaluate(object, target_gvk),
            WaitConditionKind::JsonPath(condition) => condition.evaluate(object, target_gvk),
        }
    }
}

/// The outcome of evaluating a set of wait conditions against one object.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub(crate) enum EvaluationResult {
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
            crd::WaitTarget::Presence(state) => WaitConditionKind::Presence(match state {
                crd::ResourceState::Present => PresenceCondition::Present,
                crd::ResourceState::Absent => PresenceCondition::Absent,
            }),
            crd::WaitTarget::StatusCondition(spec) => {
                WaitConditionKind::StatusCondition(StatusCondition::from(spec))
            }
            crd::WaitTarget::JsonPath(spec) => WaitConditionKind::JsonPath(JsonPathCondition {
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
