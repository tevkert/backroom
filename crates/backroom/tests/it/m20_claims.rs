//! Inserts that may already exist. A claim's duplicate is "already there" and a row that
//! only needs to exist is left as it is, on every database; any other error (here a missing
//! `NOT NULL` value) still surfaces, where `INSERT IGNORE` / `INSERT OR IGNORE` would hide it.

use laravel::db::{Values, col};
use laravel::testing::prelude::*;

use crate::common;

fn app() -> Application {
    common::configure().create()
}

fn quota(count: i64) -> Values {
    Values::new()
        .set("panel", "main")
        .set("actor_kind", "human")
        .set("actor_id", "user:1")
        .set("name", "m20")
        .set("window_start", 0_i64)
        .set("count", count)
}

#[laravel::test(app = app)]
async fn a_claims_duplicate_is_already_there_and_a_missing_value_is_an_error(app: Application) {
    let outcome = app
        .scope(async || {
            let first = backroom::testing::claim_row("backroom_quotas", quota(1)).await?;
            let again = backroom::testing::claim_row("backroom_quotas", quota(2)).await?;
            let stored = laravel::db::table("backroom_quotas")
                .filter(col("name").eq("m20"))
                .value::<i64>("count")
                .await?;
            let missing = backroom::testing::claim_row(
                "backroom_quotas",
                Values::new()
                    .set("panel", "main")
                    .set("actor_kind", "human")
                    .set("actor_id", "user:2")
                    .set("name", "m20")
                    .set("window_start", 0_i64),
            )
            .await;
            Ok::<_, laravel::Error>((first, again, stored, missing.is_err()))
        })
        .await
        .expect("claims");
    assert_eq!(outcome, (true, false, Some(1), true));
}

#[laravel::test(app = app)]
async fn ensuring_a_row_leaves_an_existing_one_as_it_is(app: Application) {
    let outcome = app
        .scope(async || {
            let keys = ["panel", "actor_kind", "actor_id", "name", "window_start"];
            backroom::testing::ensure_row("backroom_quotas", quota(5), &keys, "count").await?;
            backroom::testing::ensure_row("backroom_quotas", quota(0), &keys, "count").await?;
            let stored = laravel::db::table("backroom_quotas")
                .filter(col("name").eq("m20"))
                .pluck::<i64>("count")
                .await?;
            let missing = backroom::testing::ensure_row(
                "backroom_quotas",
                Values::new()
                    .set("panel", "main")
                    .set("actor_kind", "human")
                    .set("actor_id", "user:2")
                    .set("name", "m20")
                    .set("window_start", 0_i64),
                &keys,
                "count",
            )
            .await;
            Ok::<_, laravel::Error>((stored, missing.is_err()))
        })
        .await
        .expect("ensure");
    assert_eq!(outcome, (vec![5], true));
}
