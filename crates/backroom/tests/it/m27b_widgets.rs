//! `Widget::can_view`, a per-request veto asked after roles and reads and before any
//! cached value.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use crate::common::{self, token};

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

/// 0: allowed, 1: refused, 2: fails.
static VERDICT: AtomicU8 = AtomicU8::new(0);
static RESOLVED: AtomicUsize = AtomicUsize::new(0);

async fn verdict(ctx: &AdminContext) -> backroom::Result<bool> {
    // Read-only callers never see it, whatever the switch says.
    if ctx.actor.is_read_only() {
        return Ok(false);
    }
    match VERDICT.load(Ordering::SeqCst) {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(BackroomError::invalid("the veto failed")),
    }
}

/// A cached count that a veto can hide.
#[backroom::widget(roles("admin"), cache_for = "5m", can_view = verdict)]
async fn vetoed(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    RESOLVED.fetch_add(1, Ordering::SeqCst);
    Ok(ValueCard::count(7))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .dashboard(|d| d.widget(vetoed).rest())
}

fn listed(schema: &Value) -> bool {
    schema["dashboard"]["items"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["id"] == "vetoed"))
        || schema["widgets"]
            .as_array()
            .is_some_and(|widgets| widgets.iter().any(|widget| widget["id"] == "vetoed"))
}

#[laravel::test]
async fn a_veto_hides_the_widget_before_any_cached_value() {
    VERDICT.store(0, Ordering::SeqCst);
    let app = common::configure_with(panel()).create();
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;

    // Allowed: computed once, then served from the cache.
    let first = app.get(format!("{API}/widgets/vetoed")).token(&admin).await;
    first.assert_ok();
    assert_eq!(first.json()["data"]["data"]["value"], 7);
    let resolved = RESOLVED.load(Ordering::SeqCst);
    let cached = app.get(format!("{API}/widgets/vetoed")).token(&admin).await;
    assert_eq!(cached.json()["data"]["cached"], true, "{}", cached.json());
    assert_eq!(RESOLVED.load(Ordering::SeqCst), resolved, "served from the cache");
    assert!(listed(&app.get(format!("{API}/schema")).token(&admin).await.json()));

    // Refused, and failing: the warm cache entry is never served, and the manifest drops it.
    for verdict in [1, 2] {
        VERDICT.store(verdict, Ordering::SeqCst);
        app.get(format!("{API}/widgets/vetoed"))
            .token(&admin)
            .await
            .assert_status(404);
        let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
        assert!(!listed(&schema), "verdict {verdict}: {schema}");
        let batch = app.get(format!("{API}/widgets")).token(&admin).await.json();
        assert!(
            batch["data"]
                .as_array()
                .is_some_and(|items| items.iter().all(|item| item["id"] != "vetoed")),
            "verdict {verdict}: {batch}"
        );
    }
    assert_eq!(RESOLVED.load(Ordering::SeqCst), resolved, "never resolved while vetoed");

    // The veto sees the caller: a read-only token of the same admin is refused.
    VERDICT.store(0, Ordering::SeqCst);
    let read_only = common::token_with(&app, "user:admin", ActorKind::Human, &["admin"], true).await;
    app.get(format!("{API}/widgets/vetoed"))
        .token(&read_only)
        .await
        .assert_status(404);
    app.get(format!("{API}/widgets/vetoed")).token(&admin).await.assert_ok();
}
