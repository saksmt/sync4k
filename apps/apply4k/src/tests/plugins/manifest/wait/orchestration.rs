use crate::history::History;
use crate::package_path::ResolvedPath;
use crate::plugins::manifest::ManifestPlugin;
use crate::plugins::manifest::wait::model::{
    ObjectSelector, PresenceCondition, WaitConditionKind, WaitTarget,
};
use crate::plugins::manifest::wait::{Error, WaitPlugin};
use crate::tests::plugins::manifest::wait::{
    configmap_event, deployment_event, kube_object_from_wait, targets_from_wait,
};
use backtrace::Backtrace;
use kube::api::GroupVersionKind;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn orchestration_all_satisfied_immediately() {
    let targets = targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: immediate-wait
spec:
  timeout: 5s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    streams.insert(
        (gvk, Some("default".to_string())),
        vec![Ok(deployment_event("my-deploy", None))],
    );
    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_secs(5), targets).await;
    assert!(result.is_ok(), "unexpected error: {:?}", result.err());
}

#[tokio::test]
async fn orchestration_timeout_when_target_missing() {
    let targets = targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: missing-wait
spec:
  timeout: 50ms
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: present-deploy
            namespace: default
        waitFor:
          - presence: present
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: missing-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    streams.insert(
        (gvk, Some("default".to_string())),
        vec![Ok(deployment_event("present-deploy", None))],
    );
    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_millis(50), targets).await;
    match result {
        Err(Error::Timeout { pending, .. }) => {
            assert_eq!(pending.len(), 1);
            assert!(pending.iter().any(|p| {
                p.selectors
                    .iter()
                    .any(|s| matches!(s, ObjectSelector::Name(n) if n == "missing-deploy"))
            }));
        }
        other => panic!("expected Timeout error, got {other:?}"),
    }
}

#[tokio::test]
async fn orchestration_timeout_when_condition_unsatisfied() {
    let targets = targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: not-ready-wait
spec:
  timeout: 50ms
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
            namespace: default
        waitFor:
          - statusCondition: Ready
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    streams.insert(
        (gvk, Some("default".to_string())),
        vec![Ok(deployment_event("my-deploy", Some(false)))],
    );
    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_millis(50), targets).await;
    match result {
        Err(Error::Timeout { pending, .. }) => {
            assert_eq!(pending.len(), 1);
            assert!(
                pending[0]
                    .selectors
                    .iter()
                    .any(|s| matches!(s, ObjectSelector::Name(n) if n == "my-deploy"))
            );
        }
        other => panic!("expected Timeout error, got {other:?}"),
    }
}

#[tokio::test]
async fn orchestration_propagates_api_error() {
    let targets = targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: error-wait
spec:
  timeout: 5s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    streams.insert(
        (gvk.clone(), Some("default".to_string())),
        vec![Err(Error::Discovery {
            gvk: gvk.clone(),
            backtrace: Backtrace::new(),
        })],
    );
    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_secs(5), targets).await;
    assert!(matches!(result, Err(Error::Discovery { .. })));
}

#[tokio::test]
async fn orchestration_apply_path_waits_for_all_targets() {
    let manifest = kube_object_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: apply-path-wait
spec:
  timeout: 5s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: first-deploy
            namespace: default
        waitFor:
          - presence: present
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: second-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    streams.insert(
        (gvk, Some("default".to_string())),
        vec![
            Ok(deployment_event("first-deploy", None)),
            Ok(deployment_event("second-deploy", None)),
        ],
    );
    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.apply(manifest, ResolvedPath(vec![])).await;
    assert!(result.is_ok(), "unexpected error: {:?}", result.err());
}

#[tokio::test]
async fn orchestration_multiple_groups_concurrently() {
    let deployment_gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let configmap_gvk = GroupVersionKind::gvk("", "v1", "ConfigMap");

    let targets = vec![
        WaitTarget {
            gvk: deployment_gvk.clone(),
            selectors: vec![
                ObjectSelector::Namespace("default".to_string()),
                ObjectSelector::Name("deploy-a".to_string()),
            ],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
        WaitTarget {
            gvk: configmap_gvk.clone(),
            selectors: vec![
                ObjectSelector::Namespace("default".to_string()),
                ObjectSelector::Name("cm-a".to_string()),
            ],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
    ];

    let mut streams = HashMap::new();
    streams.insert(
        (deployment_gvk.clone(), Some("default".to_string())),
        vec![Ok(deployment_event("deploy-a", None))],
    );
    streams.insert(
        (configmap_gvk.clone(), Some("default".to_string())),
        vec![Ok(configmap_event("cm-a"))],
    );

    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_secs(5), targets).await;
    assert!(result.is_ok(), "unexpected error: {:?}", result.err());
}

#[tokio::test]
async fn orchestration_fail_fast_across_groups() {
    let deployment_gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let configmap_gvk = GroupVersionKind::gvk("", "v1", "ConfigMap");

    let targets = vec![
        WaitTarget {
            gvk: deployment_gvk.clone(),
            selectors: vec![
                ObjectSelector::Namespace("default".to_string()),
                ObjectSelector::Name("deploy-a".to_string()),
            ],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
        WaitTarget {
            gvk: configmap_gvk.clone(),
            selectors: vec![
                ObjectSelector::Namespace("default".to_string()),
                ObjectSelector::Name("cm-a".to_string()),
            ],
            conditions: vec![WaitConditionKind::Presence(PresenceCondition::Present)],
        },
    ];

    let mut streams = HashMap::new();
    streams.insert(
        (deployment_gvk.clone(), Some("default".to_string())),
        vec![Ok(deployment_event("deploy-a", None))],
    );
    streams.insert(
        (configmap_gvk.clone(), Some("default".to_string())),
        vec![Err(Error::Discovery {
            gvk: configmap_gvk.clone(),
            backtrace: Backtrace::new(),
        })],
    );

    let driver = Arc::new(super::driver::FakeWatchDriver::new(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let start = std::time::Instant::now();
    let result = plugin.wait_all(Duration::from_secs(5), targets).await;
    let elapsed = start.elapsed();

    assert!(matches!(result, Err(Error::Discovery { .. })));
    assert!(
        elapsed < Duration::from_millis(500),
        "expected fail-fast, but took {elapsed:?}"
    );
}

#[tokio::test]
async fn orchestration_stream_closed_returns_stream_closed() {
    let targets = targets_from_wait(
        r#"
apiVersion: client.sync4k/v1
kind: Wait
metadata:
  name: closed-stream-wait
spec:
  timeout: 5s
  objects:
    - resource:
        apiResource:
          apiVersion: apps/v1
          kind: Deployment
        selectors:
          - apiVersion: apps/v1
            kind: Deployment
            name: my-deploy
            namespace: default
        waitFor:
          - presence: present
"#,
    );

    let gvk = GroupVersionKind::gvk("apps", "v1", "Deployment");
    let mut streams = HashMap::new();
    // Stream closes immediately without emitting any events.
    streams.insert((gvk, Some("default".to_string())), vec![]);
    let driver = Arc::new(super::driver::FakeWatchDriver::new_closing(streams));
    let history = History::new();
    let plugin = WaitPlugin::new_with_driver(&history, driver);

    let result = plugin.wait_all(Duration::from_secs(5), targets).await;
    match result {
        Err(Error::StreamClosed { pending, .. }) => {
            assert_eq!(pending.len(), 1);
            assert!(pending.iter().any(|p| {
                p.selectors
                    .iter()
                    .any(|s| matches!(s, ObjectSelector::Name(n) if n == "my-deploy"))
            }));
        }
        other => panic!("expected StreamClosed error, got {other:?}"),
    }
}
