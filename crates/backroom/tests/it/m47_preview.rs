//! The dry-run reply a save's preview reads: who wrote each value (`origin`), each inline row's
//! changes, the relation titles of what it shows (`labels`, HTTP only), and nothing a read of the
//! row wouldn't show.

use crate::common;
use crate::m47_fixtures::{
    API, agent, app, change, doc, part, parts_version, preview_create, preview_update, read, target,
};

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// An editor of team 1 whose `steal` claim names `steal`.
async fn editor(app: &Application, steal: Option<i64>) -> String {
    let claims = match steal {
        Some(steal) => json!({ "team_id": 1, "steal": steal }),
        None => json!({ "team_id": 1 }),
    };
    agent(app, "agent:m47-editor", &["editor"], claims).await
}

/// Counts the statements that read `table` from now on (with `sets`, only those that ask for a set
/// of keys).
async fn counter(app: &Application, table: &'static str, sets: bool) -> Arc<AtomicUsize> {
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains(table) && (!sets || query.sql.to_lowercase().contains(" in (")) {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    seen
}

#[laravel::test(app = app)]
async fn a_value_the_hook_sets_is_derived_and_the_bodys_own_has_no_origin(app: Application) {
    let id = doc(&app, 1, "Plain", None).await;
    let editor = editor(&app, None).await;
    let (status, body) = preview_update(&app, &editor, id, json!({ "qty": 3 })).await;
    assert_eq!(status, 200, "{body}");
    let total = change(&body["changes"], "total").expect("total");
    assert_eq!(total["before"], 0, "{body}");
    assert_eq!(total["after"], 30, "{body}");
    assert_eq!(total["origin"], "derived", "{body}");
    let qty = change(&body["changes"], "qty").expect("qty");
    assert!(qty.get("origin").is_none(), "{body}");
}

#[laravel::test(app = app)]
async fn server_values_and_the_tenant_stamp_are_the_servers(app: Application) {
    let seed = target(&app, 1, "Seed").await;
    let creator = agent(
        &app,
        "agent:m47-creator",
        &["editor"],
        json!({ "team_id": 1, "seed": seed }),
    )
    .await;
    let (status, body) = preview_create(&app, &creator, "docs", json!({ "title": "New" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        change(&body["changes"], "team_id").expect("team")["origin"],
        "server",
        "{body}"
    );
    let seeded = change(&body["changes"], "seed_id").expect("seed");
    assert_eq!(seeded["origin"], "server", "{body}");
    assert_eq!(seeded["after"], seed, "{body}");
    assert!(
        change(&body["changes"], "title")
            .expect("title")
            .get("origin")
            .is_none()
    );
    // The unlocked create path names its server values too (a hand-written store without
    // transactions, whose default fills `status`).
    let staff = agent(&app, "agent:m47-staff", &["platform"], json!({})).await;
    let (status, body) = preview_create(&app, &staff, "notes", json!({ "body": "Hi" })).await;
    assert_eq!(status, 200, "{body}");
    let filled = change(&body["changes"], "status").expect("status");
    assert_eq!(filled["after"], "draft", "{body}");
    assert_eq!(filled["origin"], "server", "{body}");
}

#[laravel::test(app = app)]
async fn the_hook_writing_what_the_body_sent_is_still_derived(app: Application) {
    let id = doc(&app, 1, "Plain", None).await;
    let editor = editor(&app, None).await;
    let (status, body) = preview_update(&app, &editor, id, json!({ "title": "echo" })).await;
    assert_eq!(status, 200, "{body}");
    let title = change(&body["changes"], "title").expect("title");
    assert_eq!(title["after"], "echo", "{body}");
    assert_eq!(title["origin"], "derived", "{body}");
    // An inline row's hook alike.
    let kept = part(&app, 1, id, "p", None, 1).await;
    let version = parts_version(&app, &editor, id).await;
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "parts": { "rows": [{ "id": kept, "label": "echo" }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
    let label = change(&row["changes"], "label").expect("label");
    assert_eq!(
        (label["after"].clone(), label["origin"].clone()),
        (json!("echo"), json!("derived")),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn inline_rows_list_each_created_updated_and_deleted_row(app: Application) {
    let id = doc(&app, 1, "Parts", None).await;
    let kept = part(&app, 1, id, "kept", None, 1).await;
    let untouched = part(&app, 1, id, "same", None, 2).await;
    let removed = part(&app, 1, id, "gone", None, 3).await;
    let editor = editor(&app, None).await;
    let version = parts_version(&app, &editor, id).await;
    let rows = json!([
        { "id": kept, "label": "other" },
        { "id": untouched },
        { "label": "fresh", "qty": 2 },
    ]);
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "parts": { "rows": rows, "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let parts = change(&body["changes"], "parts").expect("parts");
    assert_eq!(
        (
            parts["create"].clone(),
            parts["update"].clone(),
            parts["delete"].clone()
        ),
        (json!(1), json!(1), json!(1)),
        "{body}"
    );
    let rows = parts["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3, "the untouched row is left out: {body}");
    assert_eq!(rows[0]["change"], "update", "{body}");
    assert_eq!(rows[0]["index"], 0, "{body}");
    assert_eq!(rows[0]["id"], kept.to_string(), "{body}");
    let label = change(&rows[0]["changes"], "label").expect("label");
    assert_eq!(
        (label["before"].clone(), label["after"].clone()),
        (json!("kept"), json!("other")),
        "{body}"
    );
    assert!(change(&rows[0]["changes"], "secret").is_none(), "{body}");
    assert_eq!(rows[0]["changes_hidden"], 1, "the hook writes the secret: {body}");
    assert_eq!(rows[1]["change"], "create", "{body}");
    assert_eq!(rows[1]["index"], 2, "{body}");
    assert!(rows[1].get("id").is_none(), "{body}");
    assert_eq!(change(&rows[1]["changes"], "qty").expect("qty")["after"], 2, "{body}");
    assert_eq!(
        rows[2],
        json!({ "change": "delete", "id": removed.to_string() }),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn labels_name_what_the_changes_show_that_the_actor_may_list(app: Application) {
    let old = target(&app, 1, "Old").await;
    let new = target(&app, 1, "New").await;
    let hidden = target(&app, 1, "Hidden").await;
    let id = doc(&app, 1, "Labels", Some(old)).await;
    let editor = editor(&app, None).await;
    let (status, body) = preview_update(&app, &editor, id, json!({ "target_id": new })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["labels"]["target_id"][old.to_string()], "Old", "{body}");
    assert_eq!(body["labels"]["target_id"][new.to_string()], "New", "{body}");
    // A stored target outside the actor's `List` scope keeps its key but gets no title.
    let elsewhere = doc(&app, 1, "Elsewhere", Some(hidden)).await;
    let (status, body) = preview_update(&app, &editor, elsewhere, json!({ "target_id": new })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        change(&body["changes"], "target_id").expect("target")["before"],
        hidden,
        "{body}"
    );
    assert!(body["labels"]["target_id"].get(hidden.to_string()).is_none(), "{body}");
    assert!(!body.to_string().contains("Hidden"), "{body}");
    // An inline change's labels are the child's relation titles.
    let version = parts_version(&app, &editor, id).await;
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "parts": { "rows": [{ "label": "a", "target_id": new }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let parts = change(&body["changes"], "parts").expect("parts");
    assert_eq!(parts["labels"]["target_id"][new.to_string()], "New", "{body}");
}

#[laravel::test(app = app)]
async fn a_many_fields_labels_name_only_the_tags_the_actor_may_list(app: Application) {
    use crate::m47_fixtures::insert;
    use laravel::db::Values;
    let tag = async |name: &str| insert(&app, "m47_tags", Values::new().set("name", name)).await;
    let (red, blue, hidden) = (tag("Red").await, tag("Blue").await, tag("Hidden").await);
    let id = doc(&app, 1, "Tagged", None).await;
    for linked in [red, hidden] {
        app.scope(async move || {
            common::insert_rows(
                "m47_doc_tag",
                vec![Values::new().set("doc_id", id).set("tag_id", linked)],
            )
            .await
        })
        .await
        .expect("linked");
    }
    let editor = editor(&app, None).await;
    // Both sides name what the actor lists; a removed tag outside its scope keeps its key only.
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "tags": { "add": [blue], "remove": [red, hidden] } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        *change(&body["changes"], "tags").expect("tags"),
        json!({ "field": "tags", "add": [blue], "remove": [red, hidden] }),
        "{body}"
    );
    assert_eq!(
        body["labels"]["tags"],
        json!({ red.to_string(): "Red", blue.to_string(): "Blue" }),
        "{body}"
    );
    assert!(!body.to_string().contains("Hidden"), "{body}");
    // Adding one is refused as a key that names nothing is.
    let mut refusals = Vec::new();
    for key in [hidden, 999_999] {
        let (status, mut body) = preview_update(&app, &editor, id, json!({ "tags": { "add": [key] } })).await;
        assert_eq!(status, 422, "{body}");
        body["error"]["trace_id"].take();
        refusals.push(body);
    }
    assert_eq!(refusals[0], refusals[1]);
}

#[laravel::test(app = app)]
async fn an_import_check_projects_only_the_rows_it_samples(app: Application) {
    use crate::m39_fixtures::{checked_on, fake_local};
    let _disk = fake_local(&app).await;
    let linked = target(&app, 1, "Linked").await;
    let editor = editor(&app, None).await;
    // The tenant check's reads of the targets by a set of keys.
    let sets = counter(&app, "m47_targets", true).await;
    let mut costs = Vec::new();
    for rows in [1, 2, 21, 23] {
        let csv: String = std::iter::once("title,target_id\n".to_owned())
            .chain((0..rows).map(|row| format!("Row {row},{linked}\n")))
            .collect();
        let before = sets.load(Ordering::SeqCst);
        let run = checked_on(
            &app,
            &editor,
            "docs",
            "docs.csv",
            csv.as_bytes(),
            json!({ "mode": "create" }),
        )
        .await;
        assert_eq!(run["status"], "succeeded", "{run}");
        let report = &run["result"]["data"];
        assert_eq!(report["would_create"], rows, "{report}");
        costs.push(sets.load(Ordering::SeqCst) - before);
    }
    // A sampled row's changes show as a read would, so each costs the check; one past the twenty
    // samples is only counted, and costs nothing.
    assert!(costs[1] > costs[0], "{costs:?}");
    assert_eq!(costs[2], costs[3], "{costs:?}");
}

#[laravel::test(app = app)]
async fn mcp_and_acting_answer_rows_and_origins_without_labels(app: Application) {
    let new = target(&app, 1, "New").await;
    let id = doc(&app, 1, "Mcp", None).await;
    let editor = editor(&app, None).await;
    let version = parts_version(&app, &editor, id).await;
    let dry = common::mcp_call(
        &app,
        &editor,
        "docs_update",
        json!({
            "id": id.to_string(),
            "qty": 2,
            "target_id": new,
            "parts": { "rows": [{ "label": "a", "target_id": new }], "version": version },
            "dry_run": true,
        }),
    )
    .await;
    assert_eq!(dry["status"], "dry_run", "{dry}");
    assert_eq!(
        change(&dry["changes"], "total").expect("total")["origin"],
        "derived",
        "{dry}"
    );
    assert_eq!(
        change(&dry["changes"], "parts").expect("parts")["rows"][0]["change"],
        "create",
        "{dry}"
    );
    assert!(dry.get("labels").is_none(), "{dry}");
    assert!(
        change(&dry["changes"], "parts").expect("parts").get("labels").is_none(),
        "{dry}"
    );
    let acting = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = Actor::agent("agent:m47-acting")
                .roles(["editor"])
                .claims(backroom::claims::Claims::from_json(&json!({ "team_id": 1 })).expect("claims"));
            rt.acting_as(actor)
                .resource("docs")
                .update_dry_run(&id.to_string(), json!({ "qty": 4, "target_id": new }), None)
                .await
        })
        .await
        .expect("dry run");
    let total = acting
        .changes
        .iter()
        .find(|change| change["field"] == "total")
        .expect("total");
    assert_eq!(total["origin"], "derived");
    assert!(acting.labels.is_empty(), "{:?}", acting.labels);
}

#[laravel::test(app = app)]
async fn the_kernel_dry_runs_the_import_check_uses_look_no_label_up(app: Application) {
    let new = target(&app, 1, "New").await;
    let id = doc(&app, 1, "Import", None).await;
    let seen = counter(&app, "m47_targets", false).await;
    let start = seen.load(Ordering::SeqCst);
    let answers = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = Actor::agent("agent:m47-editor")
                .roles(["editor"])
                .claims(backroom::claims::Claims::from_json(&json!({ "team_id": 1 })).expect("claims"));
            let ctx = rt.context(actor, backroom::Surface::App, "t");
            let created = backroom::security::enforce::create_dry_run(
                &rt,
                &ctx,
                "docs",
                json!({ "title": "N", "target_id": new })
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            )
            .await?;
            let updated = backroom::security::enforce::update_dry_run(
                &rt,
                &ctx,
                "docs",
                &id.to_string(),
                json!({ "target_id": new }).as_object().cloned().unwrap_or_default(),
                None,
            )
            .await?;
            Ok::<_, BackroomError>((created, updated))
        })
        .await
        .expect("dry runs");
    assert!(answers.0.labels.is_empty() && answers.1.labels.is_empty());
    assert_eq!(
        change(&json!(answers.1.changes), "target_id").expect("target")["after"],
        new
    );
    // The kernel's update reads the targets once, for the link check; the HTTP route adds one
    // title lookup on top.
    let kernel = {
        let before = seen.load(Ordering::SeqCst);
        app.scope(async move || {
            let rt = backroom::panel().await?;
            let actor = Actor::agent("agent:m47-editor")
                .roles(["editor"])
                .claims(backroom::claims::Claims::from_json(&json!({ "team_id": 1 })).expect("claims"));
            let ctx = rt.context(actor, backroom::Surface::App, "t");
            backroom::security::enforce::update_dry_run(
                &rt,
                &ctx,
                "docs",
                &id.to_string(),
                json!({ "target_id": new }).as_object().cloned().unwrap_or_default(),
                None,
            )
            .await
        })
        .await
        .expect("dry run");
        seen.load(Ordering::SeqCst) - before
    };
    assert!(start <= seen.load(Ordering::SeqCst));
    let editor = editor(&app, None).await;
    let before = seen.load(Ordering::SeqCst);
    let (status, body) = preview_update(&app, &editor, id, json!({ "target_id": new })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(seen.load(Ordering::SeqCst) - before, kernel + 1, "{body}");
}

#[laravel::test(app = app)]
async fn the_manifest_says_whether_a_resource_offers_the_preview(app: Application) {
    let staff = common::token(&app, "agent:m47-staff", ActorKind::Agent, &["platform", "admin"]).await;
    let response = app.get(format!("{API}/schema")).token(&staff).await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let resources = body["resources"].as_array().expect("resources");
    let flag = |slug: &str| {
        resources
            .iter()
            .find(|resource| resource["slug"] == slug)
            .map(|resource| resource["preview_changes"].clone())
    };
    assert_eq!(flag("docs"), Some(json!(true)), "{body}");
    assert_eq!(flag("notes"), Some(json!(false)), "the hand-written override: {body}");
    // Hiding the button doesn't close the route.
    let (status, body) = preview_create(&app, &staff, "notes", json!({ "body": "x" })).await;
    assert_eq!(status, 200, "{body}");
}

#[laravel::test(app = app)]
async fn a_blind_answer_has_no_origin_and_no_labels(app: Application) {
    let mine = target(&app, 1, "Mine").await;
    let id = doc(&app, 1, "Blind", None).await;
    let writer = agent(&app, "agent:m47-writer", &["writer"], json!({ "team_id": 1 })).await;
    let (status, body) = preview_update(&app, &writer, id, json!({ "target_id": mine, "qty": 2 })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["changes"],
        json!([{ "field": "target_id", "after": mine }, { "field": "qty", "after": 2 }]),
        "only the body, echoed: {body}"
    );
    assert!(body.get("labels").is_none(), "{body}");
    assert!(!body.to_string().contains("origin"), "{body}");
}

#[laravel::test(app = app)]
async fn blind_replacements_refuse_before_reading_any_children(app: Application) {
    let id = doc(&app, 1, "Blind", None).await;
    let kept = part(&app, 1, id, "stored-label", None, 1).await;
    let writer = agent(&app, "agent:m47-writer", &["writer"], json!({ "team_id": 1 })).await;
    let reads = counter(&app, "m47_parts", false).await;
    for parts in [
        json!({"rows":[]}),
        json!({"rows":[{"label":"new"}]}),
        json!({"rows":[{"id": kept, "label":"stored-label"}]}),
        json!({"rows":[{"id": kept, "label":"guess"}]}),
        json!({"rows":[{"id": kept},{"id": kept}]}),
        json!({"rows":[{"id": kept + 1}], "version": "guess"}),
    ] {
        for suffix in ["", "/dry-run"] {
            let response = app
                .patch(format!("{API}/resources/docs/records/{id}{suffix}"))
                .token(&writer)
                .json(json!({"parts":parts}))
                .await;
            response.assert_status(403);
            assert_eq!(
                response.json()["error"]["fields"],
                json!({"parts":["You can't change this field."]})
            );
        }
    }
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[laravel::test(app = app)]
async fn a_hand_written_tenant_bound_resource_boots_and_its_stamp_is_the_servers(app: Application) {
    let editor = editor(&app, None).await;
    let (status, body) = preview_create(&app, &editor, "shelves", json!({ "name": "Top" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        *change(&body["changes"], "team_id").expect("the stamp"),
        json!({ "field": "team_id", "after": 1, "origin": "server" }),
        "{body}"
    );
    let response = app
        .post(format!("{API}/resources/shelves"))
        .token(&editor)
        .json(json!({ "name": "Top" }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 201, "{body}");
    let id = body["data"]["id"].as_i64().expect("id");
    let team: Option<i64> = app
        .scope(async move || {
            laravel::db::table("m47_targets")
                .filter(laravel::db::col("id").eq(id))
                .value("team_id")
                .await
        })
        .await
        .expect("read");
    assert_eq!(team, Some(1), "the create is stamped with the actor's tenant");
}

#[laravel::test(app = app)]
async fn an_inline_rows_kernel_values_are_the_servers(app: Application) {
    let id = doc(&app, 1, "Kernel", None).await;
    let editor = editor(&app, None).await;
    let version = parts_version(&app, &editor, id).await;
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "parts": { "rows": [{ "label": "a" }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
    let key = change(&row["changes"], "doc_id").expect("parent key");
    assert_eq!(
        (key["after"].clone(), key["origin"].clone()),
        (json!(id), json!("server")),
        "{body}"
    );
    assert_eq!(
        change(&row["changes"], "position").expect("position")["origin"],
        "server",
        "{body}"
    );
    assert_eq!(
        change(&row["changes"], "team_id").expect("tenant")["origin"],
        "server",
        "{body}"
    );
    // A new doc's key isn't known yet: the server sets it, with no value to show.
    let (status, body) = preview_create(
        &app,
        &editor,
        "docs",
        json!({ "title": "New", "parts": { "rows": [{ "label": "a" }] } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
    let key = change(&row["changes"], "doc_id").expect("parent key");
    assert_eq!(
        *key,
        json!({ "field": "doc_id", "after": null, "origin": "server" }),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn the_hidden_count_counts_written_fields_whatever_their_value(app: Application) {
    let id = doc(&app, 1, "Hidden", None).await;
    let kept = part(&app, 1, id, "p", None, 1).await;
    let editor = editor(&app, None).await;
    let version = parts_version(&app, &editor, id).await;
    let mut counts = Vec::new();
    // `same` writes the stored secret again, `other` another one.
    for note in ["same", "other"] {
        let (status, body) = preview_update(
            &app,
            &editor,
            id,
            json!({ "note": note, "parts": { "rows": [{ "id": kept, "label": note }], "version": version } }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        let row = change(&body["changes"], "parts").expect("parts")["rows"][0].clone();
        counts.push((body["changes_hidden"].clone(), row["changes_hidden"].clone()));
        assert!(
            !body.to_string().contains("s3") && !body.to_string().contains("p3"),
            "{body}"
        );
        assert!(change(&body["changes"], "secret").is_none(), "{body}");
    }
    assert_eq!(
        counts[0], counts[1],
        "the hidden value equal to the stored one counts the same"
    );
    assert_eq!(counts[0], (json!(1), json!(1)), "{counts:?}");
}

/// A stored doc and part of team 1 holding a legacy link to team 2's target.
async fn legacy(app: &Application) -> (i64, i64, i64, i64) {
    let mine = target(app, 1, "Mine").await;
    let theirs = target(app, 2, "Theirs").await;
    let id = doc(app, 1, "Legacy", Some(theirs)).await;
    let part = part(app, 1, id, "old", Some(theirs), 1).await;
    (mine, theirs, id, part)
}

#[laravel::test(app = app)]
async fn a_legacy_link_never_shows_in_a_preview(app: Application) {
    let (mine, theirs, id, kept) = legacy(&app).await;
    let editor = editor(&app, None).await;
    let hidden = theirs.to_string();
    // A read hides it.
    let stored = read(&app, &editor, id).await;
    assert!(stored["data"]["target_id"].is_null(), "{stored}");
    assert!(stored["inline"]["parts"]["rows"][0]["target_id"].is_null(), "{stored}");
    let version = parts_version(&app, &editor, id).await;
    let bodies = [
        // An unrelated change.
        json!({ "note": "n", "parts": { "rows": [{ "id": kept, "label": "renamed" }], "version": version } }),
        // Hooks that write the link back unchanged.
        json!({ "title": "keep", "parts": { "rows": [{ "id": kept, "label": "keep" }], "version": version } }),
    ];
    for sent in bodies {
        let (status, body) = preview_update(&app, &editor, id, sent).await;
        assert_eq!(status, 200, "{body}");
        assert!(change(&body["changes"], "target_id").is_none(), "{body}");
        let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
        assert!(change(&row["changes"], "target_id").is_none(), "{body}");
        assert!(!body.to_string().contains("Theirs"), "{body}");
        assert!(
            body["labels"]
                .get("target_id")
                .is_none_or(|labels| labels.get(&hidden).is_none()),
            "{body}"
        );
    }
    // Hooks that swap the hidden link for another hidden one: the raw keys differ, but a read
    // shows `null` before and after, so nothing shows.
    let other = target(&app, 2, "Elsewhere").await;
    let swapper = self::editor(&app, Some(other)).await;
    let (status, body) = preview_update(
        &app,
        &swapper,
        id,
        json!({ "title": "steal", "parts": { "rows": [{ "id": kept, "label": "steal" }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(change(&body["changes"], "target_id").is_none(), "{body}");
    let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
    assert!(change(&row["changes"], "target_id").is_none(), "{body}");
    assert!(
        !body.to_string().contains("Theirs") && !body.to_string().contains("Elsewhere"),
        "{body}"
    );
    // Moving the link into the actor's tenant shows the hidden side as a read does.
    let (status, body) = preview_update(
        &app,
        &editor,
        id,
        json!({ "target_id": mine, "parts": { "rows": [{ "id": kept, "target_id": mine }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        *change(&body["changes"], "target_id").expect("target"),
        json!({ "field": "target_id", "before": null, "after": mine }),
        "{body}"
    );
    let row = &change(&body["changes"], "parts").expect("parts")["rows"][0];
    assert_eq!(
        *change(&row["changes"], "target_id").expect("target"),
        json!({ "field": "target_id", "before": null, "after": mine }),
        "{body}"
    );
    assert!(!body.to_string().contains("Theirs"), "{body}");
}

#[laravel::test(app = app)]
async fn a_foreign_key_a_hook_or_the_server_assigns_never_shows(app: Application) {
    let mine = target(&app, 1, "Mine").await;
    let theirs = target(&app, 2, "Theirs").await;
    let id = doc(&app, 1, "Mine", Some(mine)).await;
    let kept = part(&app, 1, id, "old", Some(mine), 1).await;
    let thief = editor(&app, Some(theirs)).await;
    let version = parts_version(&app, &thief, id).await;
    let (status, body) = preview_update(
        &app,
        &thief,
        id,
        json!({ "title": "steal", "parts": { "rows": [{ "id": kept, "label": "steal" }, { "label": "steal" }], "version": version } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let stolen = change(&body["changes"], "target_id").expect("target");
    assert_eq!(
        *stolen,
        json!({ "field": "target_id", "before": mine, "after": null, "origin": "derived" }),
        "{body}"
    );
    let rows = &change(&body["changes"], "parts").expect("parts")["rows"];
    assert_eq!(
        *change(&rows[0]["changes"], "target_id").expect("kept row"),
        json!({ "field": "target_id", "before": mine, "after": null, "origin": "derived" }),
        "{body}"
    );
    assert_eq!(
        *change(&rows[1]["changes"], "target_id").expect("new row"),
        json!({ "field": "target_id", "after": null, "origin": "derived" }),
        "{body}"
    );
    assert!(!body.to_string().contains("Theirs"), "{body}");
    assert!(
        !body["labels"].to_string().contains(&theirs.to_string()),
        "no title for the hidden key: {body}"
    );
    // A server value on create.
    let seeded = agent(
        &app,
        "agent:m47-seeded",
        &["editor"],
        json!({ "team_id": 1, "seed": theirs }),
    )
    .await;
    let (status, body) = preview_create(&app, &seeded, "docs", json!({ "title": "New" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        *change(&body["changes"], "seed_id").expect("seed"),
        json!({ "field": "seed_id", "after": null, "origin": "server" }),
        "{body}"
    );
    assert!(!body.to_string().contains("Theirs"), "{body}");
}

#[laravel::test(app = app)]
async fn whether_the_body_guessed_the_hidden_key_changes_nothing(app: Application) {
    let mine = target(&app, 1, "Mine").await;
    let other = target(&app, 1, "Other").await;
    let theirs = target(&app, 2, "Theirs").await;
    let id = doc(&app, 1, "Mine", Some(mine)).await;
    let kept = part(&app, 1, id, "old", Some(mine), 1).await;
    let thief = editor(&app, Some(theirs)).await;
    let version = parts_version(&app, &thief, id).await;
    let preview = |guess: Value| {
        json!({
            "title": "steal",
            "target_id": guess,
            "parts": { "rows": [{ "id": kept, "label": "steal", "target_id": guess }], "version": version },
        })
    };
    // From a link the actor reads, the hooks assign the hidden key: the answer is the same whether
    // the body sent another visible key, no key, or (refused like any key it can't see) the
    // hidden one itself.
    let mut answers = Vec::new();
    for guess in [json!(other), json!(null)] {
        let (status, body) = preview_update(&app, &thief, id, preview(guess)).await;
        assert_eq!(status, 200, "{body}");
        answers.push((body["changes"].clone(), body["changes_hidden"].clone()));
    }
    assert_eq!(answers[0], answers[1], "the guess changes nothing in the answer");
    assert_eq!(
        *change(&answers[0].0, "target_id").expect("target"),
        json!({ "field": "target_id", "before": mine, "after": null, "origin": "derived" }),
    );
    let row = &change(&answers[0].0, "parts").expect("parts")["rows"][0];
    assert_eq!(
        *change(&row["changes"], "target_id").expect("row target"),
        json!({ "field": "target_id", "before": mine, "after": null, "origin": "derived" }),
    );
    let mut refusals = Vec::new();
    for guess in [theirs, 999_999] {
        let (status, mut body) = preview_update(&app, &thief, id, preview(json!(guess))).await;
        assert_eq!(status, 422, "{body}");
        body["error"]["trace_id"].take();
        refusals.push(body);
    }
    assert_eq!(
        refusals[0], refusals[1],
        "the hidden key is refused as a missing one is"
    );
}

#[laravel::test(app = app)]
async fn inline_link_hiding_and_labels_cost_one_query_per_field(app: Application) {
    let mine = target(&app, 1, "Mine").await;
    let editor = editor(&app, None).await;
    // The link check's and the titles' reads ask for a set of keys (`in (…)`); the relation check
    // of each submitted key is a read of its own, per row, and isn't counted.
    let seen = counter(&app, "m47_targets", true).await;
    let mut costs = Vec::new();
    for count in [1, 5] {
        let id = doc(&app, 1, "Batch", None).await;
        let version = parts_version(&app, &editor, id).await;
        let rows: Vec<Value> = (0..count)
            .map(|at| json!({ "label": format!("p{at}"), "target_id": mine }))
            .collect();
        let start = seen.load(Ordering::SeqCst);
        let (status, body) = preview_update(
            &app,
            &editor,
            id,
            json!({ "parts": { "rows": rows, "version": version } }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            change(&body["changes"], "parts").expect("parts")["labels"]["target_id"][mine.to_string()],
            "Mine",
            "{body}"
        );
        costs.push(seen.load(Ordering::SeqCst) - start);
    }
    assert_eq!(costs[0], costs[1], "five rows cost what one does: {costs:?}");
}

#[laravel::test(app = app)]
async fn blind_inline_guesses_have_the_same_refusal_in_preview_and_write(app: Application) {
    let id = doc(&app, 1, "Blind", None).await;
    let kept = part(&app, 1, id, "stored-label", None, 1).await;
    let adder = agent(&app, "agent:m47-adder", &["adder"], json!({ "team_id": 1 })).await;
    let writer = agent(&app, "agent:m47-writer", &["writer"], json!({ "team_id": 1 })).await;
    let both = async |token: &str, body: Value| {
        let (preview, reply) = preview_update(&app, token, id, body.clone()).await;
        let response = app
            .patch(format!("{API}/resources/docs/records/{id}"))
            .token(token)
            .json(&body)
            .await;
        (preview, reply, response.status().as_u16())
    };
    let rows = |label: &str| json!({ "parts": { "rows": [{ "id": kept, "label": label }] } });
    let (preview, reply, write) = both(&adder, rows("stored-label")).await;
    assert_eq!((preview, write), (403, 403), "{reply}");
    let first = reply["error"]["fields"].clone();
    let (preview, reply, write) = both(&adder, rows("guess")).await;
    assert_eq!((preview, write), (403, 403), "{reply}");
    assert_eq!(first, reply["error"]["fields"]);
    assert_eq!(
        reply["error"]["fields"]["parts"],
        json!(["You can't change this field."]),
        "{reply}"
    );
    for total in [0, 99] {
        let (preview, reply, write) = both(&writer, json!({ "total": total })).await;
        assert_eq!(
            (preview, write),
            (403, 403),
            "the parent's gate ignores the value: {reply}"
        );
    }
}

#[laravel::test(app = app)]
async fn masked_links_do_not_change_record_or_set_versions(app: Application) {
    use laravel::db::{Values, col, table};
    let (mine, _, id, kept) = legacy(&app).await;
    let token = editor(&app, None).await;
    let old = read(&app, &token, id).await;
    let other = target(&app, 2, "Other").await;
    for target in [other, mine] {
        app.scope(async move || {
            for (name, key) in [("m47_docs", id), ("m47_parts", kept)] {
                table(name)
                    .filter(col("id").eq(key))
                    .update(Values::new().set("target_id", target))
                    .await
                    .expect("swap link");
            }
        })
        .await;
        let new = read(&app, &token, id).await;
        assert_eq!(new["version"] == old["version"], target == other);
        assert_eq!(
            new["inline"]["parts"]["version"] == old["inline"]["parts"]["version"],
            target == other
        );
        for suffix in ["/dry-run", ""] {
            let response = app
                .patch(format!("{API}/resources/docs/records/{id}{suffix}"))
                .token(&token)
                .header("if-match", format!("\"{}\"", old["version"].as_str().unwrap()))
                .json(
                    json!({"parts":{"rows":[{"id":kept, "label":"old"}],"version":old["inline"]["parts"]["version"]}}),
                )
                .await;
            response.assert_status(if target == other { 200 } else { 409 });
        }
    }
}

#[laravel::test(app = app)]
async fn masked_inline_links_are_checked_even_when_the_key_matches(app: Application) {
    let (_, theirs, id, kept) = legacy(&app).await;
    let other = target(&app, 2, "Other").await;
    let token = editor(&app, None).await;
    let before = read(&app, &token, id).await;
    let version = &before["inline"]["parts"]["version"];
    for suffix in ["/dry-run", ""] {
        let mut errors = Vec::new();
        for key in [theirs, other] {
            let response = app
                .patch(format!("{API}/resources/docs/records/{id}{suffix}"))
                .token(&token)
                .json(json!({"parts":{"rows":[{"id":kept, "target_id":key}],"version":version}}))
                .await;
            response.assert_status(422);
            errors.push(response.json()["error"]["fields"].clone());
        }
        assert_eq!(errors[0], errors[1]);
        assert_eq!(read(&app, &token, id).await["inline"], before["inline"]);
    }
}

mod conditional {
    use crate::m47_fixtures::Target;
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m47_docs")]
    #[derive(Admin)]
    pub struct Memo {
        pub id: i64,
        pub team_id: i64,
        pub target_id: Option<i64>,
        #[belongs_to]
        pub target: BelongsTo<Option<Target>>,
        pub title: String,
        pub note: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for Memo {
        fn options(o: &mut Options<Self>) {
            o.tenant(Memo::team_id);
        }
        fn fields(f: &mut Fields<Self>) {
            f.field(Memo::id);
            f.field(Memo::target_id);
            f.field(Memo::title).readonly_when(field(Memo::target_id).is_not_null());
            f.field(Memo::note)
                .visible_when(field(Memo::target_id).is_not_null())
                .required_when(field(Memo::target_id).is_not_null());
        }
        fn policy() -> Policy<Self> {
            Policy::admins().allow(["editor"], Ops::READ | Ops::UPDATE)
        }
    }
}

fn conditional_app() -> Application {
    common::configure_with(crate::m47_fixtures::panel().discover(module_path!())).create()
}

#[laravel::test(app = conditional_app)]
async fn a_masked_link_cannot_decide_a_submitted_readonly_field(app: Application) {
    let (mine, _, id, _) = legacy(&app).await;
    let token = editor(&app, None).await;
    let path = format!("{API}/resources/memos/records/{id}");
    let read = app.get(&path).token(&token).await;
    read.assert_ok();
    assert_eq!(read.json()["data"]["target_id"], Value::Null);
    let mut errors = Vec::new();
    for suffix in ["/dry-run", ""] {
        for title in ["Legacy", "changed"] {
            for body in [
                json!({"title":title}),
                json!({"title":title, "target_id":mine, "note":"new"}),
            ] {
                let response = app.patch(format!("{path}{suffix}")).token(&token).json(body).await;
                response.assert_status(403);
                let mut error = response.json()["error"].clone();
                assert_eq!(error["key"], "refusal.controller_field", "{error}");
                error.as_object_mut().unwrap().remove("trace_id");
                errors.push(error);
            }
        }
    }
    assert!(errors.iter().all(|e| e == &errors[0]), "{errors:?}");
    assert_eq!(app.get(&path).token(&token).await.json()["data"]["title"], "Legacy");
}

#[laravel::test(app = conditional_app)]
async fn replacing_a_masked_link_uses_the_supplied_controller_for_visibility_and_requirement(app: Application) {
    let (mine, _, id, _) = legacy(&app).await;
    let token = editor(&app, None).await;
    let path = format!("{API}/resources/memos/records/{id}");
    for suffix in ["/dry-run", ""] {
        let send = |body: Value| app.patch(format!("{path}{suffix}")).token(&token).json(body);
        let retained = send(json!({"note":"new"})).await;
        retained.assert_status(403);
        assert_eq!(retained.json()["error"]["key"], "refusal.controller_field");
        let missing = send(json!({"target_id":mine})).await;
        missing.assert_status(422);
        assert!(missing.json()["error"]["fields"].get("note").is_some());
        send(json!({"target_id":mine,"note":"new"})).await.assert_ok();
        let data = app.get(&path).token(&token).await.json()["data"].clone();
        if suffix.is_empty() {
            assert_eq!(data["target_id"], mine);
            assert_eq!(data["note"], "new");
        } else {
            assert_eq!(data["target_id"], Value::Null);
            assert_eq!(data["note"], Value::Null);
        }
    }
}

#[laravel::test(app = app)]
async fn unlocked_updates_project_store_read_errors_in_writes_and_previews(app: Application) {
    let token = agent(&app, "agent:reader", &["platform", "read_error"], json!({})).await;
    for suffix in ["", "/dry-run"] {
        let reply = app
            .patch(format!("{API}/resources/notes/records/1{suffix}"))
            .token(&token)
            .json(json!({"body":"change"}))
            .await;
        reply.assert_status(422);
        let body = reply.json();
        assert_eq!(body["error"]["key"], "error.record_invalid", "{suffix} {body}");
        assert!(!body.to_string().contains("internal_column"));
        assert!(!body.to_string().contains("store sentinel"));
    }
}
