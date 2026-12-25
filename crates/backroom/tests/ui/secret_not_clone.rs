use backroom::Secret;

/// A secret's value is held once; it can't be copied.
fn main() {
    let secret = Secret::new("Portal API key", "sk-live-123");
    let _copy = secret.clone();
}
