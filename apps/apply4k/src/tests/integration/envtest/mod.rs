use crate::api_definitions::ApiDefinitions;
use k8s_openapi::NamespaceResourceScope;
use k8s_openapi::api::core::v1::Namespace;
use kube::api::{Api, ListParams};
use kube::config::AuthInfo;
use kube::{Client, Config, Resource};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{OnceCell, RwLock, RwLockReadGuard};
use tokio::time::{sleep, timeout};

static SHARED: OnceCell<RwLock<EnvTest>> = OnceCell::const_new();
static API_DEFINITIONS: OnceCell<ApiDefinitions> = OnceCell::const_new();
static NS_COUNTER: AtomicU64 = AtomicU64::new(0);

pub mod lifecycle;

/// Manages a local Kubernetes control plane (etcd + kube-apiserver) for integration tests.
///
/// All binaries are located via `$PATH`. Use the dedicated Nix dev shell:
///
/// ```bash
/// nix develop .#integration-tests
/// cargo test -p apply4k --features integration-tests
/// ```
pub struct EnvTest {
    /// etcd child process.
    etcd: Child,
    /// kube-apiserver child process.
    apiserver: Child,
    /// etcd data directory; kept alive for the lifetime of the test.
    _etcd_dir: TempDir,
    /// kube-apiserver certificate / token directory; kept alive for the lifetime of the test.
    _cert_dir: TempDir,
    /// Base client configuration, cloned when creating per-namespace clients.
    config: Config,
    /// Kubernetes client configured to talk to the temporary apiserver.
    client: Client,
}

impl EnvTest {
    /// Start a fresh env-apiserver control plane and return a configured `kube::Client`.
    ///
    /// This picks random free ports, launches etcd and kube-apiserver, builds a client
    /// configuration in memory, and waits until the apiserver responds to API requests.
    pub async fn start() -> Self {
        let etcd_client_port = pick_free_port();
        let etcd_peer_port = pick_free_port();
        let apiserver_port = pick_free_port();

        let etcd_dir = TempDir::new().expect("failed to create etcd temp dir");
        let etcd_data_dir = etcd_dir.path().join("data");
        std::fs::create_dir_all(&etcd_data_dir).expect("failed to create etcd data dir");

        let etcd_client_url = format!("http://127.0.0.1:{}", etcd_client_port);
        let etcd_peer_url = format!("http://127.0.0.1:{}", etcd_peer_port);
        let etcd_initial_cluster = format!("default={}", etcd_peer_url);

        let etcd = Command::new("etcd")
            .arg("--data-dir")
            .arg(&etcd_data_dir)
            .arg("--listen-client-urls")
            .arg(&etcd_client_url)
            .arg("--advertise-client-urls")
            .arg(&etcd_client_url)
            .arg("--listen-peer-urls")
            .arg(&etcd_peer_url)
            .arg("--initial-advertise-peer-urls")
            .arg(&etcd_peer_url)
            .arg("--initial-cluster")
            .arg(&etcd_initial_cluster)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect(
                "failed to spawn `etcd`; is it on PATH? \
                 run `nix develop .#integration-tests`",
            );

        let etcd = ChildGuard::new(etcd);

        wait_for_port(etcd_client_port).await;

        let cert_dir = TempDir::new().expect("failed to create cert temp dir");
        let token_file = write_token_auth_file(&cert_dir);

        // kube-apiserver generates apiserver.key/crt in cert-dir before it validates
        // service-account flags, so we can reference those generated files.
        let generated_key = cert_dir.path().join("apiserver.key");
        let generated_crt = cert_dir.path().join("apiserver.crt");

        let apiserver = Command::new("kube-apiserver")
            .arg("--etcd-servers")
            .arg(&etcd_client_url)
            .arg("--bind-address")
            .arg("127.0.0.1")
            .arg("--secure-port")
            .arg(apiserver_port.to_string())
            .arg("--allow-privileged=true")
            .arg("--authorization-mode=AlwaysAllow")
            .arg("--service-cluster-ip-range=10.0.0.0/24")
            .arg("--cert-dir")
            .arg(cert_dir.path())
            .arg("--storage-backend=etcd3")
            .arg("--runtime-config=api/all=true")
            .arg("--disable-admission-plugins=ServiceAccount")
            .arg("--token-auth-file")
            .arg(&token_file)
            .arg("--service-account-issuer=envtest")
            .arg("--service-account-key-file")
            .arg(&generated_crt)
            .arg("--service-account-signing-key-file")
            .arg(&generated_key)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect(
                "failed to spawn `kube-apiserver`; is it on PATH? \
                 run `nix develop .#integration-tests`",
            );

        let apiserver = ChildGuard::new(apiserver);

        wait_for_port(apiserver_port).await;

        let cluster_url = format!("https://127.0.0.1:{}", apiserver_port)
            .parse::<http::Uri>()
            .expect("invalid apiserver URL");

        let mut config = Config::new(cluster_url);
        config.accept_invalid_certs = true;
        config.auth_info = AuthInfo {
            token: Some(INTEGRATION_TOKEN.into()),
            ..Default::default()
        };

        let client = Client::try_from(config.clone()).expect("failed to build kube client");

        wait_for_apiserver_ready(&client).await;

        Self {
            etcd: etcd.into_inner(),
            apiserver: apiserver.into_inner(),
            _etcd_dir: etcd_dir,
            _cert_dir: cert_dir,
            config,
            client,
        }
    }

    /// Returns a globally shared envtest instance, starting it on first call.
    ///
    /// Multiple tests can hold read locks concurrently, so they run in parallel
    /// against the same control plane. The first caller pays the startup cost.
    pub async fn shared() -> RwLockReadGuard<'static, EnvTest> {
        let lock = SHARED
            .get_or_init(|| async { RwLock::new(EnvTest::start().await) })
            .await;
        lock.read().await
    }

    /// Returns a clone of the configured Kubernetes client.
    #[allow(dead_code)]
    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Create a uniquely named namespace and return a scoped client handle.
    ///
    /// The returned `TestNamespace` holds a `kube::Client` whose default namespace
    /// is set to the generated namespace, so `Api::default_namespaced(ns.client())`
    /// operates inside it automatically. The namespace is deleted when the guard
    /// is dropped.
    pub async fn namespace(&self, prefix: &str) -> Result<TestNamespace, kube::Error> {
        let name = format!("{}-{}", prefix, unique_suffix());
        lifecycle::create_namespace(&self.client, &name).await?;

        let mut config = self.config.clone();
        config.default_namespace = name.clone();
        let client = Client::try_from(config).expect("failed to build namespaced client");

        Ok(TestNamespace { client, name })
    }

    /// Returns a shared, lazily-initialized `ApiDefinitions` cache.
    ///
    /// Discovery is performed once per envtest control plane and polled until
    /// common built-in APIs (e.g. `apps/v1 Deployment`) are visible. Reusing the
    /// same cache across concurrent tests avoids races between parallel discovery
    /// requests.
    pub async fn api_definitions(&self) -> &'static ApiDefinitions {
        API_DEFINITIONS
            .get_or_init(|| async {
                let defs = ApiDefinitions::new();
                timeout(Duration::from_secs(30), async {
                    loop {
                        if defs.init_from_k8s(self.client()).await.is_ok() {
                            let deployment =
                                kube::core::gvk::GroupVersionKind::gvk("apps", "v1", "Deployment");
                            if defs.resolve_gvk(&deployment).await.is_some() {
                                return;
                            }
                        }
                        sleep(Duration::from_millis(200)).await;
                    }
                })
                .await
                .expect("discovery did not become ready in time");
                defs
            })
            .await
    }
}

impl Drop for EnvTest {
    fn drop(&mut self) {
        let _ = self.apiserver.kill();
        let _ = self.etcd.kill();
        let _ = self.apiserver.wait();
        let _ = self.etcd.wait();
    }
}

/// Kills and reaps a child process on drop unless disarmed via `into_inner`.
///
/// Guarantees `etcd` and `kube-apiserver` are cleaned up even when startup
/// fails after spawning (e.g. a readiness wait times out and panics).
struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    fn into_inner(mut self) -> Child {
        self.child.take().expect("child guard already disarmed")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A client scoped to a single integration-test namespace.
pub struct TestNamespace {
    client: Client,
    name: String,
}

impl TestNamespace {
    /// The kube client, configured with this namespace as the default.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The generated namespace name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Convenience constructor for namespaced APIs.
    #[allow(dead_code)]
    pub fn api<R>(&self) -> Api<R>
    where
        R: Resource<Scope = NamespaceResourceScope>,
        R::DynamicType: Default,
    {
        Api::default_namespaced(self.client.clone())
    }

    /// Explicitly delete the namespace now.
    ///
    /// After a successful call the guard will not attempt deletion again on drop.
    #[allow(dead_code)]
    pub async fn delete(mut self) -> Result<(), kube::Error> {
        let name = std::mem::take(&mut self.name);
        lifecycle::delete_namespace(&self.client, &name).await
    }
}

impl Drop for TestNamespace {
    fn drop(&mut self) {
        if self.name.is_empty() {
            return;
        }

        // Async Drop is not available on stable Rust, so schedule a best-effort
        // fire-and-forget cleanup task. Because envtest has no controller-manager,
        // namespace deletion is immediate (no finalizers).
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let client = self.client.clone();
            let name = std::mem::take(&mut self.name);
            handle.spawn(async move {
                let _ = lifecycle::delete_namespace(&client, &name).await;
            });
        }
    }
}

const INTEGRATION_TOKEN: &str = "integration-token";

fn write_token_auth_file(cert_dir: &TempDir) -> PathBuf {
    let path = cert_dir.path().join("tokens.csv");
    // Format: token,user,uid,"group1,group2,..."
    std::fs::write(&path, format!("{},integration,1,\n", INTEGRATION_TOKEN))
        .expect("failed to write token auth file");
    path
}

/// Pick a free port on 127.0.0.1 by binding to port 0 and reading the assigned port.
fn pick_free_port() -> u16 {
    let addr: SocketAddr = "127.0.0.1:0".parse().expect("invalid socket address");
    let listener = TcpListener::bind(addr).expect("failed to bind to find free port");
    listener
        .local_addr()
        .expect("failed to read local address")
        .port()
}

/// Generate a process-unique suffix for namespace names.
fn unique_suffix() -> String {
    let n = NS_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}", std::process::id(), n)
}

/// Wait until a TCP connection to the given port succeeds.
async fn wait_for_port(port: u16) {
    let addr = format!("127.0.0.1:{}", port);
    timeout(Duration::from_secs(10), async {
        loop {
            match std::net::TcpStream::connect(&addr) {
                Ok(_) => return,
                Err(_) => sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for port {} to open", port));
}

/// Poll the apiserver until it can successfully list namespaces.
async fn wait_for_apiserver_ready(client: &Client) {
    let namespaces: Api<Namespace> = Api::all(client.clone());
    timeout(Duration::from_secs(30), async {
        loop {
            match namespaces.list(&ListParams::default()).await {
                Ok(_) => return,
                Err(err) => {
                    eprintln!("envtest: waiting for apiserver: {}", err);
                    sleep(Duration::from_millis(100)).await;
                }
            }
        }
    })
    .await
    .expect("timed out waiting for kube-apiserver to become ready");
}
