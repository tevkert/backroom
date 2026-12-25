//! `ModelStore::compile` gained `alias: Option<&str>`. Every existing caller passes `None`,
//! and this pins the SQL they issue byte for byte: scopes (transparent and opaque), the trash slot,
//! filters, search, totals, counts and keyed reads.

use crate::common;
use crate::m16_fixtures;

use std::sync::{Arc, Mutex};

use backroom::prelude::*;
use backroom::security::FilterExpr;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;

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

/// The SQL every read in `reads` issues, in order.
async fn captured(app: &Application) -> Vec<String> {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            sink.lock().expect("lock").push(query.sql.clone());
        });
        let staff = runtime.context(actor(ActorKind::Human, &["staff"]), Surface::Api, "t");
        let request = {
            let mut list_request = ListRequest::default();
            list_request.search = Some("acme".into());
            list_request.filter = Some(FilterExpr::eq("featured", true));
            list_request.sort = Some("-name".into());
            list_request.per_page = Some(5);
            list_request
        };
        enforce::list(&runtime, &staff, "labels", request)
            .await
            .expect("labels");
        let request = {
            let mut list_request = ListRequest::default();
            list_request.search = Some("north".into());
            list_request.sort = Some("name".into());
            list_request
        };
        enforce::list(&runtime, &staff, "suppliers", request)
            .await
            .expect("suppliers");
        enforce::get(&runtime, &staff, "suppliers", "1").await.ok();
        enforce::count(&runtime, &staff, "goods", None).await.expect("count");
    })
    .await;
    seen.lock().expect("lock").clone()
}

#[laravel::test(app = app)]
async fn existing_callers_issue_byte_identical_sql(app: Application) {
    let sql = captured(&app).await;
    let expected: Vec<String> = [
        // An opaque scope (`tenant_id = 1`), a filter, a search and a sort.
        "select `m16_labels`.`id`, `m16_labels`.`name`, `m16_labels`.`tenant_id`, `m16_labels`.`featured`, \
         `m16_labels`.`weight` from `m16_labels` where `featured` = ? and `tenant_id` = ? and `name` like ? \
         escape '\\' order by `name` desc, `id` desc limit 6 offset 0",
        "select count(*) as `aggregate` from (select null as `aggregate_value` from `m16_labels` where `featured` = \
         ? and `tenant_id` = ? and `name` like ? escape '\\' limit 100001) as `aggregate_table`",
        // The trash slot, a transparent scope and a two-field search.
        "select `m16_suppliers`.`id`, `m16_suppliers`.`name`, `m16_suppliers`.`region`, `m16_suppliers`.`deleted_at` \
         from `m16_suppliers` where `deleted_at` is null and `region` <> ? and (`name` like ? escape '\\' or \
         `region` like ? escape '\\') order by `name` asc, `id` asc limit 26 offset 0",
        "select count(*) as `aggregate` from (select null as `aggregate_value` from `m16_suppliers` where \
         `deleted_at` is null and `region` <> ? and (`name` like ? escape '\\' or `region` like ? escape '\\') \
         limit 100001) as `aggregate_table`",
        // A keyed read inside the `Get` scope.
        "select `m16_suppliers`.`id`, `m16_suppliers`.`name`, `m16_suppliers`.`region`, `m16_suppliers`.`deleted_at` \
         from `m16_suppliers` where `deleted_at` is null and `id` = ? and `region` <> ? limit 1",
        // A plain count.
        "select count(*) as `aggregate` from `m16_goods` where `deleted_at` is null and `hidden` = ?",
    ]
    .iter()
    .map(|line| on_this_database(line))
    .collect();
    let mut expected = expected;
    if matches!(
        common::driver(),
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb
    ) {
        // Each store's first list that can continue by cursor, sorted by text, reads which of its
        // table's columns sort by their declared order (`ENUM`, `SET`): once per store.
        let catalog = "SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.columns WHERE TABLE_SCHEMA = \
                       COALESCE(?, DATABASE()) AND TABLE_NAME = ? AND DATA_TYPE IN ('enum', 'set')";
        expected.insert(2, catalog.to_owned());
        expected.insert(0, catalog.to_owned());
    }
    assert_eq!(sql, expected, "{sql:#?}");
}

/// The SQLite text of a statement as this run's database spells it: MySQL's `like`
/// escapes with a backslash by default; PostgreSQL quotes with `"`, numbers its binds and searches
/// with `ilike` over text.
fn on_this_database(sqlite: &str) -> String {
    match common::driver() {
        laravel::db::Driver::Sqlite => sqlite.to_owned(),
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => sqlite.replace(" escape '\\'", ""),
        laravel::db::Driver::Postgres => {
            let quoted = sqlite
                .replace("` like ? escape '\\'", "`::text ilike ?")
                .replace('`', "\"");
            let mut numbered = String::new();
            for (n, part) in quoted.split('?').enumerate() {
                if n > 0 {
                    numbered.push_str(&format!("${n}"));
                }
                numbered.push_str(part);
            }
            numbered
        }
    }
}
