//! One exemption, compiled in the context its `try` names (`BACKROOM_DOCS_TRY`). It must fail:
//! one that compiles no longer needs its exemption. Like `doc_items_2`, it is its own crate root
//! with its own copy of the models, so a block that implements a backroom trait for a model
//! compiles here as it would in the reader's crate (a re-export from the library would make
//! every such impl an orphan, and the exemption could never be found obsolete).

#[path = "../../../examples/demo-app/src/models.rs"]
pub mod models;

#[path = "../src/docs_models.rs"]
pub mod docs_models;
#[path = "../src/docs_prelude.rs"]
pub mod docs_prelude;
#[path = "../src/fixture.rs"]
pub mod fixture;

include!(concat!(env!("OUT_DIR"), "/gen/try.rs"));

fn main() {}
