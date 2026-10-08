# Integration testing with envtest

Integration tests run against a local Kubernetes control plane (`kube-apiserver` + `etcd`), with no container runtime required.

## Feature gate

All integration test code is behind the `integration-tests` feature.

- Module declarations: `#[cfg(feature = "integration-tests")]`
- Test bodies: `#[cfg(all(test, feature = "integration-tests"))]`
- Dependencies used only by integration tests are added as optional workspace dependencies and pulled in by the `integration-tests` feature.

## Test placement

Integration tests live in `apps/apply4k/src/tests/integration/` and loosely mirror the source structure. Group related tests into modules that make sense; exact one-to-one mapping with source files is not required.

Example:

| Source | Test |
|---|---|
| `src/plugins/manifest/wait/mod.rs` | `src/tests/integration/plugins/manifest/wait.rs` |

Re-export test modules from `src/tests/integration/mod.rs` behind the feature gate.

## Running

Enter the dedicated Nix dev shell that provides the required binaries:

```bash
nix develop .#integration-tests
cargo test -p apply4k --features integration-tests
```

To run a specific test:

```bash
cargo test -p apply4k --features integration-tests -- wait_for_pod_ready
```

## Required binaries

The `integration-tests` Nix dev shell provides:

- `kube-apiserver`
- `etcd`
- `kubectl`

Tests locate binaries via `$PATH`.

## Test harness

Use the shared `EnvTest` helper from `src/tests/integration/envtest/mod.rs`. It:

- starts `etcd` and `kube-apiserver` on random ports,
- builds an in-memory `kube::config::Config`,
- creates a `kube::Client`,
- tears everything down on `Drop`.

Add lifecycle and other helpers as new modules next to `envtest/mod.rs` (e.g. `envtest/lifecycle.rs`).

Use `EnvTest::shared()` to get a globally shared control plane. The first test to call it pays the startup cost; subsequent callers get a read lock and run in parallel.

Use `EnvTest::namespace(prefix)` to create a uniquely named namespace and get a scoped client. The namespace is deleted when the returned `TestNamespace` is dropped.

```rust
use crate::tests::integration::envtest::EnvTest;
use k8s_openapi::api::core::v1::Pod;

#[tokio::test]
async fn wait_detects_ready_pod() {
    let env = EnvTest::shared().await;
    let ns = env.namespace("wait").await.unwrap();
    let pods = ns.api::<Pod>();

    create_pod(&pods, "test-pod").await;

    let waiter = tokio::spawn(wait_for_ready(&pods, "test-pod"));

    set_pod_ready(&pods, "test-pod").await;

    waiter.await.unwrap();
}
```

## Simulating progression

No controllers run in envtest. Tests must manually patch status to drive lifecycle and conditions.

```rust
async fn set_pod_ready(client: &Client, name: &str, ns: &str) {
    let patch = json!({
        "status": {
            "phase": "Running",
            "conditions": [{ "type": "Ready", "status": "True" }]
        }
    });
    pods(client).patch_status(name, ns, &Patch::Merge(patch)).await.unwrap();
}
```

## Isolation rules

- Create a unique namespace per test and delete it in teardown.
- Never read from or write to `~/.kube/config`.
- Only use the `kube::Client` returned by the test harness.
