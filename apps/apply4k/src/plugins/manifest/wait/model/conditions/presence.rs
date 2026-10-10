use crate::plugins::manifest::wait::model::conditions::{
    EvaluationResult, WaitCondition, WaitConditionKind,
};
use kube::api::{DynamicObject, GroupVersionKind};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PresenceCondition {
    Present,
    Absent,
}

impl WaitCondition for PresenceCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        _target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        match self {
            PresenceCondition::Present => {
                if object.is_some() {
                    EvaluationResult::Success
                } else {
                    EvaluationResult::Failure {
                        condition: WaitConditionKind::Presence(self.clone()),
                        reason: "object is absent".to_string(),
                    }
                }
            }
            PresenceCondition::Absent => {
                if object.is_none() {
                    EvaluationResult::Success
                } else {
                    EvaluationResult::Failure {
                        condition: WaitConditionKind::Presence(self.clone()),
                        reason: "object is present".to_string(),
                    }
                }
            }
        }
    }
}
