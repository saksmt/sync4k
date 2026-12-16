use crate::crds;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use std::fs;
use std::path::Path;

#[test]
fn known_names_are_lowercase_sorted_and_match_entries() {
  let names = crds::known_names();
  assert_eq!(names, vec!["wait"]);
  assert!(names.iter().all(|name| name.to_lowercase() == *name));

  let mut sorted = names.clone();
  sorted.sort();
  assert_eq!(sorted, names);

  let entry_names: Vec<String> = crds::entries().into_iter().map(|(name, _)| name).collect();
  assert_eq!(entry_names, names);
}

#[test]
fn find_matches_only_the_exact_lowercase_name() {
  let crd = crds::find("wait").expect("wait is a known CRD");
  assert_eq!(crd.spec.group, "client.sync4k");
  assert_eq!(crd.spec.names.kind, "Wait");
  assert_eq!(crd.spec.versions.len(), 1);
  assert_eq!(crd.spec.versions[0].name, "v1");

  assert!(crds::find("Wait").is_none());
  assert!(crds::find("unknown").is_none());
}

#[test]
fn render_yaml_round_trips_into_a_valid_crd() {
  let crd = crds::find("wait").expect("wait is a known CRD");
  let yaml = crds::render_yaml(&crd).expect("wait CRD should render");
  assert!(yaml.ends_with('\n'));
  assert!(
    yaml.starts_with("apiVersion: apiextensions.k8s.io/v1\nkind: CustomResourceDefinition\n")
  );

  let parsed: CustomResourceDefinition =
    yaml_serde::from_str(&yaml).expect("rendered YAML should round-trip");
  assert_eq!(parsed.metadata.name.as_deref(), Some("waits.client.sync4k"));
  assert_eq!(parsed.spec.group, "client.sync4k");
  assert_eq!(parsed.spec.names.kind, "Wait");
  assert_eq!(parsed.spec.names.plural, "waits");
  assert_eq!(parsed.spec.names.singular.as_deref(), Some("wait"));
  assert_eq!(parsed.spec.scope, "Cluster");
  assert_eq!(parsed.spec.versions.len(), 1);
  assert_eq!(parsed.spec.versions[0].name, "v1");
  assert!(parsed.spec.versions[0].served);
  assert!(parsed.spec.versions[0].storage);
}

#[test]
fn checked_in_crd_equals_rendered_registry_output() {
  let rendered = crds::render_yaml(&crds::find("wait").expect("wait is a known CRD"))
    .expect("wait CRD should render");
  let path = Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("../../client-side-crds/crds/client.sync4k/wait.crd.yaml");
  let on_disk = fs::read_to_string(&path).expect("checked-in wait CRD should exist");
  assert_eq!(on_disk, rendered);
}
