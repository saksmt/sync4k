use std::error::Error;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::k8s_parse::{KubeObject, KubeObjectParser, ParseError};
use crate::package::content::{FromBytes, Metadata};

/// Set only on the memory-capped child process that runs the malformed-input
/// assertions in isolation from the rest of the test suite.
const CHILD_ENV: &str = "APPLY4K_K8S_PARSE_CAPPED_CHILD";
const CHILD_SENTINEL: &str = "k8s_parse child assertions passed";
/// Virtual-memory cap for the child process (KiB). The unbounded iteration
/// this test guards against exhausts the cap within seconds and aborts the
/// child instead of the test process. The cap is applied unconditionally —
/// if it cannot be set, the child refuses to run rather than run uncapped.
const CHILD_MEMORY_LIMIT_KIB: &str = "65536";
const CHILD_TIMEOUT: Duration = Duration::from_secs(30);

/// Scanner-level and loader-level YAML defects that used to either iterate
/// forever (memory exhaustion) or panic inside `yaml_serde`.
const MALFORMED_INPUTS: [(&str, &str); 6] = [
  ("unclosed-flow.yaml", "items: [a, b\n"),
  ("tab-indent.yaml", "foo:\n\tbar: 1\n"),
  ("bad-top-level.yaml", "]\n"),
  ("missing-colon.yaml", "foo bar\n"),
  (
    "valid-then-broken.yaml",
    "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: one\n---\nfoo: [1, 2\n",
  ),
  ("unknown-anchor.yaml", "x: *missing\n"),
];

const VALID_MULTI_DOCUMENT: &str = "\
apiVersion: v1
kind: ConfigMap
metadata:
  name: one
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: two
";

fn yaml_content(name: &str, yaml: &str) -> FromBytes {
  FromBytes::new(
    name.to_string(),
    "yaml".to_string(),
    Metadata { permissions: 0o644 },
    yaml.as_bytes().to_vec(),
  )
}

fn parse(content: &FromBytes) -> Result<Vec<KubeObject>, ParseError> {
  tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime")
    .block_on(content.parse())
}

fn error_chain(error: &(dyn Error + 'static)) -> String {
  let mut chain = error.to_string();
  let mut source = error.source();
  while let Some(inner) = source {
    chain.push_str(" <- ");
    chain.push_str(&inner.to_string());
    source = inner.source();
  }
  chain
}

/// The name libtest registers for this test. `module_path!` includes the
/// crate root segment, which libtest strips from registered test names.
fn child_test_name() -> String {
  let module = module_path!()
    .split_once("::")
    .map_or_else(|| module_path!().to_string(), |(_, rest)| rest.to_string());
  format!("{module}::scanner_level_yaml_errors_return_clean_parse_error")
}

fn assert_malformed_inputs_return_clean_errors() {
  for (name, yaml) in MALFORMED_INPUTS {
    let content = yaml_content(name, yaml);
    let error = parse(&content).expect_err(&format!("{name} must be rejected"));
    let chain = error_chain(&error);
    assert!(
      !chain.trim().is_empty(),
      "{name}: parse error must not be empty"
    );
    assert!(
      chain.contains(name),
      "{name}: parse error must name its source, got: {chain}"
    );
  }
}

/// Runs the malformed-input assertions in a child process capped to a fixed
/// virtual-memory budget. If the parse ever regresses to unbounded iteration,
/// the child exhausts the budget and aborts — the test suite itself can never
/// be OOM-killed, no matter how the fix regresses.
fn run_assertions_in_capped_child() {
  let executable = std::env::current_exe().expect("path to the test binary");
  let mut child = Command::new("sh")
    .arg("-c")
    .arg(format!(
      "ulimit -v {CHILD_MEMORY_LIMIT_KIB} || exit 1; exec \"$1\" \"$2\" --exact --nocapture"
    ))
    .arg("sh")
    .arg(executable)
    .arg(child_test_name())
    .env(CHILD_ENV, "1")
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn memory-capped child process");
  let deadline = Instant::now() + CHILD_TIMEOUT;
  let status = loop {
    match child.try_wait().expect("poll child process") {
      Some(status) => break status,
      None if Instant::now() >= deadline => {
        let _ = child.kill();
        let _ = child.wait();
        panic!("child did not finish within {CHILD_TIMEOUT:?}: parse iterated without bound");
      }
      None => std::thread::sleep(Duration::from_millis(25)),
    }
  };
  let output = child.wait_with_output().expect("collect child output");
  let stdout = String::from_utf8_lossy(&output.stdout);
  let stderr = String::from_utf8_lossy(&output.stderr);
  assert!(
    status.success(),
    "child failed ({status}):\n{stdout}\n{stderr}"
  );
  // libtest captures the stdout and stderr of passing tests, so the child
  // runs with `--nocapture` and signals success on stderr, which the parent
  // then reads back.
  assert!(
    stderr.contains(CHILD_SENTINEL),
    "child ran no assertions:\n{stdout}\n{stderr}"
  );
}

#[test]
fn scanner_level_yaml_errors_return_clean_parse_error() {
  if std::env::var_os(CHILD_ENV).is_some() {
    assert_malformed_inputs_return_clean_errors();
    eprintln!("{CHILD_SENTINEL}");
    return;
  }
  run_assertions_in_capped_child();
}

#[test]
fn valid_multi_document_manifest_parses_completely() {
  let content = yaml_content("multi.yaml", VALID_MULTI_DOCUMENT);
  let objects = parse(&content).expect("valid multi-document YAML must parse");
  assert_eq!(objects.len(), 2);
  let names: Vec<Option<&str>> = objects
    .iter()
    .map(|object| object.raw_object.metadata.name.as_deref())
    .collect();
  assert_eq!(names, [Some("one"), Some("two")]);
}
