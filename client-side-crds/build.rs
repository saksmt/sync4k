use build_print::custom_println;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
  custom_println!("Generating", green, "Regenerating client-side CRDs");

  let manifest_dir = PathBuf::from(
    std::env::var("CARGO_MANIFEST_DIR").expect("build scripts set CARGO_MANIFEST_DIR"),
  );

  for (name, crd) in apply4k::crds::entries() {
    let yaml = apply4k::crds::render_yaml(&crd).expect("client-side CRD should render");
    gen_crd(&manifest_dir, &name, &crd.spec.group, &yaml);
  }
}

fn gen_crd(manifest_dir: &Path, name: &str, group: &str, yaml: &str) {
  let out_dir = manifest_dir.join("crds").join(group);
  fs::create_dir_all(&out_dir).expect("CRD group directory should be creatable");

  custom_println!(" crd:", cyan, "{}", name);

  let crd_file = out_dir.join(format!("{name}.crd.yaml"));
  fs::write(crd_file, yaml).expect("CRD file should be writable");
}
