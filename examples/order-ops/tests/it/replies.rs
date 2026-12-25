//! The Orders replies the frozen-extension gate scripts (`ui/test/spa/compat.mjs`): the board's
//! list page and OP-1006's record, as each role reads them, masked and pinned as
//! `orders-list.<role>.json` and `order-1006.<role>.json`, so the frozen modules meet what this
//! app sends.

use laravel::testing::prelude::*;
use order_ops::console::documents;

use crate::common::{self, Person};
use crate::golden;

/// The people whose replies are pinned, by role.
const PEOPLE: [(&str, &str); 4] = [
    ("admin", "ada@example.com"),
    ("sales", "ben@example.com"),
    ("supervisor", "sam@example.com"),
    ("dispatcher", "dina@example.com"),
];

/// The board's list request: its fields, no count, each row's actions and version.
pub(crate) const BOARD: &str = "/resources/orders?page=1&per_page=25&sort=-placed_on&fields=number,status,customer,placed_on,total_cents,warehouse&count=false&with=row_actions&versions=1";

#[laravel::test(app = common::create)]
async fn the_gate_replays_each_roles_board_page_and_order_1006(app: Application) {
    // OP-1006's delivery note, attached as the reset attaches it, on this test's own disk.
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("a fake disk");
    app.scope(async || documents().await).await.expect("documents");
    let order = common::order(&app, "OP-1006").await;
    for (role, email) in PEOPLE {
        let person = Person::sign_in(&app, email).await;
        let list = person.get(&app, BOARD).await.assert_ok().json();
        assert_eq!(
            list["data"].as_array().map(Vec::len),
            Some(15),
            "{role}: every seeded order"
        );
        assert!(list["versions"].is_object(), "{role}: {list}");
        golden::check(&format!("orders-list.{role}.json"), &golden::mask("orders", list));
        let record = person.get(&app, &common::record(&order)).await.assert_ok().json();
        assert_eq!(record["data"]["number"], "OP-1006");
        assert_eq!(
            record["data"]["delivery_note"].is_object(),
            role != "dispatcher",
            "{role}: the note only for those who read it"
        );
        golden::check(&format!("order-1006.{role}.json"), &golden::mask("orders", record));
    }
}
