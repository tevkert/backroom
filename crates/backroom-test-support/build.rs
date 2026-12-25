fn main() {
    println!("cargo::rerun-if-changed=../backroom/tests/migrations");
}
