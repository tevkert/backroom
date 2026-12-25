// `ImportConfig` is built with its builder outside the crate, so a new option isn't a breaking
// change.
use backroom::import::ImportConfig;

fn main() {
    let _ = ImportConfig {
        chunk: 10,
        ..ImportConfig::default()
    };
}
