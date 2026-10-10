use crate::plugins::manifest::wait::crd;
use crate::plugins::manifest::wait::model::conditions::{
    EvaluationResult, WaitCondition, WaitConditionKind,
};
use kube::api::{DynamicObject, GroupVersionKind};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StatusCondition {
    Type(String),
    PerResource(Vec<PerResourceStatusCondition>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PerResourceStatusCondition {
    pub resource_type: GroupVersionKind,
    pub required_value: String,
}

impl WaitCondition for StatusCondition {
    fn evaluate(
        &self,
        object: Option<&DynamicObject>,
        target_gvk: &GroupVersionKind,
    ) -> EvaluationResult {
        let Some(object) = object else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: "object is absent".to_string(),
            };
        };

        let conditions = object
            .data
            .get("status")
            .and_then(|status| status.get("conditions"))
            .and_then(|conditions| conditions.as_array());

        let Some(conditions) = conditions else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: "status.conditions not found".to_string(),
            };
        };

        let required_type = match self {
            StatusCondition::Type(condition_type) => Some(condition_type.as_str()),
            StatusCondition::PerResource(mapping) => mapping
                .iter()
                .find(|entry| &entry.resource_type == target_gvk)
                .map(|entry| entry.required_value.as_str()),
        };

        let Some(required_type) = required_type else {
            return EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: format!(
                    "no condition type mapped for GVK {}/{}",
                    target_gvk.group, target_gvk.kind
                ),
            };
        };

        let found = conditions.iter().any(|condition_value| {
            condition_value.get("type").and_then(|t| t.as_str()) == Some(required_type)
                && condition_value.get("status").and_then(|s| s.as_str()) == Some("True")
        });

        if found {
            EvaluationResult::Success
        } else {
            EvaluationResult::Failure {
                condition: WaitConditionKind::StatusCondition(self.clone()),
                reason: format!("condition {required_type} is not True"),
            }
        }
    }
}

impl From<&crd::StatusConditionSpec> for StatusCondition {
    fn from(spec: &crd::StatusConditionSpec) -> Self {
        match spec {
            crd::StatusConditionSpec::Type(condition_type) => {
                StatusCondition::Type(condition_type.clone())
            }
            crd::StatusConditionSpec::PerResource { per_resource } => StatusCondition::PerResource(
                per_resource
                    .iter()
                    .map(|entry| PerResourceStatusCondition {
                        resource_type: entry.resource_type.clone(),
                        required_value: entry.required_value.clone(),
                    })
                    .collect(),
            ),
        }
    }
}
