//! The relation plan and its SQL, pinned by results (not SQL
//! shape) on the query-shape fixtures in `m16_fixtures`: target sets (display, values, eligible), readability,
//! both renderings of every reader, opaque isolation, self-relations, the many-keys window, sums,
//! `NOT EXISTS` with null keys, and the alias allocator. Runs on SQLite; the suite has no
//! PostgreSQL harness yet.

use crate::common;
use crate::m16_fixtures;

use backroom::PanelRuntime;
use backroom::prelude::*;
use backroom::relations::probe::{self, Probed, Read};
use backroom::security::FilterExpr;
use laravel::db::Values;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

fn actor(kind: ActorKind, roles: &[&str]) -> Actor {
    Actor::new("user:test", kind).roles(roles.iter().copied())
}

fn person(rt: &PanelRuntime, role: &str) -> AdminContext {
    rt.context(actor(ActorKind::Human, &[role]), Surface::Api, "t")
}

fn agent(rt: &PanelRuntime, role: &str) -> AdminContext {
    rt.context(actor(ActorKind::Agent, &[role]), Surface::Mcp, "t")
}

fn trashed() -> Timestamp {
    "2025-01-01T00:00:00Z".parse().expect("timestamp")
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

fn keys(keys: &[i64]) -> Vec<Value> {
    keys.iter().copied().map(Value::from).collect()
}

/// `{"1": value, ..}` from pairs.
fn map(pairs: &[(i64, Value)]) -> std::collections::BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.clone()))
        .collect()
}

/// suppliers ← goods ← orders:
///
/// | supplier | region | | good | stock | hidden | supplier | trashed |
/// | 1 Acme | north | | 1 Anvil | 5 | | 1 | |
/// | 2 Bolt | south | | 2 Bucket | 7 | | 1 | |
/// | 3 Hidden Co | secret | | 3 Cloak | 100 | yes | 1 | |
/// | 4 Empty Ltd | north | | 4 Drill | 3 | | 2 | |
/// | 5 Trashed Inc (trashed) | north | | 5 Engine | 11 | | 3 | |
/// | | | | 6 Fan | 2 | | 5 | |
/// | | | | 7 Gear | 4 | | 2 | yes |
/// | | | | 8 Hose | 1 | | — | |
///
/// Orders 1–8 point at goods 1, 3, 4, 5, 6, 7, none, 8.
async fn seed_orders() {
    let supplier = |name: &str, region: &str, deleted: bool| {
        Values::new()
            .set("name", name.to_owned())
            .set("region", region.to_owned())
            .set("deleted_at", deleted.then(trashed))
    };
    insert(
        "m16_suppliers",
        vec![
            supplier("Acme", "north", false),
            supplier("Bolt", "south", false),
            supplier("Hidden Co", "secret", false),
            supplier("Empty Ltd", "north", false),
            supplier("Trashed Inc", "north", true),
        ],
    )
    .await;
    let good = |name: &str, stock: i64, hidden: bool, supplier: Option<i64>, deleted: bool| {
        Values::new()
            .set("name", name.to_owned())
            .set("code", name[..1].to_owned())
            .set("stock", stock)
            .set("hidden", hidden)
            .set("supplier_id", supplier)
            .set("deleted_at", deleted.then(trashed))
    };
    insert(
        "m16_goods",
        vec![
            good("Anvil", 5, false, Some(1), false),
            good("Bucket", 7, false, Some(1), false),
            good("Cloak", 100, true, Some(1), false),
            good("Drill", 3, false, Some(2), false),
            good("Engine", 11, false, Some(3), false),
            good("Fan", 2, false, Some(5), false),
            good("Gear", 4, false, Some(2), true),
            good("Hose", 1, false, None, false),
        ],
    )
    .await;
    let orders = [Some(1), Some(3), Some(4), Some(5), Some(6), Some(7), None, Some(8)]
        .into_iter()
        .enumerate()
        .map(|(index, good)| {
            Values::new()
                .set("number", format!("O-{}", index + 1))
                .set("good_id", good)
        })
        .collect();
    insert("m16_orders", orders).await;
}

/// Labels: 1 red (tenant 1, featured, 3), 2 blue (tenant 1, 5), 3 green (tenant 2, featured, 7).
/// `doc_label` rows carry the *other* tenant on purpose: doc 1 has labels 1, 2, 3 with pivot
/// tenants 2, 2, 1; doc 2 has label 3 with pivot tenant 1; doc 3 has none.
async fn seed_docs() {
    insert(
        "m16_docs",
        ["Doc one", "Doc two", "Doc three"]
            .iter()
            .map(|title| Values::new().set("title", (*title).to_owned()))
            .collect(),
    )
    .await;
    let label = |name: &str, tenant: i64, featured: bool, weight: i64| {
        Values::new()
            .set("name", name.to_owned())
            .set("tenant_id", tenant)
            .set("featured", featured)
            .set("weight", weight)
    };
    insert(
        "m16_labels",
        vec![
            label("red", 1, true, 3),
            label("blue", 1, false, 5),
            label("green", 2, true, 7),
        ],
    )
    .await;
    let link = |doc: i64, label: i64, tenant: i64| {
        Values::new()
            .set("doc_id", doc)
            .set("label_id", label)
            .set("tenant_id", tenant)
    };
    insert(
        "doc_label",
        vec![link(1, 1, 2), link(1, 2, 2), link(1, 3, 1), link(2, 3, 1)],
    )
    .await;
}

/// Notes 1–5 (3 hidden); links 1→2, 1→3, 1→4, 1→5, 2→1, 4→1, 4→2. `max_items` is 2.
async fn seed_notes() {
    insert(
        "m16_notes",
        (1..=5)
            .map(|id| Values::new().set("title", format!("Note {id}")).set("hidden", id == 3))
            .collect(),
    )
    .await;
    let links = [(1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (4, 1), (4, 2)];
    insert(
        "note_links",
        links
            .iter()
            .map(|(note, linked)| Values::new().set("note_id", *note).set("linked_id", *linked))
            .collect(),
    )
    .await;
}

async fn runtime(app: &Application) -> PanelRuntime {
    app.resolve::<backroom::PanelRegistry>().await.default_panel().clone()
}

// --- No plan, no field ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn r3_unreadable_columns_or_an_unlistable_target_mean_no_plan(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        let planned = async |ctx: &AdminContext, slug: &str, field: &str, read: Read| {
            probe::planned(&rt, ctx, slug, field, read).await.expect("plan")
        };
        let admin = person(&rt, "admin");
        let staff = person(&rt, "staff");
        let nolist = person(&rt, "nolist");
        let bot = agent(&rt, "staff");

        assert!(planned(&admin, "orders", "good_code", Read::Values).await);
        assert!(
            !planned(&staff, "orders", "good_code", Read::Values).await,
            "`goods.code` is admin-only: the via column isn't readable"
        );
        assert!(planned(&staff, "orders", "good_name", Read::Values).await);
        assert!(
            !planned(&bot, "orders", "good_name", Read::Values).await,
            "the target column is human-only"
        );
        assert!(
            planned(&bot, "orders", "supplier_name", Read::Values).await,
            "the key, every FK crossed and the shown column are agent-readable"
        );
        assert!(
            !planned(&nolist, "orders", "good_name", Read::Values).await,
            "the target denies `Op::List`"
        );
        assert!(!planned(&nolist, "suppliers", "goods", Read::Display).await);
        assert!(
            planned(&nolist, "docs", "labels", Read::Eligible).await,
            "labels scope `List` and `Get` for nolist"
        );
        assert!(
            !planned(&bot, "docs", "label_weight", Read::Display).await,
            "the field itself is human-only"
        );
        assert!(planned(&bot, "docs", "label_count", Read::Display).await);

        // Readability, recursively, on a predicate's inner clause.
        let hidden = FilterExpr::eq("code", "A");
        assert!(
            probe::having(&rt, &staff, "orders", "good_name", false, Some(hidden.clone()))
                .await
                .expect("having")
                .is_none(),
            "an inner clause on an unreadable column leaves no plan"
        );
        assert!(
            probe::having(&rt, &admin, "orders", "good_name", false, Some(hidden))
                .await
                .expect("having")
                .is_some()
        );
    })
    .await;
}

// --- Display, values and eligible sets --------------------------------------------------------------

#[laravel::test(app = app)]
async fn via_values_follow_the_display_set_and_row_103(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let fks = keys(&[1, 3, 4, 5, 6, 7, 8, 99]);
        let values = async |role: &str, read: Read| {
            probe::values(&rt, &person(&rt, role), "orders", "good_name", read, &fks)
                .await
                .expect("values")
                .expect("planned")
                .values
        };
        let staff = map(&[
            (1, json!("Anvil")),
            (4, json!("Drill")),
            (5, json!("Engine")),
            (6, json!("Fan")),
            (8, json!("Hose")),
        ]);
        assert_eq!(
            values("staff", Read::Values).await,
            staff,
            "the hidden good (3), the trashed good (7) and a nonexistent key (99) are absent alike"
        );
        let mut keeper = staff.clone();
        keeper.insert("7".into(), json!("Gear"));
        assert_eq!(
            values("keeper", Read::Values).await,
            keeper,
            "via values show a trashed target to an actor with trash access"
        );
        assert_eq!(
            values("keeper", Read::Display).await,
            staff,
            "every other reader is live only"
        );
        assert_eq!(
            values("keeper", Read::Eligible).await,
            staff,
            "eligible sets are live only"
        );
        let mut admin = keeper.clone();
        admin.insert("3".into(), json!("Cloak"));
        assert_eq!(values("admin", Read::Values).await, admin);
    })
    .await;
}

#[laravel::test(app = app)]
async fn the_eligible_set_is_list_and_get(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_docs().await;
        let staff = person(&rt, "staff");
        let read = async |read: Read| {
            probe::values(&rt, &staff, "docs", "labels", read, &keys(&[1, 2, 3]))
                .await
                .expect("values")
                .expect("planned")
                .values
        };
        assert_eq!(
            read(Read::Display).await,
            map(&[(1, json!([1, 2])), (2, json!([])), (3, json!([]))]),
            "display: `List` (tenant 1)"
        );
        assert_eq!(
            read(Read::Eligible).await,
            map(&[(1, json!([1])), (2, json!([])), (3, json!([]))]),
            "eligible: `List` ∩ `Get` (no blue)"
        );
    })
    .await;
}

// --- One hop and two hops ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn two_hop_via_values_are_keyed_by_the_first_hop_key(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let goods = keys(&[1, 3, 4, 5, 6, 7, 8]);
        let values = async |role: &str| {
            probe::values(&rt, &person(&rt, role), "orders", "supplier_name", Read::Values, &goods)
                .await
                .expect("values")
                .expect("planned")
                .values
        };
        assert_eq!(
            values("staff").await,
            map(&[(1, json!("Acme")), (4, json!("Bolt"))]),
            "hidden good 3, secret supplier (5), trashed supplier (6), trashed good 7, no supplier (8)"
        );
        assert_eq!(
            values("keeper").await,
            map(&[
                (1, json!("Acme")),
                (4, json!("Bolt")),
                (6, json!("Trashed Inc")),
                (7, json!("Bolt")),
            ])
        );
    })
    .await;
}

#[laravel::test(app = app)]
async fn a_two_hop_search_returns_orders_through_first_hop_keys(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let search = async |role: &str, field: &str, term: &str| {
            probe::search(&rt, &person(&rt, role), "orders", field, term)
                .await
                .expect("search")
                .expect("planned")
        };
        assert_eq!(
            search("staff", "supplier_name", "acme").await,
            keys(&[1]),
            "order 2's good is hidden"
        );
        assert_eq!(search("admin", "supplier_name", "acme").await, keys(&[1, 2]));
        assert_eq!(
            search("keeper", "supplier_name", "Bolt").await,
            keys(&[3]),
            "search is live only: order 6's good is trashed"
        );
        assert_eq!(
            search("staff", "supplier_name", "Hidden").await,
            keys(&[]),
            "a secret supplier never matches"
        );
        assert_eq!(search("staff", "good_name", "fan").await, keys(&[5]));
        assert_eq!(
            search("staff", "good_name", "cloak").await,
            keys(&[]),
            "a hidden good never matches"
        );
    })
    .await;
}

#[laravel::test(app = app)]
async fn via_sorts_order_absent_targets_as_null(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let sorted = probe::sorted(&rt, &person(&rt, "staff"), "orders", "good_name", false)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(
            sorted,
            common::nulls_as_sorted_here(vec![
                (json!(2), Value::Null),
                (json!(6), Value::Null),
                (json!(7), Value::Null),
                (json!(1), json!("Anvil")),
                (json!(3), json!("Drill")),
                (json!(4), json!("Engine")),
                (json!(5), json!("Fan")),
                (json!(8), json!("Hose")),
            ])
        );
        let sorted = probe::sorted(&rt, &person(&rt, "staff"), "orders", "supplier_name", true)
            .await
            .expect("sorted")
            .expect("planned");
        let named: Vec<(Value, Value)> = sorted.into_iter().filter(|(_, name)| !name.is_null()).collect();
        assert_eq!(named, [(json!(3), json!("Bolt")), (json!(1), json!("Acme"))]);
    })
    .await;
}

// --- Aggregates -------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn batched_has_many_aggregates_fill_every_parent(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let page = keys(&[1, 2, 3, 4, 5]);
        let read = async |role: &str, field: &str| {
            probe::values(&rt, &person(&rt, role), "suppliers", field, Read::Display, &page)
                .await
                .expect("values")
                .expect("planned")
                .values
        };
        assert_eq!(
            read("staff", "goods").await,
            map(&[
                (1, json!(2)),
                (2, json!(1)),
                (3, json!(1)),
                (4, json!(0)),
                (5, json!(1))
            ]),
            "hidden and trashed goods are skipped; a supplier with no goods is 0"
        );
        assert_eq!(
            read("staff", "units").await,
            map(&[
                (1, json!(12)),
                (2, json!(3)),
                (3, json!(11)),
                (4, json!(0)),
                (5, json!(2))
            ]),
            "integer sums are JSON integers"
        );
        assert_eq!(
            read("keeper", "goods").await,
            read("staff", "goods").await,
            "counts are live only, even with trash access"
        );
        assert_eq!(
            read("admin", "goods").await,
            map(&[
                (1, json!(3)),
                (2, json!(1)),
                (3, json!(1)),
                (4, json!(0)),
                (5, json!(1))
            ])
        );
    })
    .await;
}

#[laravel::test(app = app)]
async fn a_sum_sort_orders_empty_groups_as_zero(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let staff = person(&rt, "staff");
        let units = probe::sorted(&rt, &staff, "suppliers", "units", false)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(
            units,
            [
                (json!(4), json!(0)),
                (json!(5), json!(2)),
                (json!(2), json!(3)),
                (json!(3), json!(11)),
                (json!(1), json!(12)),
            ]
        );
        let goods = probe::sorted(&rt, &staff, "suppliers", "goods", true)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(
            goods,
            [
                (json!(1), json!(2)),
                (json!(2), json!(1)),
                (json!(3), json!(1)),
                (json!(5), json!(1)),
                (json!(4), json!(0)),
            ]
        );
    })
    .await;
}

#[laravel::test(app = app)]
async fn integer_sums_are_i64_and_overflow_is_a_clean_error(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let staff = person(&rt, "staff");
        let big = |name: &str| {
            Values::new()
                .set("name", name.to_owned())
                .set("code", "Z".to_owned())
                .set("stock", i64::MAX - 1)
                .set("hidden", false)
                .set("supplier_id", Some(4_i64))
        };
        insert("m16_goods", vec![big("Huge")]).await;
        let one = probe::values(&rt, &staff, "suppliers", "units", Read::Display, &keys(&[4]))
            .await
            .expect("values")
            .expect("planned");
        assert_eq!(one.values, map(&[(4, json!(i64::MAX - 1))]), "exact as an i64");
        insert("m16_goods", vec![big("Huger")]).await;
        let overflow = probe::values(&rt, &staff, "suppliers", "units", Read::Display, &keys(&[4])).await;
        match overflow {
            Err(BackroomError::Validation { message, .. }) => {
                assert_eq!(message, "The sum is too large to show exactly.");
            }
            other => panic!("the aggregate's sum_error: {other:?}"),
        }
    })
    .await;
}

// --- Opaque operands, isolated ----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_opaque_target_scope_is_isolated_from_the_pivots_column(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_docs().await;
        let docs = keys(&[1, 2, 3]);
        let read = async |role: &str, field: &str| {
            probe::values(&rt, &person(&rt, role), "docs", field, Read::Display, &docs)
                .await
                .expect("an unqualified `tenant_id` would be ambiguous next to `doc_label.tenant_id`")
                .expect("planned")
                .values
        };
        assert_eq!(
            read("staff", "label_count").await,
            map(&[(1, json!(2)), (2, json!(0)), (3, json!(0))]),
            "the label's tenant decides, never the pivot row's"
        );
        assert_eq!(
            read("staff", "labels").await,
            map(&[(1, json!([1, 2])), (2, json!([])), (3, json!([]))])
        );
        assert_eq!(
            read("admin", "label_count").await,
            map(&[(1, json!(3)), (2, json!(1)), (3, json!(0))])
        );
        // `f.count(..).filter(Clause)` on a many relation: featured labels inside the target set.
        assert_eq!(
            read("staff", "featured_labels").await,
            map(&[(1, json!(1)), (2, json!(0)), (3, json!(0))])
        );
        assert_eq!(
            read("admin", "featured_labels").await,
            map(&[(1, json!(2)), (2, json!(1)), (3, json!(0))])
        );

        // The count, sort, predicate and field read of one relation agree.
        let staff = person(&rt, "staff");
        let sorted = probe::sorted(&rt, &staff, "docs", "label_count", true)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(
            sorted,
            [(json!(1), json!(2)), (json!(2), json!(0)), (json!(3), json!(0))]
        );
        let tagged = probe::having(&rt, &staff, "docs", "labels", false, None)
            .await
            .expect("having")
            .expect("planned");
        assert_eq!(tagged, keys(&[1]));
        let featured = probe::having(
            &rt,
            &staff,
            "docs",
            "labels",
            false,
            Some(FilterExpr::eq("featured", true)),
        )
        .await
        .expect("having")
        .expect("planned");
        assert_eq!(featured, keys(&[1]), "doc 2's featured label is another tenant's");
        let none = probe::having(
            &rt,
            &staff,
            "docs",
            "labels",
            true,
            Some(FilterExpr::eq("featured", true)),
        )
        .await
        .expect("having")
        .expect("planned");
        assert_eq!(none, keys(&[2, 3]));
    })
    .await;
}

// --- Many keys: self-relation, the window and the one-parent form ------------------------------------

#[laravel::test(app = app)]
async fn a_read_only_self_relation_with_a_scoped_target_and_the_window_probe(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_notes().await;
        let staff = person(&rt, "staff");
        let notes = keys(&[1, 2, 3, 4, 5]);
        let Probed { values, truncated, .. } = probe::values(&rt, &staff, "notes", "links", Read::Display, &notes)
            .await
            .expect("values")
            .expect("planned");
        assert_eq!(
            values,
            map(&[
                (1, json!([2, 4])),
                (2, json!([1])),
                (3, json!([])),
                (4, json!([1, 2])),
                (5, json!([])),
            ]),
            "hidden note 3 is absent; at most `max_items` (2) keys each"
        );
        assert_eq!(
            truncated,
            ["1".to_owned()].into_iter().collect(),
            "three visible links (2, 4, 5) exceed 2; exactly 2 (note 4) isn't truncated"
        );
        let counts = probe::values(&rt, &staff, "notes", "link_count", Read::Display, &notes)
            .await
            .expect("values")
            .expect("planned")
            .values;
        assert_eq!(
            counts,
            map(&[
                (1, json!(3)),
                (2, json!(1)),
                (3, json!(0)),
                (4, json!(2)),
                (5, json!(0))
            ])
        );

        assert_eq!(
            probe::one(&rt, &staff, "notes", "links", &json!(1)).await.expect("one"),
            Some((keys(&[2, 4]), true))
        );
        assert_eq!(
            probe::one(&rt, &staff, "notes", "links", &json!(4)).await.expect("one"),
            Some((keys(&[1, 2]), false))
        );
        assert_eq!(
            probe::one(&rt, &person(&rt, "admin"), "notes", "links", &json!(1))
                .await
                .expect("one"),
            Some((keys(&[2, 3]), true))
        );

        // A tab lists the parent's linked notes through the target's own list query.
        assert_eq!(
            probe::members(&rt, &staff, "notes", "links", &json!(1))
                .await
                .expect("members"),
            Some(keys(&[2, 3, 4, 5]))
        );
    })
    .await;
}

// --- Predicates and null keys ----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn negated_predicates_hold_for_null_foreign_keys(app: Application) {
    let rt = runtime(&app).await;
    app.scope(async move || {
        seed_orders().await;
        let staff = person(&rt, "staff");
        let having = async |slug: &str, field: &str, negate: bool, inner: Option<FilterExpr>| {
            probe::having(&rt, &staff, slug, field, negate, inner)
                .await
                .expect("having")
                .expect("planned")
        };
        let anvil = || Some(FilterExpr::eq("name", "Anvil"));
        assert_eq!(having("orders", "good_name", false, None).await, keys(&[1, 3, 4, 5, 8]));
        assert_eq!(
            having("orders", "good_name", true, None).await,
            keys(&[2, 6, 7]),
            "a hidden good, a trashed good and a null key"
        );
        assert_eq!(having("orders", "good_name", false, anvil()).await, keys(&[1]));
        assert_eq!(
            having("orders", "good_name", true, anvil()).await,
            keys(&[2, 3, 4, 5, 6, 7, 8]),
            "`fk IS NULL OR NOT EXISTS`: order 7 has no good at all"
        );
        assert_eq!(
            having(
                "suppliers",
                "goods",
                false,
                Some(FilterExpr::Gt {
                    col: "stock".into(),
                    val: backroom::FilterValue::Int(10),
                })
            )
            .await,
            keys(&[3]),
            "the hidden Cloak (100) doesn't count"
        );
        assert_eq!(having("suppliers", "goods", true, None).await, keys(&[4]));
    })
    .await;
}

// --- Aliases -----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_source_table_named_like_an_alias_is_never_shadowed(app: Application) {
    let rt = runtime(&app).await;
    assert_eq!(
        probe::aliases(&rt, "orders", "good_name").expect("aliases"),
        ["__br_r1"]
    );
    assert_eq!(
        probe::aliases(&rt, "orders", "supplier_name").expect("aliases"),
        ["__br_r1", "__br_r2"]
    );
    assert_eq!(
        probe::aliases(&rt, "docs", "labels").expect("aliases"),
        ["__br_r1", "__br_p1"]
    );
    assert_eq!(
        probe::aliases(&rt, "bins", "good_name").expect("aliases"),
        ["__br_r1_2"],
        "the source table is `__br_r1`"
    );
    assert_eq!(probe::aliases(&rt, "bins", "slots").expect("aliases"), ["__br_r1_2"]);
    app.scope(async move || {
        seed_orders().await;
        insert(
            "__br_r1",
            vec![
                Values::new()
                    .set("name", "First".to_owned())
                    .set("good_id", Some(1_i64)),
                Values::new()
                    .set("name", "Second".to_owned())
                    .set("good_id", Some(3_i64)),
            ],
        )
        .await;
        let slot = |name: &str, bin: i64| Values::new().set("name", name.to_owned()).set("bin_id", Some(bin));
        insert("m16_slots", vec![slot("a", 1), slot("b", 1), slot("c", 2)]).await;
        let staff = person(&rt, "staff");
        let names = probe::values(&rt, &staff, "bins", "good_name", Read::Values, &keys(&[1, 3]))
            .await
            .expect("values")
            .expect("planned")
            .values;
        assert_eq!(names, map(&[(1, json!("Anvil"))]), "good 3 is hidden");
        let slots = probe::values(&rt, &staff, "bins", "slots", Read::Display, &keys(&[1, 2]))
            .await
            .expect("values")
            .expect("planned")
            .values;
        assert_eq!(slots, map(&[(1, json!(2)), (2, json!(1))]));
        let sorted = probe::sorted(&rt, &staff, "bins", "slots", false)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(sorted, [(json!(2), json!(1)), (json!(1), json!(2))]);
        let sorted = probe::sorted(&rt, &staff, "bins", "good_name", false)
            .await
            .expect("sorted")
            .expect("planned");
        assert_eq!(
            sorted,
            common::nulls_as_sorted_here(vec![(json!(2), Value::Null), (json!(1), json!("Anvil"))])
        );
    })
    .await;
}
