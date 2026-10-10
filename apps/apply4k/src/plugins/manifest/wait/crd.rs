use crate::package_path::RelativePath;
use crate::util::timeout::Timeout;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelectorRequirement;
use kube::CustomResource;
use kube::CustomResourceExt;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;

#[allow(dead_code)]
pub fn gvk() -> &'static kube::api::GroupVersionKind {
    &GVK
}
#[allow(dead_code)]
static GVK: std::sync::LazyLock<kube::api::GroupVersionKind> =
    std::sync::LazyLock::new(|| kube::api::GroupVersionKind {
        group: Wait::api_resource().group,
        version: Wait::api_resource().version,
        kind: Wait::api_resource().kind,
    });

#[derive(CustomResource, Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[kube(group = "client.sync4k", version = "v1", kind = "Wait")]
#[serde(rename_all = "camelCase")]
pub struct WaitSpec {
    #[serde(deserialize_with = "deserialize_timeout")]
    pub timeout: Timeout,
    pub objects: WaitObjects,
}

fn deserialize_timeout<'de, D>(deserializer: D) -> Result<Timeout, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    Timeout::try_from(s.as_str()).map_err(serde::de::Error::custom)
}

/// Wrapper around `Vec<WaitObjectSpec>` so that externally-tagged enum variants
/// are serialized as YAML singleton maps (`resource: ...`, `packageReference: ...`).
#[derive(Clone, Debug, Default, JsonSchema)]
#[schemars(transparent)]
pub struct WaitObjects(pub Vec<WaitObjectSpec>);

impl Serialize for WaitObjects {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_yaml::with::singleton_map_recursive::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for WaitObjects {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde_yaml::with::singleton_map_recursive::deserialize(deserializer).map(WaitObjects)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WaitObjectSpec {
    Resource(WaitResource),
    PackageReference(WaitPackageReference),
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitResource {
    #[serde(deserialize_with = "deserialize_gvk")]
    #[schemars(schema_with = "gvk_schema")]
    pub api_resource: kube::core::gvk::GroupVersionKind,
    pub selectors: Vec<ObjectSelector>,
    pub wait_for: Vec<WaitTarget>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitPackageReference {
    pub source: WaitObjectRefSpec,
    pub wait_for: Vec<WaitTarget>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WaitTarget {
    Presence(ResourceState),
    /// Await status.conditions to have an entry with type matching specified one
    StatusCondition(StatusConditionSpec),
    JsonPath(JsonPathSpec),
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase")]
#[serde(untagged)]
pub enum StatusConditionSpec {
    Type(String),
    PerResource {
        per_resource: Vec<PerResourceStatusConditionSpec>,
    },
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PerResourceStatusConditionSpec {
    #[serde(deserialize_with = "deserialize_gvk")]
    #[schemars(schema_with = "gvk_schema")]
    pub resource_type: kube::core::gvk::GroupVersionKind,
    pub required_value: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JsonPathSpec {
    pub expression: String,
}

/// Private helper for deserializing the YAML `apiVersion` + `kind` form into
/// `kube::core::gvk::GroupVersionKind`.
#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Gvk {
    #[serde(default)]
    api_version: Option<String>,
    kind: String,
}

fn deserialize_gvk<'de, D>(deserializer: D) -> Result<kube::core::gvk::GroupVersionKind, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let gvk = Gvk::deserialize(deserializer)?;
    Ok(to_kube_gvk(&gvk))
}

fn to_kube_gvk(gvk: &Gvk) -> kube::core::gvk::GroupVersionKind {
    let (group, version) = gvk.api_version.as_deref().map_or_else(
        || (String::new(), "v1".to_string()),
        |api_version| {
            let mut parts = api_version.splitn(2, '/');
            let first = parts.next().unwrap_or("");
            match parts.next() {
                Some(version) => (first.to_string(), version.to_string()),
                None => (String::new(), first.to_string()),
            }
        },
    );

    kube::core::gvk::GroupVersionKind::gvk(&group, &version, &gvk.kind)
}

fn gvk_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "required": ["kind"],
        "properties": {
            "apiVersion": { "type": "string" },
            "kind": { "type": "string" }
        }
    })
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(rename_all = "lowercase")]
pub enum ResourceState {
    Present,
    Absent,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase")]
#[serde(untagged)]
pub enum WaitObjectRefSpec {
    Manifest(RelativePath),
    Configured {
        package: RelativePath,
        match_by: Option<WaitObjectMatchRefSpec>,
        /// only wait for objects in specified path if they match these filters
        manifest_filters: Option<Vec<ObjectSelector>>,
    },
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("minProperties" = 1))]
pub struct WaitObjectMatchRefSpec {
    /// default generated hash annotation, unless overridden in plugin config
    pub annotations: Option<Vec<String>>,
    /// default [], unless overridden in plugin config
    pub labels: Option<Vec<String>>,
    /// default true, unless overridden in plugin config
    pub match_name: Option<bool>,
    /// default true, unless overridden in plugin config
    pub match_namespace: Option<bool>,
    /// additional filters to apply when waiting
    pub additional_filters: Option<Vec<ObjectSelector>>,
}

#[derive(Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[serde(untagged)]
#[serde(rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase")]
pub enum ObjectSelector {
    ByNamespacedName {
        api_version: String,
        kind: String,
        name: String,
        namespace: String,
    },
    ByName {
        api_version: String,
        kind: String,
        name: String,
    },
    GroupVersionKind {
        api_version: String,
        kind: String,
    },
    Kind {
        kind: String,
    },
    ApiVersion {
        api_version: String,
    },
    Labels {
        labels: HashMap<String, String>,
    },
    LabelSelector {
        label_selector: LabelSelectorRequirement,
    },
    Annotations {
        annotations: HashMap<String, String>,
    },
    InNamespace {
        namespace: String,
    },
}
