use crate::plugins::manifest::wait::driver::{
    build_group_watcher_config, convert_label_selector_requirement,
};
use crate::plugins::manifest::wait::model::{
    JsonPathCondition, PresenceCondition, StatusCondition, WaitConditionKind, WaitTarget,
};
use jsonpath_rust::JsonPath;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelectorRequirement, ObjectMeta};
use kube::api::{DynamicObject, GroupVersionKind};
use std::collections::{BTreeMap, HashMap};

fn build_watcher_config(
    selectors: &[crate::plugins::manifest::wait::model::ObjectSelector],
) -> kube::runtime::watcher::Config {
    let mut config = kube::runtime::watcher::Config::default();
    let mut label_parts = Vec::new();
    let mut field_parts = Vec::new();
    let mut name_added = false;

    for selector in selectors {
        match selector {
            crate::plugins::manifest::wait::model::ObjectSelector::Name(name) => {
                // Kubernetes field selectors do not support duplicate
                // `metadata.name` fields. Only the first name is used.
                if !name_added {
                    field_parts.push(format!("metadata.name={name}"));
                    name_added = true;
                }
            }
            crate::plugins::manifest::wait::model::ObjectSelector::Namespace(_) => {
                // Namespace scope is handled when building the API, not via
                // field selectors.
            }
            crate::plugins::manifest::wait::model::ObjectSelector::Labels(labels) => {
                let part = labels
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join(",");
                if !part.is_empty() {
                    label_parts.push(part);
                }
            }
            crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(req) => {
                if let Some(part) = convert_label_selector_requirement(req) {
                    label_parts.push(part);
                }
            }
            crate::plugins::manifest::wait::model::ObjectSelector::Annotations(_) => {
                // Annotations cannot be expressed as server-side label or field
                // selectors. They are filtered client-side in `watch_target`.
            }
        }
    }

    if !label_parts.is_empty() {
        config = config.labels(&label_parts.join(","));
    }
    if !field_parts.is_empty() {
        config = config.fields(&field_parts.join(","));
    }

    config
}

fn event_matches_annotations(
    event: &kube::runtime::watcher::Event<DynamicObject>,
    required_annotations: &HashMap<String, String>,
) -> bool {
    if required_annotations.is_empty() {
        return true;
    }

    let metadata = match event {
        kube::runtime::watcher::Event::Apply(obj)
        | kube::runtime::watcher::Event::Delete(obj)
        | kube::runtime::watcher::Event::InitApply(obj) => &obj.metadata,
        // `Init` and `InitDone` carry no object data, so annotation filters
        // cannot be evaluated. Passing them through lets the watcher finish
        // its initial listing and report readiness; object-level filtering is
        // applied to every `Apply`/`Delete`/`InitApply` event that follows.
        kube::runtime::watcher::Event::Init | kube::runtime::watcher::Event::InitDone => {
            return true;
        }
    };

    annotations_match(&metadata.annotations, required_annotations)
}

fn annotations_match(
    actual: &Option<BTreeMap<String, String>>,
    required: &HashMap<String, String>,
) -> bool {
    let Some(actual) = actual else {
        return required.is_empty();
    };
    required
        .iter()
        .all(|(key, value)| actual.get(key).map(String::as_str) == Some(value.as_str()))
}

#[test]
fn watcher_classification_metadata_only_for_presence() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
    };

    assert!(target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_status_condition() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::StatusCondition(StatusCondition::Type(
            "Ready".to_string(),
        ))],
    };

    assert!(!target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_json_path() {
    let path = JsonPath::try_from(".status.phase").unwrap();
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("", "v1", "Pod"),
        selectors: vec![],
        conditions: vec![WaitConditionKind::JsonPath(JsonPathCondition {
            expression: ".status.phase".to_string(),
            path,
        })],
    };

    assert!(!target.is_metadata_only());
}

#[test]
fn watcher_classification_full_object_for_mixed_conditions() {
    let target = WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![],
        conditions: vec![
            WaitConditionKind::Presence(PresenceCondition::Present),
            WaitConditionKind::StatusCondition(StatusCondition::Type("Ready".to_string())),
        ],
    };

    assert!(!target.is_metadata_only());
}

#[test]
fn watcher_config_uses_first_name_only() {
    let selectors = vec![
        crate::plugins::manifest::wait::model::ObjectSelector::Name("first".to_string()),
        crate::plugins::manifest::wait::model::ObjectSelector::Name("second".to_string()),
    ];
    let config = build_watcher_config(&selectors);
    assert_eq!(
        config.field_selector,
        Some("metadata.name=first".to_string())
    );
    assert_eq!(config.label_selector, None);
}

#[test]
fn watcher_config_empty_in_label_selector_is_contradiction() {
    let req = LabelSelectorRequirement {
        key: "env".to_string(),
        operator: "In".to_string(),
        values: Some(vec![]),
    };
    let selectors = vec![crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(req)];
    let config = build_watcher_config(&selectors);
    assert_eq!(config.label_selector, Some("env,!env".to_string()));
}

#[test]
fn watcher_config_empty_not_in_label_selector_is_omitted() {
    let req = LabelSelectorRequirement {
        key: "env".to_string(),
        operator: "NotIn".to_string(),
        values: Some(vec![]),
    };
    let selectors = vec![crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(req)];
    let config = build_watcher_config(&selectors);
    assert_eq!(config.label_selector, None);
}

#[test]
fn watcher_config_label_selector_operators() {
    let selectors = vec![
        crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(
            LabelSelectorRequirement {
                key: "env".to_string(),
                operator: "In".to_string(),
                values: Some(vec!["prod".to_string(), "staging".to_string()]),
            },
        ),
        crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(
            LabelSelectorRequirement {
                key: "tier".to_string(),
                operator: "NotIn".to_string(),
                values: Some(vec!["frontend".to_string()]),
            },
        ),
        crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(
            LabelSelectorRequirement {
                key: "monitored".to_string(),
                operator: "Exists".to_string(),
                values: None,
            },
        ),
        crate::plugins::manifest::wait::model::ObjectSelector::LabelSelector(
            LabelSelectorRequirement {
                key: "legacy".to_string(),
                operator: "DoesNotExist".to_string(),
                values: Some(vec![]),
            },
        ),
    ];
    let config = build_watcher_config(&selectors);
    assert_eq!(
        config.label_selector,
        Some("env in (prod, staging),tier notin (frontend),monitored,!legacy".to_string())
    );
}

fn apply_event_with_annotations(
    annotations: Option<BTreeMap<String, String>>,
) -> kube::runtime::watcher::Event<DynamicObject> {
    let obj = DynamicObject {
        types: Some(kube::core::TypeMeta {
            api_version: "apps/v1".to_string(),
            kind: "Deployment".to_string(),
        }),
        metadata: ObjectMeta {
            annotations,
            ..ObjectMeta::default()
        },
        data: serde_json::Value::Object(serde_json::Map::default()),
    };
    kube::runtime::watcher::Event::Apply(obj)
}

#[test]
fn annotation_filter_passes_when_all_required_match() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    annotations.insert("apply.sync4k/hash".to_string(), "abc123".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [
        ("sync4k.io/managed-by", "apply4k"),
        ("apply.sync4k/hash", "abc123"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert!(event_matches_annotations(&event, &required));
}

#[test]
fn annotation_filter_filters_out_missing_annotation() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [
        ("sync4k.io/managed-by", "apply4k"),
        ("apply.sync4k/hash", "abc123"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert!(!event_matches_annotations(&event, &required));
}

#[test]
fn annotation_filter_filters_out_wrong_value() {
    let mut annotations = BTreeMap::new();
    annotations.insert("sync4k.io/managed-by".to_string(), "apply4k".to_string());
    annotations.insert("apply.sync4k/hash".to_string(), "wrong".to_string());
    let event = apply_event_with_annotations(Some(annotations));
    let required: HashMap<String, String> = [("apply.sync4k/hash", "abc123")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert!(!event_matches_annotations(&event, &required));
}

#[test]
fn group_watcher_config_single_name_emits_equality_field_selector() {
    let targets = vec![WaitTarget {
        gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
        selectors: vec![crate::plugins::manifest::wait::model::ObjectSelector::Name(
            "my-deploy".to_string(),
        )],
        conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
    }];
    let config = build_group_watcher_config(&targets);
    assert_eq!(
        config.field_selector,
        Some("metadata.name=my-deploy".to_string())
    );
    assert_eq!(config.label_selector, None);
}

#[test]
fn group_watcher_config_multiple_names_omits_field_selector() {
    let targets = vec![
        WaitTarget {
            gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
            selectors: vec![crate::plugins::manifest::wait::model::ObjectSelector::Name(
                "deploy-a".to_string(),
            )],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
        WaitTarget {
            gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
            selectors: vec![crate::plugins::manifest::wait::model::ObjectSelector::Name(
                "deploy-b".to_string(),
            )],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
    ];
    let config = build_group_watcher_config(&targets);
    assert_eq!(config.field_selector, None);
    assert_eq!(config.label_selector, None);
}

#[test]
fn group_watcher_config_mixed_name_and_unnamed_omits_field_selector() {
    let targets = vec![
        WaitTarget {
            gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
            selectors: vec![crate::plugins::manifest::wait::model::ObjectSelector::Name(
                "deploy-a".to_string(),
            )],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
        WaitTarget {
            gvk: GroupVersionKind::gvk("apps", "v1", "Deployment"),
            selectors: vec![
                crate::plugins::manifest::wait::model::ObjectSelector::Labels(HashMap::from([(
                    "app".to_string(),
                    "my-app".to_string(),
                )])),
            ],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
    ];
    let config = build_group_watcher_config(&targets);
    assert_eq!(config.field_selector, None);
    assert_eq!(config.label_selector, Some("app=my-app".to_string()));
}
