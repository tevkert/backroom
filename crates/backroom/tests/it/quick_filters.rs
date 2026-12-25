//! Quick filters: the few filters a list keeps beside its search. Declared exactly with
//! `o.quick_filters(..)`, or inferred from what the resource already says (toggles, a short select,
//! the status enum, the date it sorts by, then a listed belongs-to or switch). Each viewer gets the
//! ones they may filter by, with no stand-in for a hidden one; boot refuses a name that isn't a
//! filterable field or a named filter.

use crate::common;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// The resources the app discovers (apart from `bad`, which only the boot test discovers).
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};
    use laravel::time::Timestamp;
    use laravel::time::civil::Date;

    pub const MODULE: &str = module_path!();

    #[derive(
        Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
    )]
    #[serde(rename_all = "snake_case")]
    pub enum TicketStatus {
        Open,
        Closed,
    }

    #[derive(
        Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
    )]
    #[serde(rename_all = "snake_case")]
    pub enum Tier {
        Gold,
        Silver,
    }

    #[model(table = "within_groups")]
    #[derive(Admin)]
    pub struct QuickGroup {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for QuickGroup {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// A model over `quick_tickets` named `$name`: one per resource below, each configured its way.
    macro_rules! ticket {
        ($name:ident) => {
            #[model(table = "quick_tickets")]
            #[derive(Admin)]
            pub struct $name {
                pub id: i64,
                pub title: String,
                pub status: TicketStatus,
                pub tier: Tier,
                pub points: i64,
                pub urgent: bool,
                pub due_on: Option<Date>,
                pub opened_at: Option<Timestamp>,
                pub group_id: Option<i64>,
                #[belongs_to]
                pub group: BelongsTo<Option<QuickGroup>>,
                pub secret: Option<String>,
            }
        };
    }

    ticket!(ToggleTicket);
    ticket!(SubtitleTicket);
    ticket!(BadgeTicket);
    ticket!(PlainTicket);
    ticket!(ExplicitTicket);
    ticket!(SingleTicket);
    ticket!(NoneTicket);
    ticket!(GatedTicket);
    // No resource file: zero-config.
    ticket!(BareTicket);

    /// Toggles first, two at most, then one select of at most eight choices.
    #[backroom::resource]
    impl ModelResource for ToggleTicket {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn filters() -> Filters<Self> {
            let band = |n: i64| field(ToggleTicket::points).ge(n);
            filters![
                // Longer than eight choices: the menu's search reads it better.
                Filter::select(
                    "long_band",
                    [
                        ("a", "1+", band(1)),
                        ("b", "2+", band(2)),
                        ("c", "3+", band(3)),
                        ("d", "4+", band(4)),
                        ("e", "5+", band(5)),
                        ("f", "6+", band(6)),
                        ("g", "7+", band(7)),
                        ("h", "8+", band(8)),
                        ("i", "9+", band(9)),
                    ],
                ),
                Filter::toggle("hot", || field(ToggleTicket::urgent).eq(true)),
                Filter::select("size", [("small", "Small", band(0)), ("large", "Large", band(10))]),
                Filter::toggle("stale", || field(ToggleTicket::status).eq(TicketStatus::Open)),
                Filter::toggle("cold", || field(ToggleTicket::urgent).eq(false)),
            ]
        }
    }

    /// The subtitle enum, the default sort's date, then the first listed belongs-to.
    #[backroom::resource]
    impl ModelResource for SubtitleTicket {
        fn options(o: &mut Options<Self>) {
            o.subtitle(SubtitleTicket::status)
                .default_sort(SubtitleTicket::due_on, Direction::Desc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.list((
                SubtitleTicket::title,
                SubtitleTicket::tier,
                SubtitleTicket::points,
                SubtitleTicket::group_id,
                SubtitleTicket::urgent,
                SubtitleTicket::status,
                SubtitleTicket::opened_at,
                SubtitleTicket::due_on,
            ));
            f.field(SubtitleTicket::points).filterable(true);
            f.field(SubtitleTicket::title).filterable(true);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// No subtitle: the enum with a badge; the default sort isn't a date, so the first listed date;
    /// no listed belongs-to, so the first listed switch.
    #[backroom::resource]
    impl ModelResource for BadgeTicket {
        fn options(o: &mut Options<Self>) {
            o.default_sort(BadgeTicket::points, Direction::Desc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.list((
                BadgeTicket::title,
                BadgeTicket::status,
                BadgeTicket::tier,
                BadgeTicket::opened_at,
                BadgeTicket::due_on,
                BadgeTicket::urgent,
            ));
            f.field(BadgeTicket::tier).badge([(Tier::Gold, Tone::Warning)]);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// Neither subtitle nor badge: the first listed enum and date. Numbers and text never.
    #[backroom::resource]
    impl ModelResource for PlainTicket {
        fn fields(f: &mut Fields<Self>) {
            f.list((
                PlainTicket::title,
                PlainTicket::points,
                PlainTicket::tier,
                PlainTicket::status,
                PlainTicket::opened_at,
            ));
            f.field(PlainTicket::points).filterable(true);
            f.field(PlainTicket::title).filterable(true);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[backroom::resource]
    impl ModelResource for ExplicitTicket {
        fn options(o: &mut Options<Self>) {
            o.subtitle(ExplicitTicket::status)
                .quick_filters((ExplicitTicket::points, "hot", ExplicitTicket::due_on));
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(ExplicitTicket::points).filterable(true);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn filters() -> Filters<Self> {
            filters![Filter::toggle("hot", || field(ExplicitTicket::urgent).eq(true))]
        }
    }

    #[backroom::resource]
    impl ModelResource for SingleTicket {
        fn options(o: &mut Options<Self>) {
            o.quick_filters(SingleTicket::tier);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[backroom::resource]
    impl ModelResource for NoneTicket {
        fn options(o: &mut Options<Self>) {
            o.subtitle(NoneTicket::status).quick_filters(());
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// A field only admins read and a filter only admins use: a clerk keeps the status alone.
    #[backroom::resource]
    impl ModelResource for GatedTicket {
        fn options(o: &mut Options<Self>) {
            o.quick_filters((GatedTicket::secret, "vip", GatedTicket::status));
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(GatedTicket::secret).filterable(true).read_roles(["admin"]);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["clerk"], Ops::READ)
        }

        fn filters() -> Filters<Self> {
            filters![Filter::toggle("vip", || field(GatedTicket::tier).eq(Tier::Gold)).roles(["admin"])]
        }
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(fx::MODULE)).create()
}

/// `slug`'s manifest entry as `token` sees it.
async fn resource(app: &Application, token: &str, slug: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await;
    schema.assert_ok();
    schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = app)]
async fn inferred_quick_filters_follow_the_heuristic(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    for (slug, expected) in [
        ("toggle-tickets", json!(["hot", "stale", "size"])),
        ("subtitle-tickets", json!(["status", "due_on", "group_id"])),
        ("badge-tickets", json!(["tier", "opened_at", "urgent"])),
        ("plain-tickets", json!(["tier", "opened_at"])),
        // Zero-config lists six columns, which leave the belongs-to out: the switch fills in.
        ("bare-tickets", json!(["status", "opened_at", "urgent"])),
    ] {
        assert_eq!(resource(&app, &admin, slug).await["quick_filters"], expected, "{slug}");
    }
    let bare = resource(&app, &admin, "bare-tickets").await;
    let group = bare["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "group_id")
        .expect("group_id");
    assert!(group["x-admin"]["relation"].is_object(), "{group}");
    assert!(group["x-admin"].get("show_in_list").is_none(), "{group}");
}

#[laravel::test(app = app)]
async fn declared_quick_filters_keep_their_order(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    for (slug, expected) in [
        ("explicit-tickets", json!(["points", "hot", "due_on"])),
        ("single-tickets", json!(["tier"])),
        ("none-tickets", json!([])),
        ("gated-tickets", json!(["secret", "vip", "status"])),
    ] {
        assert_eq!(resource(&app, &admin, slug).await["quick_filters"], expected, "{slug}");
    }
}

#[laravel::test(app = app)]
async fn a_viewer_loses_the_ones_they_cant_use_without_a_stand_in(app: Application) {
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let gated = resource(&app, &clerk, "gated-tickets").await;
    assert_eq!(gated["quick_filters"], json!(["status"]), "{gated}");
    // Other filterable fields stay in the menu: nothing fills the empty slots.
    assert!(
        gated["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .any(|field| field["x-admin"]["name"] == "due_on" && field["x-admin"]["filter_operators"].is_array()),
        "{gated}"
    );
}

#[laravel::test(app = app)]
async fn inspect_marks_inferred_quick_filters(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let inferred = backroom::inspect::inspect(
        &runtime,
        "subtitle-tickets",
        backroom::inspect::parse_actor("human:admin").expect("actor"),
    )
    .await
    .expect("report");
    assert_eq!(
        inferred["lists"]["quick_filters"],
        json!([
            { "name": "status", "inferred": true },
            { "name": "due_on", "inferred": true },
            { "name": "group_id", "inferred": true },
        ])
    );
    let text = backroom::inspect::render(&inferred);
    assert!(
        text.contains("quick filters status (inferred), due_on (inferred), group_id (inferred)"),
        "{text}"
    );

    let declared = backroom::inspect::inspect(
        &runtime,
        "gated-tickets",
        backroom::inspect::parse_actor("human:clerk").expect("actor"),
    )
    .await
    .expect("report");
    let text = backroom::inspect::render(&declared);
    assert!(text.contains("quick filters status\n"), "{text}");
    let none = backroom::inspect::inspect(
        &runtime,
        "none-tickets",
        backroom::inspect::parse_actor("human:admin").expect("actor"),
    )
    .await
    .expect("report");
    assert!(backroom::inspect::render(&none).contains("quick filters none\n"));
}

#[laravel::test(app = app)]
async fn eject_leaves_inferred_quick_filters_out(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let source =
        backroom::eject::eject(runtime.resource("bare-tickets").expect("bare-tickets").as_ref()).expect("source");
    assert!(source.contains("impl ModelResource for BareTicket {"), "{source}");
    assert!(!source.contains(".quick_filters("), "{source}");
}

// --- Boot ------------------------------------------------------------------------------------------

mod bad {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "quick_tickets")]
    #[derive(Admin)]
    pub struct BadTicket {
        pub id: i64,
        pub title: String,
        pub urgent: bool,
    }

    #[backroom::resource]
    impl ModelResource for BadTicket {
        fn options(o: &mut Options<Self>) {
            o.quick_filters(("nope", BadTicket::title, "nope"));
        }
    }
}

#[tokio::test]
async fn boot_refuses_unknown_unfilterable_and_repeated_names() {
    let error = common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(BackroomPanel::new("main").discover(bad::MODULE));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    let at = "backroom panel `main`: resource `bad-tickets`";
    let expected = format!(
        "booting `backroom::BackroomPanel` failed: backroom boot failed with 3 configuration problems:\n  \
         1. {at}: quick filter `nope` isn't a field or a named filter; name a filterable field or a filter from `filters()`\n  \
         2. {at}: quick filter `title`: the field isn't filterable; add `.filterable(true)` or leave it out\n  \
         3. {at}: quick filter `nope` is named twice"
    );
    assert_eq!(error, expected);
}
