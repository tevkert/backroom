//! A second crate root for the guides' resource files whose model already has one in the
//! library: each crate root has its own copy of the models, so each can implement
//! `ModelResource` for them once.

#[path = "../../../examples/demo-app/src/models.rs"]
pub mod models;

#[path = "../src/docs_models.rs"]
pub mod docs_models;
#[path = "../src/docs_prelude.rs"]
pub mod docs_prelude;
#[path = "../src/fixture.rs"]
pub mod fixture;

include!(concat!(env!("OUT_DIR"), "/gen/items_2.rs"));

fn main() {}
