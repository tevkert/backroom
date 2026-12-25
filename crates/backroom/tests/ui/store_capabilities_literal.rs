// `StoreCapabilities` is built with its setters outside the crate, so a new capability isn't a
// breaking change.
use backroom::StoreCapabilities;

fn main() {
    let _ = StoreCapabilities {
        read_only: true,
        ..StoreCapabilities::default()
    };
}
