//! `then_sort`: the default sort's tie-breakers. Each term keeps its direction and null
//! placement, a field's `sort_by` columns expand in place, and the key comes once, last. A sort
//! the request or a view names has none; a caller who can't read a tie-breaker gets the order
//! without it; cursors never follow a list sorted this way, and its export reads offset chunks.

use crate::common;

use backroom::Sort;
use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use laravel::db::Values;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

/// The resources the requests use (the boot cases below are their own modules).
mod live {
    use super::*;

    /// Provider, then placement from the highest, then note with `NULL`s last.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct Slot {
        pub id: i64,
        pub provider: String,
        pub placement: i64,
        pub note: Option<String>,
        pub secret: i64,
        pub label: String,
    }

    #[backroom::resource]
    impl ModelResource for Slot {
        fn options(o: &mut Options<Self>) {
            o.default_sort(Slot::provider, Direction::Asc)
                .then_sort(Slot::placement, Direction::Desc)
                .then_sort(Slot::note, Direction::Asc)
                .search((Slot::label,));
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Slot::provider).sortable(true);
            f.field(Slot::note).nulls_last();
        }

        fn views() -> Views<Self> {
            views![View::new("by_placement", "By placement").sort(Slot::placement, Direction::Asc)]
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["viewer"], Ops::READ | Ops::EXPORT)
        }
    }

    /// The providers as an enum, so a list may group by them.
    #[derive(
        Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
    )]
    #[serde(rename_all = "snake_case")]
    pub enum Provider {
        A,
        B,
    }

    /// The slots grouped by provider: inside a group, the tie-breakers order the rows.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct GroupSlot {
        pub id: i64,
        pub provider: Provider,
        pub placement: i64,
        pub note: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for GroupSlot {
        fn options(o: &mut Options<Self>) {
            o.default_sort(GroupSlot::provider, Direction::Asc)
                .then_sort(GroupSlot::placement, Direction::Desc)
                .then_sort(GroupSlot::note, Direction::Asc);
            o.group_by((GroupSlot::provider,));
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(GroupSlot::provider).sortable(true).filterable(true);
            f.field(GroupSlot::note).nulls_last();
        }
    }

    /// A tie-breaker only admins read.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct SecretSlot {
        pub id: i64,
        pub provider: String,
        pub secret: i64,
    }

    #[backroom::resource]
    impl ModelResource for SecretSlot {
        fn options(o: &mut Options<Self>) {
            o.default_sort(SecretSlot::provider, Direction::Asc)
                .then_sort(SecretSlot::secret, Direction::Asc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(SecretSlot::provider).sortable(true);
            f.field(SecretSlot::secret).read_roles(["admin"]);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["viewer"], Ops::READ | Ops::EXPORT)
        }
    }

    /// The key as a tie-breaker, in its own direction.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct KeyedSlot {
        pub id: i64,
        pub provider: String,
    }

    #[backroom::resource]
    impl ModelResource for KeyedSlot {
        fn options(o: &mut Options<Self>) {
            o.default_sort(KeyedSlot::provider, Direction::Desc)
                .then_sort(KeyedSlot::id, Direction::Asc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(KeyedSlot::provider).sortable(true);
        }
    }

    /// A tie-breaker whose `sort_by` expands to placement and the key.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct LabelSlot {
        pub id: i64,
        pub provider: String,
        pub placement: i64,
        pub label: String,
    }

    #[backroom::resource]
    impl ModelResource for LabelSlot {
        fn options(o: &mut Options<Self>) {
            o.default_sort(LabelSlot::provider, Direction::Asc)
                .then_sort(LabelSlot::label, Direction::Desc);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(LabelSlot::provider).sortable(true);
            f.field(LabelSlot::label).sort_by((LabelSlot::placement, LabelSlot::id));
        }
    }

    /// A large table: the tie-breaker orders the default list but isn't a sort to pick.
    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct BigSlot {
        pub id: i64,
        pub provider: String,
        pub placement: i64,
    }

    #[backroom::resource]
    impl ModelResource for BigSlot {
        fn options(o: &mut Options<Self>) {
            o.large_table()
                .default_sort(BigSlot::provider, Direction::Asc)
                .then_sort(BigSlot::placement, Direction::Asc);
        }
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(concat!(module_path!(), "::live"))
            .resource(Declared::<live::Slot>::new(
                "declared-slots",
                vec![Sort::asc("provider"), Sort::asc("placement")],
                false,
                "secret",
            ))
            .resource(Declared::<live::Slot>::new(
                "declared-primary",
                vec![Sort::asc("placement")],
                true,
                "secret",
            ))
            .resource(Declared::<charted::ChartSlot>::new(
                "charted-slots",
                vec![Sort::asc("provider")],
                true,
                "secret",
            ))
            .dashboard(|d| d.widget(undeclared_order).widget(declared_order).rest()),
    )
    .create()
}

/// A model only the hand-written `charted-slots` serves (outside discovery), for the widgets.
mod charted {
    use super::*;

    #[model(table = "m72d_slots")]
    #[derive(Admin)]
    pub struct ChartSlot {
        pub id: i64,
        pub provider: String,
        pub placement: i64,
        pub note: Option<String>,
        pub secret: i64,
        pub label: String,
    }
}

use charted::ChartSlot;

/// The slots by `placement`, whose order uses `secret`, which it doesn't declare.
#[backroom::widget(roles("admin"), reads(ChartSlot::id, ChartSlot::placement))]
async fn undeclared_order(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    slot_rows(ctx, &q).await
}

/// The same, declaring every column the order uses.
#[backroom::widget(roles("admin"), reads(ChartSlot::id, ChartSlot::placement, ChartSlot::secret))]
async fn declared_order(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    slot_rows(ctx, &q).await
}

async fn slot_rows(ctx: &AdminContext, q: &WidgetQuery) -> backroom::Result<TableData> {
    let rows = q
        .data::<ChartSlot>(ctx)
        .rows(&["id", "placement"], None, Sort::asc("placement"), 10)
        .await?;
    Ok(TableData::new().text("Id").rows(
        rows.iter()
            .map(|row| cells![row.get(ChartSlot::id).map(|id| id.to_string())]),
    ))
}

/// A hand-written resource whose `placement` declares it reads `placement` while its order uses
/// another column (`secret`, which only admins read, or the redacted `note`).
struct Declared<M: laravel::model::Model = live::Slot> {
    slug: &'static str,
    sorts: Vec<Sort>,
    sortable: bool,
    orders_by: &'static str,
    store: ModelStore<M>,
}

impl<M: laravel::model::Model> Declared<M> {
    fn new(slug: &'static str, sorts: Vec<Sort>, sortable: bool, orders_by: &'static str) -> Self {
        Self {
            slug,
            sorts,
            sortable,
            orders_by,
            store: ModelStore::read_only(Self::fields(sortable, orders_by)),
        }
    }

    fn fields(sortable: bool, orders_by: &str) -> Vec<FieldDef> {
        let mut provider = FieldDef::new("provider", FieldType::String);
        provider.sortable = true;
        let mut placement = FieldDef::new("placement", FieldType::Integer);
        placement.sortable = sortable;
        placement.sort_reads = vec!["placement".to_owned()];
        placement.sort_order = vec![orders_by.to_owned()];
        let mut secret = FieldDef::new("secret", FieldType::Integer);
        secret.read_roles = vec!["admin".to_owned()];
        let mut note = FieldDef::new("note", FieldType::String).nullable();
        note.redact_in_audit = true;
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            provider,
            placement,
            secret,
            note,
        ]
    }
}

impl<M: laravel::model::Model> Resource for Declared<M> {
    type Store = ModelStore<M>;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Declared"
    }
    fn plural_label(&self) -> &'static str {
        "Declared"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields(self.sortable, self.orders_by)
    }
    fn default_sort(&self) -> Option<Sort> {
        self.sorts.first().cloned()
    }
    fn default_sorts(&self) -> Vec<Sort> {
        self.sorts.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// A hand-written resource whose redacted `note` declares it reads `provider` but names no
/// order: it orders by its own column.
struct SelfOrdered {
    store: ModelStore<live::Slot>,
}

impl SelfOrdered {
    fn new() -> Self {
        Self {
            store: ModelStore::read_only(Self::fields()),
        }
    }

    fn fields() -> Vec<FieldDef> {
        let mut provider = FieldDef::new("provider", FieldType::String);
        provider.sortable = true;
        let mut note = FieldDef::new("note", FieldType::String).nullable();
        note.sortable = true;
        note.redact_in_audit = true;
        note.sort_reads = vec!["provider".to_owned()];
        vec![FieldDef::new("id", FieldType::Integer).read_only(), provider, note]
    }
}

impl Resource for SelfOrdered {
    type Store = ModelStore<live::Slot>;

    fn slug(&self) -> &'static str {
        "self-ordered"
    }
    fn label(&self) -> &'static str {
        "Self-ordered"
    }
    fn plural_label(&self) -> &'static str {
        "Self-ordered"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// Six slots: provider, placement, note, secret.
const SLOTS: [(i64, &str, i64, Option<&str>, i64); 6] = [
    (1, "b", 1, None, 3),
    (2, "a", 1, Some("n2"), 2),
    (3, "a", 2, None, 1),
    (4, "a", 2, Some("n1"), 9),
    (5, "b", 1, Some("n0"), 1),
    (6, "a", 2, Some("n1"), 0),
];

async fn seed(app: &Application) {
    let rows = SLOTS
        .iter()
        .map(|(id, provider, placement, note, secret)| {
            Values::new()
                .set("id", *id)
                .set("provider", (*provider).to_owned())
                .set("placement", *placement)
                .set("note", note.map(str::to_owned))
                .set("secret", *secret)
                .set("label", "slot".to_owned())
        })
        .collect();
    app.scope(async move || common::insert_rows("m72d_slots", rows).await)
        .await
        .expect("seed");
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn viewer(app: &Application) -> String {
    common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await
}

async fn get(app: &Application, token: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(token).await
}

/// The ids of a list reply, in order.
fn ids(reply: &Value) -> Vec<i64> {
    reply["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect()
}

async fn listed(app: &Application, token: &str, path: &str) -> Vec<i64> {
    let response = get(app, token, path).await;
    response.assert_ok();
    ids(&response.json())
}

/// Each term in its direction, `NULL`s where the field puts them, ties by the key in the default
/// sort's direction.
#[laravel::test(app = app)]
async fn the_default_sort_breaks_ties_term_by_term(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(listed(&app, &token, "/resources/slots").await, [4, 6, 3, 2, 5, 1]);
    // The schema names only the first term.
    let manifest = get(&app, &token, "/schema").await.json();
    let slots = manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "slots")
        .cloned()
        .expect("slots");
    assert_eq!(slots["default_sort"], "provider");
}

/// A sort the request names, or a view's, orders by its one column and the key.
#[laravel::test(app = app)]
async fn an_explicit_or_view_sort_has_no_tie_breakers(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        listed(&app, &token, "/resources/slots?sort=provider").await,
        [2, 3, 4, 6, 1, 5]
    );
    assert_eq!(
        listed(&app, &token, "/resources/slots?view=by_placement").await,
        [1, 2, 5, 3, 4, 6]
    );
}

/// The key as a tie-breaker keeps its own direction and isn't added again; a `sort_by`
/// tie-breaker expands to its columns, in the term's direction.
#[laravel::test(app = app)]
async fn the_key_and_sort_by_columns_order_in_place(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(listed(&app, &token, "/resources/keyed-slots").await, [1, 5, 2, 3, 4, 6]);
    assert_eq!(listed(&app, &token, "/resources/label-slots").await, [6, 4, 3, 2, 5, 1]);
}

/// A caller who can't read a tie-breaker gets the order without it: rows tied on the provider
/// come by the key, so their order tells nothing about the hidden column.
#[laravel::test(app = app)]
async fn an_unreadable_tie_breaker_is_left_out(app: Application) {
    seed(&app).await;
    assert_eq!(
        listed(&app, &admin(&app).await, "/resources/secret-slots").await,
        [6, 3, 2, 4, 5, 1]
    );
    assert_eq!(
        listed(&app, &viewer(&app).await, "/resources/secret-slots").await,
        [2, 3, 4, 6, 1, 5]
    );
}

/// A tie-breaker is read by the columns its SQL orders by, not only the ones it declares: a
/// viewer who can't read `secret` gets the key order, the admin the `secret` order.
#[laravel::test(app = app)]
async fn a_tie_breaker_needs_every_column_its_order_uses(app: Application) {
    seed(&app).await;
    assert_eq!(
        listed(&app, &admin(&app).await, "/resources/declared-slots").await,
        [6, 3, 2, 4, 5, 1]
    );
    assert_eq!(
        listed(&app, &viewer(&app).await, "/resources/declared-slots").await,
        [2, 3, 4, 6, 1, 5]
    );
}

/// A primary sort is read by the columns its SQL orders by too: a viewer who can't read `secret`
/// gets the key order (newest first) instead of the default `secret` order, and can't ask for it.
#[laravel::test(app = app)]
async fn a_primary_sort_needs_every_column_its_order_uses(app: Application) {
    seed(&app).await;
    let admin = admin(&app).await;
    assert_eq!(
        listed(&app, &admin, "/resources/declared-primary").await,
        [6, 3, 5, 2, 1, 4]
    );
    assert_eq!(
        listed(&app, &admin, "/resources/declared-primary?sort=placement").await,
        [6, 3, 5, 2, 1, 4]
    );
    let viewer = viewer(&app).await;
    assert_eq!(
        listed(&app, &viewer, "/resources/declared-primary").await,
        [6, 5, 4, 3, 2, 1]
    );
    let asked = get(&app, &viewer, "/resources/declared-primary?sort=placement").await;
    assert!(asked.status().is_client_error(), "{}", asked.text());
}

/// A widget orders its rows only by columns it declared: every one its sort's order uses.
#[laravel::test(app = app)]
async fn a_widget_declares_every_column_its_order_uses(app: Application) {
    seed(&app).await;
    let admin = admin(&app).await;
    let refused = get(&app, &admin, "/widgets/undeclared-order").await;
    assert_eq!(refused.status().as_u16(), 500, "{}", refused.text());
    let declared = get(&app, &admin, "/widgets/declared-order").await;
    declared.assert_ok();
    let ids: Vec<String> = declared.json()["data"]["data"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("rows: {}", declared.json()))
        .iter()
        .map(|row| row[0].as_str().unwrap_or_else(|| panic!("a cell: {row}")).to_owned())
        .collect();
    assert_eq!(ids, ["6", "3", "5", "2", "1", "4"], "by `secret`");
}

/// A list grouped by the default sort's column keeps the tie-breakers inside each group, page
/// by page.
#[laravel::test(app = app)]
async fn a_grouped_list_keeps_the_tie_breakers(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        listed(&app, &token, "/resources/group-slots?group_by=provider").await,
        [4, 6, 3, 2, 5, 1]
    );
    let mut paged = Vec::new();
    for page in 1..=3 {
        paged.extend(
            listed(
                &app,
                &token,
                &format!("/resources/group-slots?group_by=provider&per_page=2&page={page}"),
            )
            .await,
        );
    }
    assert_eq!(paged, [4, 6, 3, 2, 5, 1]);
}

/// A list's `?q=` keeps the default order and its tie-breakers; global search orders its hits by
/// the newest key instead.
#[laravel::test(app = app)]
async fn a_list_search_keeps_the_tie_breakers_and_global_search_doesnt(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        listed(&app, &token, "/resources/slots?q=slot").await,
        [4, 6, 3, 2, 5, 1]
    );
    let hits = get(&app, &token, "/search?q=slot").await;
    hits.assert_ok();
    let found: Vec<i64> = hits.json()["data"]
        .as_array()
        .expect("hits")
        .iter()
        .filter(|hit| hit["resource"] == "slots")
        .map(|hit| hit["id"].as_i64().expect("an id"))
        .collect();
    assert!(!found.is_empty(), "{}", hits.json());
    let mut newest = found.clone();
    newest.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(found, newest, "newest keys first");
}

/// A list sorted with tie-breakers hands out no cursor and takes none; its explicit single-column
/// sort still does.
#[laravel::test(app = app)]
async fn cursors_never_follow_tie_breakers(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    let defaulted = get(&app, &token, "/resources/slots?count=false&per_page=2").await;
    defaulted.assert_ok();
    assert!(defaulted.json()["next_cursor"].is_null(), "{}", defaulted.json());
    let explicit = get(&app, &token, "/resources/slots?count=false&per_page=2&sort=provider").await;
    explicit.assert_ok();
    let cursor = explicit.json()["next_cursor"]
        .as_str()
        .expect("a single-column sort's cursor")
        .to_owned();
    let refused = get(
        &app,
        &token,
        &format!("/resources/slots?count=false&per_page=2&cursor={cursor}"),
    )
    .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(
        refused.json()["error"]["fields"].get("cursor").is_some(),
        "{}",
        refused.json()
    );
}

/// On a large table the tie-breaker orders the default list, but a person can't sort by it.
#[laravel::test(app = app)]
async fn a_large_tables_tie_breaker_isnt_a_sort_to_pick(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(listed(&app, &token, "/resources/big-slots").await, [2, 3, 4, 6, 1, 5]);
    let picked = get(&app, &token, "/resources/big-slots?sort=placement").await;
    assert!(picked.status().is_client_error(), "{}", picked.text());
}

/// An export over several chunks writes every row once, in the list's order.
#[laravel::test(app = app)]
async fn a_multi_chunk_export_keeps_the_order(app: Application) {
    let count = 1_234_i64;
    let rows = (1..=count)
        .map(|id| {
            Values::new()
                .set("id", id)
                .set("provider", format!("p{}", id % 3))
                .set("placement", id % 7)
                .set("note", (id % 5 != 0).then(|| format!("n{}", id % 4)))
                .set("secret", id % 11)
                .set("label", "x".to_owned())
        })
        .collect();
    app.scope(async move || common::insert_rows("m72d_slots", rows).await)
        .await
        .expect("seed");
    let mut expected: Vec<(String, i64, Option<String>, i64)> = (1..=count)
        .map(|id| {
            (
                format!("p{}", id % 3),
                id % 7,
                (id % 5 != 0).then(|| format!("n{}", id % 4)),
                id,
            )
        })
        .collect();
    expected.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.cmp(&a.1))
            .then(match (&a.2, &b.2) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(x), Some(y)) => x.cmp(y),
            })
            .then(a.3.cmp(&b.3))
    });
    let expected: Vec<i64> = expected.into_iter().map(|row| row.3).collect();
    let token = admin(&app).await;
    let response = get(&app, &token, "/resources/slots/export?format=jsonl&fields=id").await;
    response.assert_ok();
    let exported: Vec<i64> = response
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("a JSON line")["id"]
                .as_i64()
                .expect("an id")
        })
        .collect();
    assert_eq!(exported.len(), expected.len());
    assert!(exported == expected, "the export follows the list's order");
}

// --- boot refusals --------------------------------------------------------------------------------

macro_rules! case {
    ($module:ident, |$o:ident| $options:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            #[model(table = "m72d_slots")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub provider: String,
                pub placement: i64,
                pub note: Option<String>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn options($o: &mut Options<Self>) $options

                #[allow(unused_variables)]
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

case!(
    early,
    |o| {
        o.then_sort(Row::placement, Direction::Asc)
            .default_sort(Row::provider, Direction::Asc);
    },
    |f| {
        f.field(Row::provider).sortable(true);
    }
);
case!(
    twice,
    |o| {
        o.default_sort(Row::provider, Direction::Asc)
            .then_sort(Row::placement, Direction::Asc)
            .then_sort(Row::provider, Direction::Desc);
    },
    |f| {
        f.field(Row::provider).sortable(true);
    }
);
case!(
    redacted,
    |o| {
        o.default_sort(Row::provider, Direction::Asc)
            .then_sort(Row::note, Direction::Asc);
    },
    |f| {
        f.field(Row::provider).sortable(true);
        f.field(Row::note).redact();
    }
);
case!(
    removed,
    |o| {
        o.default_sort(Row::provider, Direction::Asc)
            .then_sort(Row::note, Direction::Asc);
    },
    |f| {
        f.field(Row::provider).sortable(true);
        f.remove(Row::note);
    }
);

case!(
    positioned,
    |o| {
        o.reorderable(Row::placement);
        o.default_sort(Row::placement, Direction::Asc)
            .then_sort(Row::provider, Direction::Asc);
    },
    |f| {
        f.field(Row::provider).sortable(true);
    }
);

/// A hand-written resource whose `default_sorts` are `sorts`.
struct Sorted {
    slug: &'static str,
    sorts: Vec<Sort>,
    store: ModelStore<common::Article>,
}

impl Sorted {
    fn new(slug: &'static str, sorts: Vec<Sort>) -> Self {
        Self {
            slug,
            sorts,
            store: ModelStore::read_only(Self::fields()),
        }
    }

    fn fields() -> Vec<FieldDef> {
        let mut title = FieldDef::new("title", FieldType::String);
        title.sortable = true;
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            title,
            FieldDef::new("internal_notes", FieldType::RawJson).nullable(),
        ]
    }
}

impl Resource for Sorted {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Sorted"
    }
    fn plural_label(&self) -> &'static str {
        "Sorted"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields()
    }
    fn default_sort(&self) -> Option<Sort> {
        Some(Sort::asc("title"))
    }
    fn default_sorts(&self) -> Vec<Sort> {
        self.sorts.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m72d-sort").admin_roles(["admin"])
}

async fn refused(panel: BackroomPanel) -> String {
    boot_app(panel)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

#[laravel::test]
async fn tie_breakers_that_cant_order_are_boot_errors() {
    for (case, why) in [
        (here!(early), "call it after `o.default_sort(..)`"),
        (here!(twice), "names `provider` twice"),
        (here!(redacted), "tie-breaker `note` is redacted or write-only"),
        (here!(removed), "tie-breaker `note` must be a field"),
        (here!(positioned), "is the reorder position `placement`"),
    ] {
        let error = refused(panel().discover(case)).await;
        assert!(error.contains(why), "{case}: expected `{why}` in: {error}");
    }
    let error = refused(panel().resource(Sorted::new("first", vec![Sort::asc("id"), Sort::asc("title")]))).await;
    assert!(error.contains("must start with `default_sort()`"), "{error}");
    let error = refused(panel().resource(Sorted::new(
        "json",
        vec![Sort::asc("title"), Sort::asc("internal_notes")],
    )))
    .await;
    assert!(error.contains("isn't a column a list can order by"), "{error}");
    // An order that uses a redacted column, declared or not, primary or tie-breaker.
    for (slug, sorts, sortable) in [
        ("sealed-tie", vec![Sort::asc("provider"), Sort::asc("placement")], false),
        ("sealed-primary", vec![Sort::asc("placement")], true),
    ] {
        let error = refused(panel().resource(Declared::<live::Slot>::new(slug, sorts, sortable, "note"))).await;
        assert!(
            error.contains("field `placement` sorts by `note`, which isn't a readable, unredacted field"),
            "{slug}: {error}"
        );
    }
    // An order that names no columns orders by the field itself, whatever it declares it reads.
    let error = refused(panel().resource(SelfOrdered::new())).await;
    assert!(
        error.contains("field `note` sorts by `note`, which isn't a readable, unredacted field"),
        "{error}"
    );
    boot_app(panel().resource(Sorted::new("fine", vec![Sort::asc("title"), Sort::desc("id")])))
        .create()
        .boot()
        .await
        .expect("boots");
}
