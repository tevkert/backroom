//! One move of a reorderable list: into a gap, to either end, next to a neighbour, a respacing
//! when there's no gap, the no-op, versions, appends on create, and the refusals.

use crate::m44_fixtures as fx;

use laravel::testing::prelude::*;
use serde_json::json;

fn app() -> Application {
    fx::app()
}

#[laravel::test(app = app)]
async fn a_move_into_a_gap_writes_only_the_moved_row(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "One", &[("a", 1024), ("b", 2048), ("c", 3072)]).await;
    let versions_before = [
        fx::version(&app, &editor, "chapters", ids[0]).await,
        fx::version(&app, &editor, "chapters", ids[1]).await,
    ];
    fx::clear_audits(&app).await;
    let (status, body) = fx::after(&app, &editor, ids[2], Some(ids[0])).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], ids[2].to_string(), "{body}");
    assert_eq!(body["position"], 1536, "{body}");
    assert_eq!(body["moved"], true, "{body}");
    assert_eq!(body["renumbered"], 0, "{body}");
    assert_eq!(
        body["version"],
        json!(fx::version(&app, &editor, "chapters", ids[2]).await)
    );
    assert_eq!(fx::titles(&app, book).await, ["a", "c", "b"]);
    // Neighbours keep their positions and versions.
    assert_eq!(fx::version(&app, &editor, "chapters", ids[0]).await, versions_before[0]);
    assert_eq!(fx::version(&app, &editor, "chapters", ids[1]).await, versions_before[1]);
    let audits = fx::audits(&app).await;
    assert_eq!(
        audits,
        vec![(
            "resource.reordered".to_owned(),
            "ok".to_owned(),
            "chapters".to_owned(),
            Some(ids[2].to_string())
        )]
    );
}

#[laravel::test(app = app)]
async fn top_bottom_and_before_land_where_asked(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Ends", &[("a", 1024), ("b", 2048), ("c", 3072), ("d", 4096)]).await;
    let (status, body) = fx::after(&app, &editor, ids[2], None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["position"], 0, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["c", "a", "b", "d"]);
    let (status, body) = fx::before(&app, &editor, ids[0], None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["position"], 4096 + 1024, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["c", "b", "d", "a"]);
    let (status, body) = fx::before(&app, &editor, ids[3], Some(ids[1])).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["c", "d", "b", "a"]);
    // Keys may be sent as strings.
    let (status, body) = fx::reorder(
        &app,
        &editor,
        "chapters",
        json!({ "id": ids[0].to_string(), "after": ids[2].to_string() }),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["c", "a", "d", "b"]);
}

#[laravel::test(app = app)]
async fn a_move_to_where_the_row_is_writes_nothing(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Still", &[("a", 1024), ("b", 2048), ("c", 3072)]).await;
    let version = fx::version(&app, &editor, "chapters", ids[1]).await;
    fx::clear_audits(&app).await;
    for body in [
        json!({ "id": ids[1], "after": ids[0] }),
        json!({ "id": ids[1], "before": ids[2] }),
        json!({ "id": ids[0], "after": null }),
        json!({ "id": ids[2], "before": null }),
    ] {
        // A stale version on a no-op still answers: the order asked for holds.
        let (status, reply) = fx::reorder(&app, &editor, "chapters", body.clone(), Some("stale")).await;
        assert_eq!(status, 200, "{body}: {reply}");
        assert_eq!(reply["moved"], false, "{reply}");
        assert_eq!(reply["renumbered"], 0, "{reply}");
    }
    assert_eq!(fx::titles(&app, book).await, ["a", "b", "c"]);
    assert_eq!(fx::version(&app, &editor, "chapters", ids[1]).await, version);
    assert!(fx::audits(&app).await.is_empty());
}

#[laravel::test(app = app)]
async fn a_stale_version_is_record_changed_with_the_current_one(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Stale", &[("a", 1024), ("b", 2048)]).await;
    let current = fx::version(&app, &editor, "chapters", ids[1]).await;
    let (status, body) = fx::reorder(
        &app,
        &editor,
        "chapters",
        json!({ "id": ids[1], "after": null }),
        Some("stale"),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "record_changed", "{body}");
    assert_eq!(body["error"]["current_version"], json!(current), "{body}");
    assert_eq!(fx::titles(&app, book).await, ["a", "b"]);
    let (status, body) = fx::reorder(
        &app,
        &editor,
        "chapters",
        json!({ "id": ids[1], "after": null }),
        Some(&current),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["b", "a"]);
}

#[laravel::test(app = app)]
async fn a_full_gap_respaces_the_fewest_rows(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Dense", &[("a", 1), ("b", 2), ("c", 3), ("d", 4000), ("e", 5000)]).await;
    let before = fx::chapters(&app, book).await;
    let mut versions = Vec::new();
    for id in &ids[..4] {
        versions.push(fx::version(&app, &editor, "chapters", *id).await);
    }
    let (status, body) = fx::after(&app, &editor, ids[4], Some(ids[0])).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["a", "e", "b", "c", "d"]);
    let renumbered = body["renumbered"].as_u64().expect("renumbered");
    assert!((1..=3).contains(&renumbered), "{body}");
    // A renumbered row's version changes with its position; the others' don't.
    for (index, id) in ids[..4].iter().enumerate() {
        let was = before.iter().find(|row| row.0 == *id).map(|row| row.2);
        let now = fx::chapters(&app, book)
            .await
            .into_iter()
            .find(|row| row.0 == *id)
            .map(|row| row.2);
        let version = fx::version(&app, &editor, "chapters", *id).await;
        assert_eq!(version != versions[index], was != now, "row {index}: {was:?} → {now:?}");
    }
    // `d` had room after it and kept its place.
    let stored = fx::chapters(&app, book).await;
    assert_eq!(stored.last().map(|row| row.2), Some(4000), "{stored:?}");
    let positions: Vec<i64> = stored.iter().map(|row| row.2).collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{positions:?}");
}

#[laravel::test(app = app)]
async fn ties_order_by_key_and_a_move_among_them_respaces(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Ties", &[("a", 5), ("b", 5), ("c", 5)]).await;
    assert_eq!(fx::titles(&app, book).await, ["a", "b", "c"]);
    let (status, body) = fx::after(&app, &editor, ids[0], Some(ids[1])).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["b", "a", "c"]);
}

/// Tied rows order as the database orders their keys, not as their key text sorts: `99999`
/// before `100000`.
#[laravel::test(app = app)]
async fn ties_follow_the_databases_key_order(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, _) = fx::book(&app, "Wide keys", &[]).await;
    let rows = [(99_999_i64, "x"), (100_000, "y"), (100_001, "z")]
        .into_iter()
        .map(|(id, title)| {
            laravel::db::Values::new()
                .set("id", id)
                .set("book_id", book)
                .set("title", title)
                .set("position", 7_i64)
        })
        .collect();
    fx::insert(&app, "m44_chapters", rows).await;
    let (status, body) = fx::after(&app, &editor, 100_001, Some(99_999)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["x", "z", "y"]);
}

#[laravel::test(app = app)]
async fn a_neighbour_outside_the_list_is_one_422_without_its_key(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (_, ids) = fx::book(&app, "Here", &[("a", 1024), ("b", 2048)]).await;
    let (_, other) = fx::book(&app, "There", &[("x", 1024)]).await;
    for (body, field) in [
        (json!({ "id": ids[0], "after": other[0] }), "after"),
        (json!({ "id": ids[0], "before": other[0] }), "before"),
        (json!({ "id": ids[0], "after": ids[0] }), "after"),
        (json!({ "id": ids[0], "after": 987_654_321 }), "after"),
        (json!({ "id": ids[0], "after": "not-a-key" }), "after"),
    ] {
        let (status, reply) = fx::reorder(&app, &editor, "chapters", body.clone(), None).await;
        assert_eq!(status, 422, "{body}: {reply}");
        assert_eq!(
            reply["error"]["fields"][field][0], "That row isn't in this list.",
            "{body}: {reply}"
        );
        // Nothing but the trace id is free text, and no part names the neighbour.
        let mut error = reply["error"].clone();
        error["trace_id"] = json!(null);
        let text = error.to_string();
        for key in [other[0].to_string(), "987654321".to_owned(), "not-a-key".to_owned()] {
            assert!(!text.contains(&key), "{key} in {reply}");
        }
    }
}

#[laravel::test(app = app)]
async fn a_malformed_request_is_422(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (_, ids) = fx::book(&app, "Bad", &[("a", 1024), ("b", 2048)]).await;
    for body in [
        json!({ "id": ids[0] }),
        json!({ "id": ids[0], "after": ids[1], "before": ids[1] }),
        json!({ "after": ids[1] }),
        json!({ "id": ids[0], "after": ids[1], "extra": 1 }),
        json!({ "id": ids[0], "after": [1] }),
    ] {
        let (status, reply) = fx::reorder(&app, &editor, "chapters", body.clone(), None).await;
        assert_eq!(status, 422, "{body}: {reply}");
    }
    // A moved row's key that is no whole number is said about `id`.
    let (status, reply) = fx::reorder(&app, &editor, "chapters", json!({ "id": 1.5, "after": null }), None).await;
    assert_eq!(status, 422, "{reply}");
    assert_eq!(reply["error"]["fields"]["id"][0], "Must be a whole number.", "{reply}");
    // An unknown or malformed moved row is `404`.
    for id in [json!(987_654_321), json!("nope")] {
        let (status, reply) = fx::reorder(&app, &editor, "chapters", json!({ "id": id, "after": null }), None).await;
        assert_eq!(status, 404, "{reply}");
    }
}

#[laravel::test(app = app)]
async fn a_create_appends_to_its_partition(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, _) = fx::book(&app, "Append", &[("a", 1024), ("b", 5000)]).await;
    let (empty, _) = fx::book(&app, "Empty", &[]).await;
    let create = |body: serde_json::Value| {
        let app = &app;
        let editor = &editor;
        async move {
            let response = app
                .post(format!("{}/resources/chapters", fx::API))
                .token(editor)
                .json(&body)
                .await;
            (response.status().as_u16(), response.json())
        }
    };
    let (status, body) = create(json!({ "book_id": book, "title": "c" })).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["position"], 5000 + 1024, "{body}");
    let (status, body) = create(json!({ "book_id": empty, "title": "first" })).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["position"], 1024, "{body}");
    // A position the body gives stays.
    let (status, body) = create(json!({ "book_id": book, "title": "z", "position": 7 })).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["position"], 7, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["z", "a", "b", "c"]);
}

#[laravel::test(app = app)]
async fn the_create_schema_doesnt_require_the_position(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let response = app.get(format!("{}/schema", fx::API)).token(&editor).await;
    let body: serde_json::Value = response.json();
    let chapters = body["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "chapters"))
        .expect("chapters");
    let required = chapters["create_schema"]["required"].clone();
    assert!(
        !required
            .as_array()
            .is_some_and(|names| names.contains(&json!("position"))),
        "{required}"
    );
    assert_eq!(
        chapters["reorder"],
        json!({ "column": "position", "within": "book_id" })
    );
}

#[laravel::test(app = app)]
async fn the_gate_refuses_actors_who_cant_reorder(app: Application) {
    let (_, ids) = fx::book(&app, "Gate", &[("a", 1024), ("b", 2048)]).await;
    for role in ["reader", "nopos", "creator", "blind"] {
        let token = fx::token(&app, role).await;
        let (status, body) = fx::after(&app, &token, ids[1], None).await;
        assert_eq!(status, 403, "{role}: {body}");
        assert_eq!(
            body["error"]["message"], "You can't reorder Chapters.",
            "{role}: {body}"
        );
    }
    // A resource that doesn't declare an order has no reorder.
    let editor = fx::token(&app, "editor").await;
    let (status, body) = fx::reorder(&app, &editor, "books", json!({ "id": 1, "after": null }), None).await;
    assert_eq!(status, 404, "{body}");
}

#[laravel::test(app = app)]
async fn a_renumbered_row_that_refuses_rolls_the_move_back(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Frozen", &[("a", 1), ("frozen", 2), ("c", 3)]).await;
    fx::clear_audits(&app).await;
    let (status, body) = fx::after(&app, &editor, ids[2], Some(ids[0])).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(
        body["error"]["message"], "Rows next to it can't be renumbered right now.",
        "{body}"
    );
    assert!(
        body["error"].get("fields").is_none_or(serde_json::Value::is_null),
        "{body}"
    );
    assert_eq!(fx::titles(&app, book).await, ["a", "frozen", "c"]);
    let positions: Vec<i64> = fx::chapters(&app, book).await.iter().map(|row| row.2).collect();
    assert_eq!(positions, [1, 2, 3]);
    let audits = fx::audits(&app).await;
    assert_eq!(
        audits,
        vec![(
            "resource.reordered".to_owned(),
            "denied".to_owned(),
            "chapters".to_owned(),
            Some(ids[1].to_string())
        )],
        "the frozen row's own denied row"
    );
}

#[laravel::test(app = app)]
async fn rows_the_actor_cant_update_wall_in_a_respacing(app: Application) {
    let fixed = fx::token(&app, "fixed").await;
    let (book, ids) = fx::book(&app, "Walled", &[("fixed", 1), ("a", 2), ("fixed", 3), ("b", 4000)]).await;
    // Between the two fixed rows there is no room, and the fixed rows can't move.
    let (status, body) = fx::after(&app, &fixed, ids[3], Some(ids[0])).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(
        body["error"]["message"], "There's no room to move it there: rows next to it can't be changed by you.",
        "{body}"
    );
    assert_eq!(fx::titles(&app, book).await, ["fixed", "a", "fixed", "b"]);
    // Past the last fixed row there is.
    let (status, body) = fx::after(&app, &fixed, ids[1], Some(ids[2])).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["fixed", "fixed", "a", "b"]);
}

#[laravel::test(app = app)]
async fn rows_the_actor_cant_see_are_never_written(app: Application) {
    let scoped = fx::token(&app, "scoped").await;
    let (book, ids) = fx::book(&app, "Hidden", &[("a", 1), ("hidden", 2), ("b", 3), ("c", 4)]).await;
    let (status, body) = fx::after(&app, &scoped, ids[3], Some(ids[0])).await;
    assert_eq!(status, 200, "{body}");
    let stored = fx::chapters(&app, book).await;
    let hidden = stored.iter().find(|row| row.1 == "hidden").expect("hidden");
    assert_eq!(hidden.2, 2, "the hidden row keeps its position: {stored:?}");
    // The hidden row is no neighbour either.
    let (status, body) = fx::after(&app, &scoped, ids[0], Some(ids[1])).await;
    assert_eq!(status, 422, "{body}");
    let (status, body) = fx::after(&app, &scoped, ids[1], None).await;
    assert_eq!(status, 404, "{body}");
}

#[laravel::test(app = app)]
async fn an_unscoped_list_past_its_range_appends_by_one_then_respaces(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let max = i64::from(i32::MAX);
    let ids = fx::insert(
        &app,
        "m44_categories",
        vec![
            laravel::db::Values::new().set("name", "a").set("position", max - 2000),
            laravel::db::Values::new().set("name", "b").set("position", max - 1),
            laravel::db::Values::new().set("name", "c").set("position", max),
        ],
    )
    .await;
    // `max + STEP` and `max + 1` both pass the column's range: the create is refused.
    let response = app
        .post(format!("{}/resources/categories", fx::API))
        .token(&editor)
        .json(json!({ "name": "d" }))
        .await;
    let body: serde_json::Value = response.json();
    assert_eq!(response.status(), 422, "{body}");
    assert_eq!(
        body["error"]["fields"]["position"][0], "There's no position left at the end of this list.",
        "{body}"
    );
    // A move to the bottom past `i32::MAX` respaces the rows below it instead.
    let (status, body) = fx::reorder(
        &app,
        &editor,
        "categories",
        json!({ "id": ids[0], "before": null }),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let position = body["position"].as_i64().expect("position");
    assert!(position <= max, "{body}");
}

/// A partition of 1000 rows moves; one more row and the move is `422 reorder.too_large`, naming
/// no field.
#[laravel::test(app = app)]
async fn a_partition_past_1000_rows_is_too_large(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let rows: Vec<(String, i64)> = (0..1000).map(|i| (format!("r{i}"), (i + 1) * 1024)).collect();
    let named: Vec<(&str, i64)> = rows
        .iter()
        .map(|(title, position)| (title.as_str(), *position))
        .collect();
    let (book, ids) = fx::book(&app, "Long", &named).await;
    let (status, body) = fx::after(&app, &editor, ids[999], None).await;
    assert_eq!(status, 200, "{body}");
    fx::insert(
        &app,
        "m44_chapters",
        vec![
            laravel::db::Values::new()
                .set("book_id", book)
                .set("title", "one more")
                .set("position", 2_000_000),
        ],
    )
    .await;
    let (status, body) = fx::after(&app, &editor, ids[0], None).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["error"]["key"], "reorder.too_large", "{body}");
    assert!(body["error"]["fields"].is_null(), "{body}");
}

/// A respacing move leaves one Ok `resource.reordered` row per row it wrote, the moved one and
/// each renumbered one, all with the request's trace id.
#[laravel::test(app = app)]
async fn a_respacing_audits_every_written_row_under_one_trace(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(
        &app,
        "Audited",
        &[("a", 1), ("b", 2), ("c", 3), ("d", 4000), ("e", 5000)],
    )
    .await;
    let before = fx::chapters(&app, book).await;
    fx::clear_audits(&app).await;
    let response = app
        .patch(format!("{}/resources/chapters/reorder", fx::API))
        .token(&editor)
        .header("x-request-id", "m44-respace-trace")
        .json(json!({ "id": ids[4], "after": ids[0] }))
        .await;
    let body: serde_json::Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let after = fx::chapters(&app, book).await;
    let mut written: Vec<String> = after
        .iter()
        .filter(|row| before.iter().find(|was| was.0 == row.0).map(|was| was.2) != Some(row.2))
        .map(|row| row.0.to_string())
        .collect();
    written.sort();
    assert_eq!(
        written.len() as u64,
        body["renumbered"].as_u64().expect("renumbered") + 1,
        "{body}"
    );
    let rows = app
        .scope(async move || {
            #[derive(laravel::db::FromRow)]
            struct Audit {
                event: String,
                outcome: String,
                record_id: Option<String>,
                trace_id: String,
            }
            laravel::db::table("backroom_audit_logs").get::<Audit>().await
        })
        .await
        .expect("audits");
    let mut audited: Vec<String> = rows
        .iter()
        .map(|row| {
            assert_eq!(
                (row.event.as_str(), row.outcome.as_str(), row.trace_id.as_str()),
                ("resource.reordered", "ok", "m44-respace-trace")
            );
            row.record_id.clone().expect("a record")
        })
        .collect();
    audited.sort();
    assert_eq!(audited, written);
}
