use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=database");
    // The demo extension's files are embedded (`laravel::embed!("extensions/demo")`).
    println!("cargo::rerun-if-changed=extensions");

    // The login page starts loading the panel's own files (`src/assets.rs`), whose names change with
    // every build of the bundle. Its manifest names them; without a built bundle there is none, and
    // the page hints at nothing.
    let dist = "../../crates/backroom/dist";
    println!("cargo::rerun-if-changed={dist}");
    let manifest = std::fs::read(Path::new(dist).join("distribution.json")).unwrap_or_else(|_| b"{}".to_vec());
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    std::fs::write(Path::new(&out).join("distribution.json"), manifest).expect("write distribution.json");
}
