//! The panel: shipments with four actions, an import and tags behind an approval; carriers and
//! tags as derived; notes over the app's own store; a dispatch page and a settings page.

use std::time::Duration;

use backroom::import::ImportModes;
use backroom::prelude::*;
use serde_json::json;

use crate::gates;
use crate::models::{Parcel, Settings, Shipment, Tag, User};
use crate::store::NotesResource;

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("fixture")
        .brand("Downstream fixture")
        .admin_roles(["admin"])
        .roles_from(User::role)
        .names_from(User::name)
        .personal_tokens(|p| p.roles(["ops"]).max_mode(AccessMode::Standard))
        .agent_notifications(|n| n.from(["ops"]).to(["admin"]).per_hour(10))
        .extension(
            Extension::new("note", laravel::embed!("extensions/note-field"))
                .abi(1)
                .module("note-field.js")
                .element("note-field"),
        )
        .discover(env!("CARGO_CRATE_NAME"))
        .resource(NotesResource)
        .page(Page::settings::<Settings>(1))
        .page(
            Page::new("dispatch", "Dispatch")
                .widget(open_shipments)
                .standalone_action(count_carriers),
        )
}

#[backroom::resource]
impl ModelResource for Shipment {
    fn options(o: &mut Options<Self>) {
        o.title(Shipment::reference)
            .search(Shipment::reference)
            .default_sort(Shipment::id, Direction::Asc)
            .quick_filters((Shipment::status,))
            .group_by(Shipment::carrier_id);
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPSERT)
                .match_on(Shipment::reference)
                .roles(["admin", "ops"])
                .approval_above(50, ["admin"])
                .chunk(10);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shipment::id);
        f.field(Shipment::reference)
            .rules(rules![unique])
            .filterable(true);
        f.field(Shipment::status)
            .filterable(true)
            .rules(rules![one_of(["pending", "delivered"])]);
        f.field(Shipment::carrier_id);
        f.field(Shipment::deliveries).read_only();
        f.field(Shipment::route_version).read_only();
        f.field(Shipment::recalculations).read_only();
        f.field(Shipment::label)
            .file([Accept::text(["txt"])])
            .disk("local")
            .directory("labels");
        f.many(Shipment::tags)
            .write_roles(["admin", "ops"])
            .approval(ApprovalRule::by(["admin"]).ttl(Duration::from_secs(4 * 3600)));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::ALL)
    }

    fn actions() -> Actions<Self> {
        actions![mark_delivered, export_manifest, recalculate, rebuild_routes]
    }

    async fn before_save(_ctx: &AdminContext, _save: &mut Save<'_, Self>) -> backroom::Result<()> {
        gates::IMPORT.here().await;
        Ok(())
    }
}

/// Marks shipments delivered, once an admin approves.
#[backroom::action(mutating, roles("admin", "ops"), approval(by("admin"), ttl = "4h"), show(bulk, row))]
pub async fn mark_delivered(shipments: Targets<Shipment>) -> backroom::Result<ActionResponse> {
    let changed = Shipment::query()
        .filter(Shipment::id.is_in(shipments.keys()))
        .update()
        .status("delivered".to_owned())
        .increment(Shipment::deliveries, 1)
        .await?;
    Ok(ActionResponse::message(format!("Delivered {changed}.")).with_data(json!({ "delivered": changed })))
}

/// The shipments as a CSV file.
#[backroom::action(read_only, roles("admin", "ops"), standalone(Shipment))]
pub async fn export_manifest(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let mut csv = String::from("reference,status\n");
    for shipment in Shipment::query().order_by(Shipment::id.asc()).get().await? {
        csv.push_str(&format!("{},{}\n", shipment.reference, shipment.status));
    }
    let staged = ctx.stage_artifact("manifest.csv", "text/csv", csv.into_bytes()).await?;
    Ok(ActionResponse::message("Exported.").artifact(staged))
}

/// Recalculates costs in the background. It's destructive, so a `standard` agent's owner confirms first.
#[backroom::action(destructive, roles("admin", "ops"), queued, on_refusal = skip_and_report, show(bulk))]
pub async fn recalculate(shipments: Targets<Shipment>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(shipments.len());
    for chunk in shipments.chunks(10) {
        chunk
            .run(async |rows: Vec<Shipment>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                Shipment::query()
                    .filter(Shipment::id.is_in(ids))
                    .update()
                    .increment(Shipment::recalculations, 1)
                    .await
            })
            .await?;
        progress.checkpoint().await?;
    }
    Ok(ActionResponse::message("Recalculated.").view(progress.summary()))
}

/// Rebuilds every matching shipment's routes, two at a time.
#[backroom::action(mutating, roles("admin", "ops"), queued, max_targets = 500, show(bulk))]
pub async fn rebuild_routes(shipments: Targets<Shipment>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(shipments.len());
    for chunk in shipments.chunks(2) {
        chunk
            .run(async |rows: Vec<Shipment>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                Shipment::query()
                    .filter(Shipment::id.is_in(ids))
                    .update()
                    .increment(Shipment::route_version, 1)
                    .await
            })
            .await?;
        progress.checkpoint().await?;
        gates::ROUTES.here().await;
    }
    Ok(ActionResponse::message("Rebuilt.").view(progress.summary()))
}

/// How many shipments wait for delivery.
#[backroom::widget(roles("admin", "ops"), reads(Shipment::status))]
pub async fn open_shipments(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    let open = Shipment::query()
        .filter(Shipment::status.eq("pending".to_owned()))
        .count()
        .await?;
    Ok(ValueCard::count(open).label("Open shipments"))
}

/// Counts the carriers (the dispatch page's own action).
#[backroom::action(standalone, read_only, roles("admin", "ops"))]
pub async fn count_carriers() -> backroom::Result<ActionResponse> {
    let carriers = crate::models::Carrier::query().count().await?;
    Ok(ActionResponse::message(format!("{carriers} carriers.")))
}

#[backroom::resource]
impl ModelResource for Settings {
    fn options(o: &mut Options<Self>) {
        o.slug("settings")
            .label("Settings")
            .plural_label("Settings")
            .title(Settings::greeting)
            .navigation(false);
    }
}

/// Parcels: `ops` sees the north depot's alone, through a scope rather than an `allow` (the first
/// matching `allow` would let every parcel through), and never the cost note, which only admins
/// read or filter by.
#[backroom::resource]
impl ModelResource for Parcel {
    fn options(o: &mut Options<Self>) {
        o.title(Parcel::code).default_sort(Parcel::id, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::code)
            .rules(rules![unique])
            .filterable(true);
        f.field(Parcel::status)
            .filterable(true)
            .rules(rules![one_of(["pending", "delivered"])]);
        f.field(Parcel::depot)
            .rules(rules![one_of(["north", "south"])]);
        f.field(Parcel::barcode);
        f.field(Parcel::cost_note).filterable(true).human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["ops"], Ops::ALL, field(Parcel::depot).eq("north"))
    }
}

/// Agents read tags, to attach them.
#[backroom::resource]
impl ModelResource for Tag {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}

/// Header summaries from outside the workspace: `ChartSummary` from the prelude, the sealed
/// `IntoChartSummaries` from `backroom::data`, and `TotalKind` on a chart.
pub fn shipment_trend() -> MetricDef {
    Metric::<Shipment>::trend("Shipments", Shipment::created_at)
        .summary((ChartSummary::total(), ChartSummary::p(95).label("Busy day")))
        .include_partial()
        .into_def()
}

/// A custom chart's figures, computed when it is built.
pub fn shipment_chart(summaries: impl backroom::data::IntoChartSummaries) -> ChartData {
    ChartData::bars()
        .categories(["Mon", "Tue", "Wed"])
        .series("Shipments", [Num::Int(3), Num::Int(5), Num::Int(1)])
        .exclude_last_bucket()
        .summarize(summaries)
}

#[cfg(test)]
mod tests {
    use backroom::data::TotalKind;
    use backroom::metric::ChartSummary as MetricSummary;

    use super::*;

    #[test]
    fn header_summaries_are_public() {
        let def = shipment_trend();
        assert_eq!(def.summaries.len(), 2);
        assert!(def.include_partial);
        let chart = shipment_chart([MetricSummary::max(), ChartSummary::avg()]);
        let maxes: Vec<_> = chart.stats.iter().map(|stat| (stat.label.as_str(), stat.value.clone())).collect();
        assert_eq!(maxes, [("Max", Some(Num::Int(5))), ("Avg", Some(Num::Float(4.0)))]);
        let average = ChartData::area()
            .categories(["a"])
            .series("x", [Num::Int(1)])
            .average_total(Num::Float(1.5));
        assert_eq!(average.total_kind, Some(TotalKind::Average));
        assert!(WidgetData::Chart(average).validate().is_ok());
    }
}
