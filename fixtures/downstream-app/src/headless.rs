//! A second panel with no web path: its Bearer API and MCP serve agents and services, and nothing
//! answers in a browser. Shipments carry their own definition here, with a `dispatch` action that
//! an admin approves and a worker runs.

use backroom::PanelMarker;
use backroom::prelude::*;
use serde_json::json;

use crate::models::{Shipment, User};
use crate::store::NotesResource;

/// The operations panel's marker.
pub struct Operations;

impl PanelMarker for Operations {
    const ID: &'static str = "operations";
}

/// The operations panel: Bearer API and MCP only.
pub fn operations_panel() -> BackroomPanel {
    BackroomPanel::new("Operations")
        .id("operations")
        .no_web()
        .api("/api/operations/v2")
        .mcp("/api/operations/mcp")
        .admin_roles(["admin"])
        .roles_from(User::role)
        .names_from(User::name)
        .discover(env!("CARGO_CRATE_NAME"))
        .resource(NotesResource)
}

#[backroom::resource]
impl ModelResource<Operations> for Shipment {
    fn options(o: &mut Options<Self>) {
        o.title(Shipment::reference)
            .search(Shipment::reference)
            .default_sort(Shipment::id, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shipment::id);
        f.field(Shipment::reference);
        f.field(Shipment::status)
            .rules(rules![one_of(["pending", "delivered"])]);
        f.field(Shipment::carrier_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::ALL)
    }

    fn actions() -> Actions<Self> {
        actions![dispatch]
    }
}

/// Hands shipments to their carriers in the background, once an admin approves.
#[backroom::action(mutating, queued, approval(by("admin")), roles("ops", "admin"))]
pub async fn dispatch(shipments: Targets<Shipment>) -> backroom::Result<ActionResponse> {
    let keys = shipments.keys();
    let first = keys.first().cloned().unwrap_or_default();
    Ok(ActionResponse::message(format!("Dispatched {}.", keys.len()))
        .with_data(json!({ "dispatched": keys.len() }))
        .visit("shipments", first)
        .open(Link::record::<Shipment>(first)))
}
