// Where backroom serves its browser files. Fixed: Vite writes it into the stylesheet's font URLs,
// extensions import the kit by an absolute URL under it, and the Rust side pins the same string
// (`ASSET_PREFIX` in `crates/backroom/src/http/mod.rs`; a Rust test checks the manifest against it).
export const assetPrefix = '/vendor/backroom'
