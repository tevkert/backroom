// The crate `sample.json` was extracted from, kept so it can be regenerated: copy these three
// files into a scratch crate's `src/` (package `sample`, edition 2024), run
//     RUSTC_BOOTSTRAP=1 cargo rustdoc -- -Zunstable-options --output-format json
// and drop the synthetic and blanket impls, `external_crates` and every other crate's `paths`
// (the item list never reads them). `sample.golden.txt` is `public-api.py`'s output on it.

//! A crate small enough to read, with the shapes the public item list walks.

pub mod shapes;
mod hidden;

pub use hidden::*;
pub use shapes::Gadget as Renamed;

/// Shades of a widget.
pub enum Tone {
    /// The default.
    Plain,
    Loud(u8),
    Custom { name: String },
}
