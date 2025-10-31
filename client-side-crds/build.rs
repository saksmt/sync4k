use std::fs;
use std::path::PathBuf;
use kube::CustomResourceExt;
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use build_print::{note, info, custom_println};
use k8s_openapi::serde::Serialize;

fn main() {
    custom_println!("Generating", green, "Regenerating client-side CRDs");


    gen_crd(
        "wait",
        &[
            apply4k::plugins::manifest::wait::crd::Wait::crd(),
        ]
    )
}

fn gen_crd(name: &str, crds: &[CustomResourceDefinition]) {
    let out_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let out_dir = PathBuf::from(out_dir);
    let out_dir = out_dir.join("crds");
    let out_dir = out_dir.join(&crds[0].spec.group);

    fs::create_dir_all(&out_dir).unwrap();

    let crd_file = std::fs::File::create(
        out_dir.join(format!("{}.crd.yaml", name)),
    ).unwrap();

    custom_println!(" crd:", cyan, "{}", name);
    let mut ser = serde_yaml::Serializer::new(crd_file);
    for crd in crds {
        crd.serialize(&mut ser).unwrap();
    }
}