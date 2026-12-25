use backroom::Secret;

/// A secret never serializes: it reaches the caller once, through `reveal`, never through JSON.
fn main() {
    let secret = Secret::new("Portal API key", "sk-live-123");
    let _json = serde_json::to_string(&secret);
}
