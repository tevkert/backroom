//! Who may write which child rows: untrusted ids, the child's own policy and gates, unchanged
//! rows, reordering, locked sets and delegated actors.

use crate::common;
use crate::m43_fixtures as fx;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    fx::app()
}

/// The body without its `trace_id`.
fn untraced(body: &Value) -> Value {
    let mut body = body.clone();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body
}

#[laravel::test(app = app)]
async fn an_id_outside_the_set_is_one_unknown_row_whatever_the_cause(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Mine", &[("a", 1, 1, Some(1))]).await;
    let (_, foreign) = fx::invoice(&app, "Theirs", &[("theirs", 4, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let mut bodies = Vec::new();
    for selector in [
        json!(foreign[0]),
        json!(999_999),
        json!("x"),
        json!(foreign[0].to_string()),
    ] {
        let rows = json!([{ "id": lines[0] }, { "id": selector, "quantity": 9 }]);
        let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
        assert_eq!(status, 422, "{selector}: {body}");
        assert_eq!(fx::paths(&body)[0]["path"], json!([1, "id"]), "{body}");
        assert_eq!(
            common::english(&fx::paths(&body)[0]["message"]),
            json!("This row isn't part of this record.")
        );
        let shown = untraced(&body).to_string().replace("[1,\"id\"]", "");
        assert!(!shown.contains(&foreign[0].to_string()), "the id never echoes: {body}");
        bodies.push(untraced(&body));
    }
    assert!(bodies.windows(2).all(|pair| pair[0] == pair[1]), "{bodies:#?}");
    // The other invoice's line is untouched.
    let theirs = common::count(
        &app,
        "select count(*) from m43_lines where sku = 'theirs' and quantity = 4",
    )
    .await;
    assert_eq!(theirs, 1);

    // A trashed row, and another invoice's row, of a soft-deleting child answer the same.
    let memos = fx::insert(
        &app,
        "m43_memos",
        vec![
            laravel::db::Values::new().set("invoice_id", id).set("body", "live"),
            laravel::db::Values::new()
                .set("invoice_id", id)
                .set("body", "trashed")
                .set("deleted_at", laravel::time::Timestamp::now()),
        ],
    )
    .await;
    let other = fx::insert(
        &app,
        "m43_memos",
        vec![
            laravel::db::Values::new()
                .set("invoice_id", id + 1)
                .set("body", "other"),
        ],
    )
    .await;
    let version = fx::record(&app, &admin, id).await["inline"]["memos"]["version"]
        .as_str()
        .expect("version")
        .to_owned();
    let mut bodies = Vec::new();
    for selector in [memos[1], other[0]] {
        let rows = json!([{ "id": memos[0] }, { "id": selector }]);
        let (status, body) = fx::patch(&app, &admin, id, json!({ "memos": fx::set(rows, Some(&version)) })).await;
        assert_eq!(status, 422, "{body}");
        bodies.push(untraced(&body));
    }
    assert_eq!(bodies[0], bodies[1]);
}

#[laravel::test(app = app)]
async fn a_row_twice_is_a_duplicate_at_the_later_index(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Twice", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[0].to_string() }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 422, "{body}");
    let paths = fx::paths(&body);
    assert_eq!(paths.len(), 1, "{body}");
    assert_eq!(paths[0]["path"], json!([1, "id"]));
    assert_eq!(common::english(&paths[0]["message"]), json!("This row appears twice."));
}

#[laravel::test(app = app)]
async fn the_childs_policy_refuses_each_op_and_leaves_both_denied_rows(app: Application) {
    let (id, lines) = fx::invoice(&app, "Policy", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    // `remover` may not create, `appender` may not update, `keeper` may not delete.
    let cases = [
        (
            "remover",
            json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "c" }]),
            "resource.created",
        ),
        (
            "appender",
            json!([{ "id": lines[0], "quantity": 5 }, { "id": lines[1] }]),
            "resource.updated",
        ),
        ("keeper", json!([{ "id": lines[0] }]), "resource.deleted"),
    ];
    for (role, rows, event) in cases {
        let token = fx::token(&app, role).await;
        let version = fx::lines_version(&app, &token, id).await;
        fx::clear_audits(&app).await;
        let (status, body) = fx::patch(&app, &token, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
        assert_eq!(status, 403, "{role}: {body}");
        assert_eq!(
            body["error"]["fields"],
            json!({ "lines": ["You can't change this field."] }),
            "{body}"
        );
        let denied: Vec<(String, String)> = fx::audits(&app)
            .await
            .into_iter()
            .filter(|row| row.1 == "denied")
            .map(|(event, _, resource, _, _)| (event, resource))
            .collect();
        assert!(
            denied.contains(&(event.to_owned(), "lines".to_owned())),
            "{role}: the child's denied row: {denied:?}"
        );
        assert!(
            denied.contains(&("resource.updated".to_owned(), "invoices".to_owned())),
            "{role}: the parent's denied row: {denied:?}"
        );
        assert_eq!(fx::stored(&app, id).await.len(), 2, "{role}: nothing written");
    }
    // A row outside the child's delete scope stays, though the actor lists it and deletes others.
    let (pinned, rows) = fx::invoice(&app, "Pinned", &[("pinned", 1, 1, Some(1)), ("loose", 1, 1, Some(2))]).await;
    let trimmer = fx::token(&app, "trimmer").await;
    let version = fx::lines_version(&app, &trimmer, pinned).await;
    fx::clear_audits(&app).await;
    let (status, body) = fx::patch(
        &app,
        &trimmer,
        pinned,
        json!({ "lines": fx::set(json!([{ "id": rows[1] }]), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert!(
        fx::audits(&app)
            .await
            .iter()
            .any(|row| row.0 == "resource.deleted" && row.1 == "denied" && row.2 == "lines"),
        "the child's denied row"
    );
    assert_eq!(fx::stored(&app, pinned).await.len(), 2, "nothing deleted");
    let version = fx::lines_version(&app, &trimmer, pinned).await;
    let (status, body) = fx::patch(
        &app,
        &trimmer,
        pinned,
        json!({ "lines": fx::set(json!([{ "id": rows[0] }]), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 200, "a row in the delete scope goes: {body}");
    assert_eq!(fx::stored(&app, pinned).await.len(), 1);
    // An id check failure is a 422 and leaves no child denied row.
    let admin = fx::token(&app, "admin").await;
    let version = fx::lines_version(&app, &admin, id).await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": 424_242 }, { "id": lines[1] }, { "id": lines[0] }]);
    let (status, _) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 422);
    assert!(
        fx::audits(&app).await.iter().all(|row| row.2 != "lines"),
        "no child audit row"
    );
}

#[laravel::test(app = app)]
async fn unchanged_columns_and_rows_pass_no_write_gate(app: Application) {
    let (id, lines) = fx::invoice(&app, "Gates", &[("a", 2, 100, Some(1))]).await;
    let first = lines[0];
    app.scope(async move || {
        laravel::db::table("m43_lines")
            .filter(laravel::db::col("id").eq(first))
            .update(laravel::db::Values::new().set("code", "fixed"))
            .await
    })
    .await
    .expect("coded");
    // A changed column the keeper can't write is the child's own refusal.
    let keeper = fx::token(&app, "keeper").await;
    let version = fx::lines_version(&app, &keeper, id).await;
    let rows = json!([{ "id": lines[0], "unit_cents": 5 }]);
    let (status, body) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        body["error"]["fields"],
        json!({ "lines": ["You can't change this field."] }),
        "{body}"
    );
    // The same value resent is no change: the row is left alone.
    let rows = json!([{ "id": lines[0], "unit_cents": 100, "code": "fixed", "quantity": 2, "sku": "a" }]);
    let (status, body) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");

    // An agent that may create but not update appends while resending the whole set over MCP.
    let appender = fx::agent(&app, "appender").await;
    let got = common::mcp_call(&app, &appender, "invoices_get", json!({ "id": id })).await;
    let lines_set = &got["inline"]["lines"];
    let mut rows = lines_set["rows"].as_array().expect("rows").clone();
    for row in &mut rows {
        row.as_object_mut().expect("row").remove("position");
    }
    rows.push(json!({ "sku": "appended", "quantity": 1, "unit_cents": 7 }));
    let written = common::mcp_call(
        &app,
        &appender,
        "invoices_update",
        json!({ "id": id, "lines": { "rows": rows, "version": lines_set["version"] } }),
    )
    .await;
    assert!(written.get("error").is_none(), "{written}");
    assert_eq!(fx::stored(&app, id).await.len(), 2);
}

#[laravel::test(app = app)]
async fn a_hidden_child_column_is_absent_and_unknown(app: Application) {
    let clerk = fx::token(&app, "clerk").await;
    let (id, lines) = fx::invoice(&app, "Hidden", &[("a", 1, 1, Some(1))]).await;
    let record = fx::record(&app, &clerk, id).await;
    let row = &record["inline"]["lines"]["rows"][0];
    assert!(row.get("secret").is_none(), "{record}");
    assert_eq!(row["sku"], "a");
    let version = record["inline"]["lines"]["version"]
        .as_str()
        .expect("version")
        .to_owned();
    let rows = json!([{ "id": lines[0], "secret": "peek" }]);
    let (status, body) = fx::patch(&app, &clerk, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(fx::paths(&body)[0]["path"], json!([0, "secret"]), "{body}");
    // A child hook's error on a column the actor can't read doesn't name it.
    let rows = json!([{ "id": lines[0] }, { "sku": "leak" }]);
    let (status, body) = fx::patch(&app, &clerk, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 422, "{body}");
    assert!(!body.to_string().contains("secret"), "{body}");
    // The foreign key and the position aren't the client's to send.
    for key in ["invoice_id", "position"] {
        let rows = json!([{ "id": lines[0] }, { "sku": "b", key: 1 }]);
        let (status, body) = fx::patch(&app, &clerk, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
        assert_eq!(status, 422, "{key}: {body}");
        assert_eq!(fx::paths(&body)[0]["path"], json!([1, key]), "{body}");
        assert_eq!(
            common::english(&fx::paths(&body)[0]["message"]),
            json!("Unknown field.")
        );
    }
}

#[laravel::test(app = app)]
async fn a_reorder_needs_the_position_gate_and_appends_dont(app: Application) {
    let keeper = fx::token(&app, "keeper").await;
    let (id, lines) = fx::invoice(&app, "Order", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let version = fx::lines_version(&app, &keeper, id).await;
    let rows = json!([{ "id": lines[1] }, { "id": lines[0] }]);
    let (status, body) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        common::english(&body["error"]["message"]),
        json!("You can't reorder Lines.")
    );
    // A new row placed between kept rows moves them: a reorder too.
    let rows = json!([{ "id": lines[0] }, { "sku": "mid" }, { "id": lines[1] }]);
    let (status, _) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403);
    let rows = json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "end" }]);
    let (status, body) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::stored(&app, id).await[2].3, Some(3));
}

#[laravel::test(app = app)]
async fn a_set_with_rows_out_of_reach_is_locked(app: Application) {
    let scoped = fx::token(&app, "scoped").await;
    let (id, lines) = fx::invoice(&app, "Locked", &[("a", 1, 1, Some(1)), ("hidden", 1, 1, Some(2))]).await;
    let record = fx::record(&app, &scoped, id).await;
    let set = &record["inline"]["lines"];
    assert_eq!(set["locked"], true, "{record}");
    assert_eq!(set["rows"].as_array().map(Vec::len), Some(1), "{record}");
    let version = set["version"].as_str().expect("version").to_owned();
    let rows = json!([{ "id": lines[0], "quantity": 2 }]);
    let (status, body) = fx::patch(&app, &scoped, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(fx::stored(&app, id).await[1].1.as_deref(), Some("hidden"));
    // An admin sees both rows and an open set.
    let admin = fx::token(&app, "admin").await;
    assert!(
        fx::record(&app, &admin, id).await["inline"]["lines"]
            .get("locked")
            .is_none()
    );

    // More rows than the field holds.
    let (full, _) = fx::invoice(&app, "Full", &[]).await;
    fx::insert(
        &app,
        "m43_memos",
        (0..4)
            .map(|at| {
                laravel::db::Values::new()
                    .set("invoice_id", full)
                    .set("body", format!("m{at}"))
            })
            .collect(),
    )
    .await;
    let record = fx::record(&app, &admin, full).await;
    assert_eq!(record["inline"]["memos"]["locked"], true, "{record}");
    assert_eq!(record["inline"]["memos"]["rows"].as_array().map(Vec::len), Some(3));
}

#[laravel::test(app = app)]
async fn delegated_modes_refuse_what_they_would_hold(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let (id, lines) = fx::invoice(&app, "Modes", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let mint = |mode: AccessMode| {
        let label = format!("{mode:?}").to_lowercase();
        app.scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(ada.id, &label).roles(["admin"]).mode(mode))
                .await
        })
    };
    let read_only = mint(AccessMode::ReadOnly)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    let standard = mint(AccessMode::Standard)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    let version = fx::lines_version(&app, &standard, id).await;
    // Read-only writes nothing.
    let rows = json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "c" }]);
    let (status, body) = fx::patch(&app, &read_only, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["code"], "forbidden", "{body}");
    // A hard delete waits for the owner, which a row inside a save can't: an omitted row is
    // refused, with no request left.
    let rows = json!([{ "id": lines[0] }]);
    let (status, body) = fx::patch(
        &app,
        &standard,
        id,
        json!({ "lines": fx::set(rows.clone(), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(common::count(&app, "select count(*) from backroom_approvals").await, 0);
    assert_eq!(fx::stored(&app, id).await.len(), 2);
    // Its dry run says so.
    let response = app
        .patch(format!("{}/resources/invoices/records/{id}/dry-run", fx::API))
        .token(&standard)
        .json(json!({ "lines": fx::set(rows, Some(&version)) }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    assert_eq!(body["refused"], "confirmation_unsupported", "{body}");
    // Appending is no delete.
    let rows = json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "c" }]);
    let (status, body) = fx::patch(&app, &standard, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
}

#[laravel::test(app = app)]
async fn the_inline_parent_is_set_only_through_the_parent(app: Application) {
    let witness = common::token(&app, fx::WITNESS, ActorKind::Human, &["admin"]).await;
    let (id, lines) = fx::invoice(&app, "Witnessed", &[("a", 1, 1, Some(1))]).await;
    // The line's own page and its direct write see no inline parent.
    fx::witnessed(fx::WITNESS);
    app.get(format!("{}/resources/lines/records/{}", fx::API, lines[0]))
        .token(&witness)
        .await
        .assert_ok();
    app.patch(format!("{}/resources/lines/records/{}", fx::API, lines[0]))
        .token(&witness)
        .json(json!({ "quantity": 2 }))
        .await
        .assert_ok();
    let direct = fx::witnessed(fx::WITNESS);
    assert!(direct.iter().any(|(what, _)| what == "access Update"), "{direct:?}");
    assert!(direct.iter().any(|(what, _)| what == "before_save"), "{direct:?}");
    assert!(direct.iter().all(|(_, parent)| parent.is_none()), "{direct:?}");
    // Through the invoice: its record's rows, and its write's authorizations and hooks.
    let version = fx::lines_version(&app, &witness, id).await;
    let rows = json!([{ "id": lines[0], "quantity": 3 }, { "sku": "b" }]);
    let (status, body) = fx::patch(&app, &witness, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let through = fx::witnessed(fx::WITNESS);
    for what in ["access List", "access Create", "access Update", "before_save"] {
        assert!(through.iter().any(|(seen, _)| seen == what), "{what}: {through:?}");
    }
    assert!(
        through.iter().all(|(_, parent)| parent.as_deref() == Some("invoices")),
        "{through:?}"
    );
}

#[laravel::test(app = app)]
async fn a_toolset_built_in_a_childs_hook_acts_outside_the_inline_field(app: Application) {
    let actor = format!("{}-tools", fx::WITNESS);
    let witness = common::token(&app, &actor, ActorKind::Human, &["admin"]).await;
    let (id, _) = fx::invoice(&app, "Tools", &[]).await;
    let version = fx::lines_version(&app, &witness, id).await;
    fx::witnessed(&actor);
    let rows = json!([{ "sku": "toolset" }]);
    let (status, body) = fx::patch(&app, &witness, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let seen = fx::witnessed(&actor);
    let hook = seen
        .iter()
        .position(|(what, _)| what == "before_save")
        .expect("the hook ran");
    assert_eq!(seen[hook].1.as_deref(), Some("invoices"), "{seen:?}");
    // The toolset's `lines_list`, right after the hook started.
    assert_eq!(seen.get(hook + 1), Some(&("access List".to_owned(), None)), "{seen:?}");
}

#[laravel::test(app = app)]
async fn an_inline_field_out_of_reach_is_unknown_to_fields(app: Application) {
    let blind = fx::token(&app, "blind").await;
    let (id, _) = fx::invoice(&app, "Blind", &[("a", 1, 1, Some(1))]).await;
    let get = |fields: &'static str| {
        let blind = blind.clone();
        let app = &app;
        async move {
            let response = app
                .get(format!("{}/resources/invoices/records/{id}?fields={fields}", fx::API))
                .token(&blind)
                .await;
            (response.status().as_u16(), untraced(&response.json()))
        }
    };
    let (status, lines) = get("lines").await;
    let (unknown_status, unknown) = get("nope").await;
    assert_ne!(status, 200, "{lines}");
    assert_eq!(status, unknown_status);
    assert_eq!(
        lines.to_string(),
        unknown.to_string().replace("nope", "lines"),
        "the same answer as a name that isn't a field"
    );
    // The full record leaves the rows out.
    let record = fx::record(&app, &blind, id).await;
    assert!(
        record.get("inline").is_none_or(|inline| inline.get("lines").is_none()),
        "{record}"
    );
}

#[laravel::test(app = app)]
async fn a_childs_refusal_keeps_its_message(app: Application) {
    // A child `validate`'s own refusal.
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Frozen", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let rows = json!([{ "id": lines[0], "sku": "frozen" }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        common::english(&body["error"]["message"]),
        json!("Lines are frozen."),
        "{body}"
    );
    assert!(body["error"]["fields"]["lines"].is_array(), "{body}");
    // A kept row the write would take out of the actor's update scope.
    let scoped = fx::token(&app, "scoped").await;
    let (id, lines) = fx::invoice(&app, "Leaving", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &scoped, id).await;
    let rows = json!([{ "id": lines[0], "sku": "hidden" }]);
    let (status, body) = fx::patch(&app, &scoped, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["key"], "refusal.leaves_scope", "{body}");
    assert!(body["error"]["fields"]["lines"].is_array(), "{body}");
    assert_eq!(fx::stored(&app, id).await[0].1.as_deref(), Some("a"));
}

#[laravel::test(app = app)]
async fn a_dry_run_refuses_a_delete_out_of_the_childs_scope(app: Application) {
    let (id, rows) = fx::invoice(
        &app,
        "Pinned dry",
        &[("pinned", 1, 1, Some(1)), ("loose", 1, 1, Some(2))],
    )
    .await;
    let trimmer = fx::token(&app, "trimmer").await;
    let version = fx::lines_version(&app, &trimmer, id).await;
    let response = app
        .patch(format!("{}/resources/invoices/records/{id}/dry-run", fx::API))
        .token(&trimmer)
        .json(json!({ "lines": fx::set(json!([{ "id": rows[1] }]), Some(&version)) }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 403, "{body}");
    assert!(body["error"]["fields"]["lines"].is_array(), "{body}");
    assert_eq!(fx::stored(&app, id).await.len(), 2);
}

#[laravel::test(app = app)]
async fn a_refused_reorder_leaves_both_denied_rows(app: Application) {
    let keeper = fx::token(&app, "keeper").await;
    let (id, lines) = fx::invoice(&app, "Denied order", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let version = fx::lines_version(&app, &keeper, id).await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": lines[1] }, { "id": lines[0] }]);
    let (status, body) = fx::patch(&app, &keeper, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    let denied: Vec<(String, String)> = fx::audits(&app)
        .await
        .into_iter()
        .filter(|row| row.1 == "denied")
        .map(|(event, _, resource, _, _)| (event, resource))
        .collect();
    assert!(
        denied.contains(&("resource.updated".to_owned(), "lines".to_owned())),
        "the child's denied row: {denied:?}"
    );
    assert!(
        denied.contains(&("resource.updated".to_owned(), "invoices".to_owned())),
        "the parent's denied row: {denied:?}"
    );
}

#[laravel::test(app = app)]
async fn a_trashed_parents_rows_are_locked(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, _) = fx::binder(&app, "Trashed", &["one"]).await;
    let open = app
        .get(format!("{}/resources/binders/records/{id}", fx::API))
        .token(&admin)
        .await;
    let open: Value = open.json();
    assert!(open["inline"]["sheets"].get("locked").is_none(), "{open}");
    let version = open["inline"]["sheets"]["version"]
        .as_str()
        .expect("version")
        .to_owned();
    app.delete(format!("{}/resources/binders/records/{id}", fx::API))
        .token(&admin)
        .await
        .assert_status(204);
    let response = app
        .get(format!("{}/resources/binders/records/{id}?trashed=with", fx::API))
        .token(&admin)
        .await;
    let record: Value = response.json();
    assert_eq!(response.status(), 200, "{record}");
    assert_eq!(record["trashed"], true, "{record}");
    assert_eq!(record["inline"]["sheets"]["locked"], true, "{record}");
    // Its write is refused as the parent's own is, rows and all.
    let response = app
        .patch(format!("{}/resources/binders/records/{id}", fx::API))
        .token(&admin)
        .json(json!({ "sheets": fx::set(json!([]), Some(&version)) }))
        .await;
    assert_eq!(response.status(), 404, "{}", response.json());
    assert_eq!(fx::sheets(&app, id).await.len(), 1);
}

// --- A read-only view-as session ------------------------------------------------------------------

/// The people the admin may view as (the test app's users).
struct People {
    store: ModelStore<common::User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("email", FieldType::String),
        FieldDef::new("role", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<common::User>;

    fn slug(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "People"
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn view_as_app() -> Application {
    common::configure_with(
        fx::panel()
            .resource(People {
                store: ModelStore::read_only(people_fields()),
            })
            .impersonation::<common::User>(|i| i.auth_key(common::User::id).roles(["admin"]).writes(false)),
    )
    .create()
}

#[laravel::test(app = view_as_app)]
async fn a_read_only_view_as_session_writes_no_rows(app: Application) {
    const SESSION: &str = "/admin/api/v2";
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "clerk").await;
    let (id, lines) = fx::invoice(&app, "Viewed", &[("a", 1, 1, Some(1))]).await;
    let login = app.post(format!("/test-login/{}", lena.id)).await;
    login.assert_ok();
    let identity = app
        .get(format!("{SESSION}/schema"))
        .with_cookies_from(&login)
        .await
        .json()["identity"]
        .as_str()
        .expect("an identity")
        .to_owned();
    let send = |request: laravel::testing::TestRequest, identity: &str| {
        request
            .with_cookies_from(&login)
            .header("sec-fetch-site", "same-origin")
            .header("x-backroom-identity", identity)
    };
    let started = send(app.post(format!("{SESSION}/impersonation")), &identity)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await;
    started.assert_ok();
    let identity = started.json()["identity"]
        .as_str()
        .expect("the new identity")
        .to_owned();
    let record = send(app.get(format!("{SESSION}/resources/invoices/records/{id}")), &identity).await;
    record.assert_ok();
    let version = record.json()["inline"]["lines"]["version"]
        .as_str()
        .expect("the set's version")
        .to_owned();
    let rows = json!([{ "id": lines[0], "quantity": 9 }, { "sku": "b" }]);
    let written = send(
        app.patch(format!("{SESSION}/resources/invoices/records/{id}")),
        &identity,
    )
    .json(json!({ "lines": fx::set(rows, Some(&version)) }))
    .await;
    written.assert_status(403);
    assert_eq!(written.json()["error"]["key"], "impersonation.read_only");
    assert_eq!(
        fx::stored(&app, id).await,
        vec![(lines[0], Some("a".into()), 1, Some(1))]
    );
}

#[laravel::test(app = app)]
async fn readable_keys_are_checked_before_hidden_positions(app: Application) {
    let clerk = fx::token(&app, "clerk").await;
    let (id, sheets) = fx::binder(&app, "Mine", &["first", "second"]).await;
    let (_, other) = fx::binder(&app, "Other", &["third"]).await;
    let path = format!("{}/resources/binders/records/{id}", fx::API);
    let read = app.get(&path).token(&clerk).await.json();
    let rows = &read["inline"]["sheets"]["rows"];
    assert_eq!(rows[0]["id"], sheets[0]);
    assert!(rows[0].get("rank").is_none());
    for suffix in ["/dry-run", ""] {
        for (first, second, status) in [
            (sheets[0], other[0], 422),
            (sheets[0], sheets[1], 403),
            (sheets[1], sheets[0], 403),
        ] {
            let response = app
                .patch(format!("{path}{suffix}"))
                .token(&clerk)
                .json(json!({"sheets":{"rows":[{"id":first},{"id":second}]}}))
                .await;
            response.assert_status(status);
            if status == 422 {
                assert_eq!(fx::paths(&response.json())[0]["path"], json!([1, "id"]));
            }
        }
    }
    assert_eq!(fx::sheets(&app, id).await.len(), 2);
}

#[laravel::test(app=app)]
async fn openapi_only_names_an_admitted_inline_child(app: Application) {
    for role in ["blind", "admin"] {
        let run = app
            .command(&format!("backroom:openapi --surface api --kind human --role {role}"))
            .await;
        run.assert_successful();
        let doc: Value = serde_json::from_str(run.output()).unwrap();
        let get = &doc["paths"]["/resources/invoices/records/{id}"]["get"];
        let fields = &get["responses"]["200"]["content"]["application/json"]["schema"]["allOf"][1]["properties"]["data"]
            ["properties"];
        assert!(fields.is_object());
        assert_eq!(fields.get("lines").is_some(), role == "admin");
    }
}
