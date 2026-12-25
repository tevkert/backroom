//! Tells cargo when to rebuild, and checks the built browser bundle before it is embedded.

use std::path::Path;

#[path = "src/http/bundle_check.rs"]
#[allow(dead_code)]
mod bundle_check;

fn main() {
    println!("cargo::rerun-if-changed=migrations");
    println!("cargo::rerun-if-changed=dist");
    println!("cargo::rerun-if-changed=dist-compressed");
    println!("cargo::rerun-if-changed=src/http/bundle_check.rs");
    let crate_dir = std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let crate_dir = Path::new(&crate_dir);
    let dist = crate_dir.join("dist");
    let compressed = crate_dir.join("dist-compressed");

    // A bundle served without its precompressed siblings would go out uncompressed (several times
    // larger) with nothing to say so: a half-synced UI build fails here instead.
    let problems = bundle_check::precompressed_problems(&dist, &compressed);
    if !problems.is_empty() {
        for problem in &problems {
            println!("cargo::error={problem}");
        }
        println!("cargo::error=rebuild the UI (`cd ui && npm run build`), which writes both directories");
        return;
    }

    // `spa.rs` includes this file, so a change to the bundle is a change to the crate's sources.
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    let fingerprint = bundle_check::fingerprint(&[&dist, &compressed]);
    let target = Path::new(&out).join("dist.fingerprint");
    if std::fs::read_to_string(&target).ok().as_deref() != Some(fingerprint.as_str()) {
        std::fs::write(&target, fingerprint).expect("write dist.fingerprint");
    }
}
