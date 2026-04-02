use std::collections::HashMap;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use crate::util::timeout::Timeout;
use kube::CustomResourceExt;

pub fn gvk() -> &'static kube::api::GroupVersionKind {
    &GVK
}
static GVK: std::sync::LazyLock<kube::api::GroupVersionKind> = std::sync::LazyLock::new(|| kube::api::GroupVersionKind {
    group: Wait::api_resource().group,
    version: Wait::api_resource().version,
    kind: Wait::api_resource().kind,
});

#[derive(CustomResource, Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[kube(group = "client.sync4k", version = "v1", kind = "Wait")]
#[serde(rename_all = "camelCase")]
pub struct WaitSpec {
    pub timeout: Timeout,
    pub objects: Vec<WaitObjectSpec>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WaitObjectSpec {
    #[serde(rename_all = "camelCase")]
    ByGVK {
        of_type: GVK,
        r#with: Vec<ObjectFilter>,
        #[serde(alias = "wait")]
        to: Vec<StateMatcherSpec>
    },
    #[serde(rename_all = "camelCase")]
    ByReference {
        from: WaitObjectRefSpec,
        #[serde(alias = "wait")]
        to: Vec<StateMatcherSpec>
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[serde(untagged)]
pub enum StateMatcherSpec {
    State {
        #[serde(alias="be")]
        state: ResourceState
    },
    /// Await status.conditions to have an entry with type matching specified one
    StatusCondition {
        #[serde(alias="become")]
        condition: StatusConditionSpec
    },
    JSONPath {
        #[serde(alias="match")]
        match_json_path: String
    }
}
#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[serde(untagged)]
pub enum StatusConditionSpec {
    Simple(String),
    Filtered(Vec<ByGVKStatusConditionSpec>)
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ByGVKStatusConditionSpec {
    r#for: GVK,
    #[serde(alias = "a")]
    value: String
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GVK {
    api_version: Option<String>,
    kind: String
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
enum ResourceState {
    Present, Absent
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[serde(untagged)]
pub enum WaitObjectRefSpec {
    Ref(Ref),
    Configured {
        pkg: Ref,
        r#match: Option<WaitObjectMatchRefSpec>,
        /// only wait for objects in specified path if they match this filters
        manifest_filters: Option<Vec<ObjectFilter>>,
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("minProperties" = 1))]
pub struct WaitObjectMatchRefSpec {
    /// default generated hash annotation, unless overridden in plugin config
    annotations: Option<Vec<String>>,
    /// default [], unless overridden in plugin config
    labels: Option<Vec<String>>,
    /// default true, unless overridden in plugin config
    name: Option<bool>,
    /// default true, unless overridden in plugin config
    namespace: Option<bool>,
    /// additional filters to apply when waiting
    and: Option<Vec<ObjectFilter>>
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(untagged)]
#[serde(rename_all = "camelCase")]
pub enum ObjectFilter {
    #[serde(rename_all = "camelCase")]
    Labels {
        labels: HashMap<String, String>
    },
    #[serde(rename_all = "camelCase")]
    LabelsMatching {
        labels_matching: LabelSelectorRequirement
    },
    #[serde(rename_all = "camelCase")]
    Annotations {
        annotations: HashMap<String, String>
    },
    #[serde(rename_all = "camelCase")]
    GVK {
        api_version: String,
        kind: String
    },
    #[serde(rename_all = "camelCase")]
    Kind {
        kind: String,
    },
    #[serde(rename_all = "camelCase")]
    ApiVersion {
        api_version: String,
    },
    #[serde(rename_all = "camelCase")]
    SingleObject {
        api_version: String,
        kind: String,
        name: String
    },
    #[serde(rename_all = "camelCase")]
    SingleNamespacesObject {
        api_version: String,
        kind: String,
        name: String,
        namespace: String
    },
    Namespace {
        namespace: String
    }
}

/// Reference to a file or package relative to the current file being applied
/// Absolute paths are not allowed
#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
pub struct Ref(String);


