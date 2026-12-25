//! What a pending request says about its action and about its records since it was made, to each
//! viewer from what that viewer may see.

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common;
use crate::m72g_fixtures::{API, app, asked, decide, memo, person, set, view};

/// `changed_since` as `token` reads request `id`, as `(record, fields)`.
async fn changed(app: &Application, token: &str, id: &str) -> Value {
    view(app, token, id).await["changed_since"].clone()
}

#[laravel::test(app = app)]
async fn it_names_what_this_viewer_sees_changed(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let admin = person(&app, "user:boss", "admin").await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    let request = asked(&app, &editor, "issue", &[id], json!({})).await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]));

    // Columns this viewer can't read, one that never shows a value, and the same amount written
    // another way say nothing.
    set(&app, id, "internal", "changed").await;
    set(&app, id, "hidden", "changed").await;
    set(&app, id, "masked", "changed").await;
    set(&app, id, "price", "12.5".parse::<Decimal>().unwrap()).await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]));
    assert_eq!(
        changed(&app, &admin, &request).await,
        json!([{ "id": id.to_string(), "fields": ["internal"] }])
    );

    set(&app, id, "title", "Two").await;
    set(&app, id, "price", "13.00".parse::<Decimal>().unwrap()).await;
    assert_eq!(
        changed(&app, &approver, &request).await,
        json!([{ "id": id.to_string(), "fields": ["title", "price"] }])
    );
    set(&app, id, "title", "One").await;
    set(&app, id, "price", "12.50".parse::<Decimal>().unwrap()).await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]), "changed back");

    set(&app, id, "attachment", None::<String>).await;
    assert_eq!(
        changed(&app, &approver, &request).await,
        json!([{ "id": id.to_string(), "fields": ["attachment"] }])
    );
}

/// Rows are matched by their id, and a record that is gone or out of sight isn't named.
#[laravel::test(app = app)]
async fn several_records_are_matched_by_id(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let ids = [memo(&app, "A").await, memo(&app, "B").await, memo(&app, "C").await];
    // Asked in an order no list returns them in.
    let request = asked(&app, &editor, "issue", &[ids[2], ids[0], ids[1]], json!({})).await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]));
    set(&app, ids[0], "title", "A2").await;
    set(&app, ids[1], "status", "private").await;
    assert_eq!(
        changed(&app, &approver, &request).await,
        json!([{ "id": ids[0].to_string(), "fields": ["title"] }]),
        "a record out of sight isn't named"
    );
    let gone = ids[1];
    app.scope(async move || {
        laravel::db::table("m72g_memos")
            .filter(col("id").eq(gone))
            .delete()
            .await
    })
    .await
    .expect("gone");
    assert_eq!(
        changed(&app, &approver, &request).await,
        json!([{ "id": ids[0].to_string(), "fields": ["title"] }]),
        "nor is one that is gone, and nothing tells them apart"
    );
}

/// A field the stored snapshot doesn't hold (declared since, or an older release's), or holds as
/// the marker of a masked value, has nothing to compare with.
#[laravel::test(app = app)]
async fn an_incomplete_snapshot_reports_nothing_it_cant_know(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    let request = asked(&app, &editor, "issue", &[id], json!({})).await;
    set(&app, id, "title", "Two").await;
    let rewrite = async |edit: fn(&mut Value)| {
        let request = request.clone();
        app.scope(async move || {
            let table = || laravel::db::table("backroom_approvals").filter(col("id").eq(request.clone()));
            let stored = backroom::approvals::find(&request)
                .await
                .expect("read")
                .expect("an approval");
            let mut preview = stored.diff_preview.clone().expect("a preview");
            edit(&mut preview);
            table()
                .update(Values::new().set("diff_preview", laravel::db::Value::json(preview)))
                .await
        })
        .await
        .expect("rewritten");
    };
    rewrite(|preview| preview["targets"][0]["title"] = json!("[REDACTED]")).await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]), "masked then");
    rewrite(|preview| {
        preview["targets"][0].as_object_mut().expect("a target").remove("title");
    })
    .await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]), "absent then");
    rewrite(|preview| preview["targets"][0]["title"] = Value::Null).await;
    assert_eq!(
        changed(&app, &approver, &request).await,
        json!([{ "id": id.to_string(), "fields": ["title"] }]),
        "an explicit null is a value"
    );
    rewrite(|preview| preview["targets"] = json!([])).await;
    assert_eq!(
        changed(&app, &approver, &request).await,
        Value::Null,
        "nothing to compare"
    );
}

#[laravel::test(app = app)]
async fn only_a_single_read_of_a_waiting_request_compares(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    let request = asked(&app, &editor, "issue", &[id], json!({})).await;
    set(&app, id, "title", "Two").await;
    let listed = app.get(format!("{API}/approvals")).token(&approver).await.json();
    assert_eq!(listed["data"][0]["changed_since"], Value::Null, "{listed}");
    assert_eq!(listed["data"][0]["action_label"], "Issue", "{listed}");
    let decided = decide(&app, &approver, &request, "reject").await.json();
    assert_eq!(decided["data"]["changed_since"], Value::Null, "{decided}");
    assert_eq!(changed(&app, &approver, &request).await, Value::Null);

    // Every matching record: the request names no fixed set.
    let all = app
        .post(format!("{API}/resources/memos/actions/later"))
        .token(&editor)
        .json(json!({ "target_query": {} }))
        .await;
    assert_eq!(all.status(), 202, "{}", all.text());
    let request = all.json()["approval_id"].as_str().expect("an approval").to_owned();
    set(&app, id, "title", "Three").await;
    assert_eq!(changed(&app, &approver, &request).await, Value::Null);
}

/// A trashed record is compared as it is in the trash.
#[laravel::test(app = app)]
async fn a_trashed_record_is_compared_too(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let id = memo(&app, "One").await;
    set(&app, id, "deleted_at", laravel::now().timestamp()).await;
    let token = Token::delegated(ada.id, "careful")
        .roles(["editor"])
        .mode(backroom::AccessMode::Standard);
    let agent = app
        .scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted");
    let agent = agent.secret.expose().to_owned();
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let reason = json!({ "reason": "A duplicate." });
    let request = asked(&app, &agent, "@force_delete", &[id], reason).await;
    let read = async || {
        let shown = browser.get(&app, &format!("/approvals/{request}")).await;
        shown.assert_ok();
        shown.json()["data"].clone()
    };
    let shown = read().await;
    assert_eq!(shown["changed_since"], json!([]), "{shown}");
    assert_eq!(shown["request_reason"], "A duplicate.", "{shown}");
    assert_eq!(shown["action_label"], "Delete permanently", "{shown}");
    set(&app, id, "title", "Two").await;
    let shown = read().await;
    assert_eq!(
        shown["changed_since"],
        json!([{ "id": id.to_string(), "fields": ["title"] }]),
        "{shown}"
    );
}

/// An approver who may not run the action still reads what it is called and what it does.
#[laravel::test(app = app)]
async fn an_approver_reads_what_the_action_does(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let request = asked(&app, &editor, "issue", &[memo(&app, "One").await], json!({})).await;
    for token in [&editor, &approver] {
        let shown = view(&app, token, &request).await;
        assert_eq!(shown["action_label"], "Issue", "{shown}");
        assert_eq!(shown["action_description"], "Issues the memos.", "{shown}");
    }
}

/// The comparison reuses the rows read to learn what is visible.
#[laravel::test(app = app)]
async fn it_reads_the_records_once(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let ids = [memo(&app, "A").await, memo(&app, "B").await];
    let request = asked(&app, &editor, "issue", &ids, json!({})).await;
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains("m72g_memos") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    assert_eq!(changed(&app, &approver, &request).await, json!([]));
    assert_eq!(seen.load(Ordering::SeqCst), 1, "one statement reads the memos");
}

/// An error while deciding what the reader may see isn't a refusal: the request still reads, and
/// it says the comparison wasn't made, not that nothing changed.
#[laravel::test(app = app)]
async fn an_error_while_checking_access_leaves_the_comparison_out(app: Application) {
    let editor = person(&app, "user:ed", "editor").await;
    let unsure = common::token(&app, "user:ann", ActorKind::Human, &["approver", "unsure"]).await;
    let id = memo(&app, "One").await;
    let request = asked(&app, &editor, "issue", &[id], json!({})).await;
    set(&app, id, "title", "Two").await;
    let shown = view(&app, &unsure, &request).await;
    assert_eq!(shown["changed_since"], Value::Null, "{shown}");
}
