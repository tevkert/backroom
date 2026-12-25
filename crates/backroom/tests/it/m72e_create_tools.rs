//! The create tool's `idempotency_key`: offered where the store claims the key with the record and
//! no field of the record has the name, ignored by a dry run, and described for an agent bridge by
//! `ToolSpec::accepts_arbitrary_idempotency_key` on every tool that takes a key.

use crate::common;
use crate::m39_fixtures as m39;
use crate::m72e_create_keys as keys;
use backroom::prelude::*;
use backroom::tools::{ToolSpec, Toolset};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Pings, from a page.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn ping() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Pong."))
}

fn app() -> Application {
    common::configure_with(
        keys::panel()
            .discover(m39::MODULE)
            .page(Page::new("ops", "Operations").standalone_action(ping)),
    )
    .create()
}

fn args(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().cloned().expect("an object")
}

/// Whom a toolset acts for.
#[derive(Clone, Copy, Debug)]
enum Who {
    /// The person with this user id.
    Human(i64),
    /// An agent with role `admin`.
    Agent,
    /// A `Standard` agent with role `admin` acting for this user id (its deletes wait for them).
    Delegated(i64),
}

/// Runs `work` with a toolset for `who`.
async fn with_tools<T: Send + 'static>(
    app: &Application,
    who: Who,
    work: impl for<'a> AsyncFnOnce(&'a Toolset<'a>) -> Result<T, BackroomError> + Send + 'static,
) -> T {
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let acting = match who {
            Who::Human(id) => rt.user(id).await?,
            Who::Agent => {
                let token = common::admin_agent("tools").await.mode(AccessMode::Standard);
                rt.mint(token).await?.acting
            }
            Who::Delegated(owner) => {
                let mut actor = Actor::agent(format!("agent:user:{owner}/helper"))
                    .roles(["admin"])
                    .on_behalf_of(format!("user:{owner}"));
                actor.access_mode = AccessMode::Standard;
                rt.acting_as(actor)
            }
        };
        let ctx = acting.context().await?;
        let tools = Toolset::new(&rt, &ctx);
        work(&tools).await
    })
    .await
    .expect("toolset")
}

fn find<'a>(tools: &'a [ToolSpec], name: &str) -> &'a ToolSpec {
    tools.iter().find(|tool| tool.name == name).unwrap_or_else(|| {
        panic!(
            "no `{name}` in {:?}",
            tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>()
        )
    })
}

#[laravel::test(app = app)]
async fn tools_say_which_keys_any_caller_key_fits(app: Application) {
    let admin = common::user(&app, "tools@example.com", "admin").await;
    let tools = with_tools(&app, Who::Human(admin.id), async |tools| tools.list().await).await;
    let create = find(&tools, "notes_create");
    let key = &create.input_schema["properties"]["idempotency_key"];
    assert_eq!(key["maxLength"], 128, "{}", create.input_schema);
    assert!(create.accepts_arbitrary_idempotency_key());
    assert!(create.description.contains("idempotency_key"), "{}", create.description);
    // The key isn't part of the tool's JSON.
    let listed = serde_json::to_value(create).expect("json");
    assert!(!listed.to_string().contains("arbitrary"), "{listed}");

    // A record field of that name keeps its meaning.
    let tickets = find(&tools, "tickets_create");
    assert!(tickets.input_schema["properties"]["idempotency_key"].is_object());
    assert_ne!(tickets.input_schema["properties"]["idempotency_key"]["maxLength"], 128);
    assert!(!tickets.accepts_arbitrary_idempotency_key());
    // A store that can't claim the key takes none.
    let articles = find(&tools, "articles_create");
    assert!(articles.input_schema["properties"]["idempotency_key"].is_null());
    assert!(!articles.accepts_arbitrary_idempotency_key());

    // Every other tool that takes a key the caller makes up says so; an import commit's key
    // names its check.
    for name in [
        "articles_action_publish",
        "notes_restore",
        "invoices_attach",
        "invoices_detach",
    ] {
        let tool = find(&tools, name);
        assert!(tool.input_schema["properties"]["idempotency_key"].is_object(), "{name}");
        assert!(tool.accepts_arbitrary_idempotency_key(), "{name}");
    }
    let commit = find(&tools, "orders_import");
    assert!(commit.input_schema["properties"]["idempotency_key"].is_object());
    assert!(!commit.accepts_arbitrary_idempotency_key());
    for name in ["notes_list", "notes_get", "notes_delete", "notes_update"] {
        assert!(!find(&tools, name).accepts_arbitrary_idempotency_key(), "{name}");
    }
}

#[laravel::test(app = app)]
async fn the_create_tool_replays_its_key_and_a_dry_run_ignores_it(app: Application) {
    let (first, retry, _dry) = with_tools(&app, Who::Agent, async |tools| {
        let first = tools
            .call(
                "notes_create",
                args(json!({ "title": "tool-keyed", "idempotency_key": "tool-1" })),
            )
            .await?;
        let retry = tools
            .call(
                "notes_create",
                args(json!({ "title": "tool-keyed", "idempotency_key": "tool-1" })),
            )
            .await?;
        let dry = tools
            .call(
                "notes_create",
                args(json!({ "title": "tool-dry", "idempotency_key": "tool-2", "dry_run": true })),
            )
            .await?;
        Ok((first.value, retry.value, dry.value))
    })
    .await;
    assert_eq!(retry["data"]["id"], first["data"]["id"], "{retry}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m72e_notes WHERE title = 'tool-keyed'").await,
        1
    );
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m72e_notes WHERE title = 'tool-dry'").await,
        0
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = 'tool-2'"
        )
        .await,
        0,
        "a dry run claims nothing"
    );

    // A record's own `idempotency_key` is data: each call creates, and nothing is claimed.
    with_tools(&app, Who::Agent, async |tools| {
        for _ in 0..2 {
            tools
                .call(
                    "tickets_create",
                    args(json!({ "title": "ticket", "idempotency_key": "biz-1" })),
                )
                .await?;
        }
        Ok(())
    })
    .await;
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM m72e_notes WHERE title = 'ticket' AND idempotency_key = 'biz-1'"
        )
        .await,
        2
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = 'biz-1'"
        )
        .await,
        0
    );
}

/// The messages a refusal gives `field`, in English (none for another error).
fn field_messages(error: &BackroomError, field: &str) -> Vec<String> {
    match error {
        BackroomError::Validation { fields, .. } => fields
            .get(field)
            .map(|messages| messages.iter().map(|text| text.english().to_owned()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A create's key is a string: `null`, an empty string or any other value is refused on the
/// tool and in the kernel, and nothing is created; only a missing argument is no key.
#[laravel::test(app = app)]
async fn a_create_key_that_isnt_one_is_refused_not_dropped(app: Application) {
    let refusals = with_tools(&app, Who::Agent, async |tools| {
        let mut refusals = Vec::new();
        for key in [Value::Null, json!(""), json!(7), json!("x".repeat(129))] {
            let call = tools
                .call(
                    "notes_create",
                    args(json!({ "title": "not-keyed", "idempotency_key": key })),
                )
                .await;
            refusals.push(call.map(|_| ()));
        }
        Ok(refusals)
    })
    .await;
    for refusal in &refusals {
        let error = refusal.as_ref().expect_err("refused");
        assert_eq!(field_messages(error, "idempotency_key").len(), 1, "{error:?}");
    }
    let kernel = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let acting = rt.mint(common::admin_agent("kernel").await).await?.acting;
            let handle = acting
                .resource("notes")
                .create_keyed(json!({ "title": "not-keyed" }), "")
                .await;
            let long = acting
                .resource("notes")
                .create_keyed(json!({ "title": "not-keyed" }), &"k".repeat(129))
                .await;
            let builder = acting
                .create::<keys::Note>()
                .set(keys::Note::title, "not-keyed".to_owned())
                .idempotency_key("")
                .send()
                .await;
            Result::<_, BackroomError>::Ok([handle.map(|_| ()), long.map(|_| ()), builder.map(|_| ())])
        })
        .await
        .expect("kernel");
    for refusal in &kernel {
        let error = refusal.as_ref().expect_err("refused");
        assert_eq!(field_messages(error, "idempotency_key").len(), 1, "{error:?}");
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m72e_notes WHERE title = 'not-keyed'").await,
        0
    );
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_action_keys").await,
        0
    );
}

/// How a call that reads `idempotency_key` as its key refuses one that isn't a string.
const KEY_TYPE: &str = "Must be a string.";

/// What an import commit's key says it takes.
const IMPORT_KEY: &str = "Omit, or use `import:<check>`.";

/// The walk's delete tools: each reads a key whether or not it offers one.
const DELETES: [&str; 11] = [
    "articles_delete",
    "binders_delete",
    "documents_delete",
    "invoices_delete",
    "lines_delete",
    "memos_delete",
    "notes_delete",
    "orders_delete",
    "products_delete",
    "sheets_delete",
    "tickets_delete",
];

/// Plausible values for `tool`'s required arguments, so its call gets as far as reading its key:
/// `id` is the walk's record of the tool's resource (`ids`, by the tool name's prefix), any other
/// argument the first of its choices or a value of its type.
fn required(tool: &ToolSpec, ids: &[(&str, String)]) -> serde_json::Map<String, Value> {
    let schema = &tool.input_schema;
    let mut filled = serde_json::Map::new();
    for name in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let property = &schema["properties"][name];
        let value = if name == "id" {
            let id = ids
                .iter()
                .find(|(prefix, _)| tool.name.starts_with(&format!("{prefix}_")));
            json!(id.map_or("1", |(_, id)| id.as_str()))
        } else if let Some(first) = property["enum"].as_array().and_then(|choices| choices.first()) {
            first.clone()
        } else {
            let kind = match &property["type"] {
                Value::Array(kinds) => kinds.first().cloned().unwrap_or(Value::Null),
                kind => kind.clone(),
            };
            match kind.as_str() {
                Some("integer" | "number") => json!(1),
                Some("boolean") => json!(false),
                Some("array") => json!([]),
                Some("object") => json!({}),
                _ => json!("walk"),
            }
        };
        filled.insert(name.to_owned(), value);
    }
    filled
}

/// The fields a refusal names.
fn named_fields(error: &BackroomError) -> Vec<String> {
    match error {
        BackroomError::Validation { fields, .. } => fields.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Every listed tool's `accepts_arbitrary_idempotency_key` matches what it takes, for a person, an
/// agent and a `Standard` agent (whose hard deletes wait for their owner). Each call carries its
/// required arguments, so the key is what it reads last. With the flag, its schema has the key and
/// the call refuses a key that isn't a string: by name, or, where its refusal names no field,
/// differently from the same call without the key. A key without the flag is an import commit's
/// or a record field; without a key, the call never reads the argument as one.
#[laravel::test(app = app)]
async fn every_tool_says_whether_any_caller_key_fits(app: Application) {
    let admin = common::user(&app, "walk@example.com", "admin").await;
    // A record for the tools that take an `id`, so they reach their key.
    let ids = app
        .scope(async || {
            let note = laravel::db::table("m72e_notes")
                .insert_get_id(
                    laravel::db::Values::new()
                        .set("title", "walk".to_owned())
                        .set("status", "open".to_owned())
                        .set("created_at", laravel::time::Timestamp::now())
                        .set("updated_at", laravel::time::Timestamp::now()),
                    "id",
                )
                .await?;
            let invoice = laravel::db::table("m43_invoices")
                .insert_get_id(
                    laravel::db::Values::new()
                        .set("title", "walk".to_owned())
                        .set("total_cents", 0_i64),
                    "id",
                )
                .await?;
            Result::<_, BackroomError>::Ok(vec![("notes", note.to_string()), ("invoices", invoice.to_string())])
        })
        .await
        .expect("records");
    let mut flagged = std::collections::BTreeSet::new();
    let mut unflagged = std::collections::BTreeSet::new();
    for who in [Who::Human(admin.id), Who::Agent, Who::Delegated(admin.id)] {
        let ids = ids.clone();
        let checked = with_tools(&app, who, async move |tools| {
            let mut checked = Vec::new();
            for tool in tools.list().await? {
                let filled = required(&tool, &ids);
                let mut keyed = filled.clone();
                keyed.insert("idempotency_key".into(), json!(7));
                let probe = tools.call(&tool.name, keyed).await.err();
                // The same call without the key, for a refusal that names no field (it may run:
                // the walk's records are its own).
                let unnamed = tool.accepts_arbitrary_idempotency_key()
                    && probe.as_ref().is_some_and(|error| named_fields(error).is_empty());
                let without = match unnamed {
                    true => Some(format!("{:?}", tools.call(&tool.name, filled).await.map(|_| ()))),
                    false => None,
                };
                checked.push((tool, probe, without));
            }
            Ok(checked)
        })
        .await;
        for (tool, probe, without) in checked {
            let name = &tool.name;
            let key = &tool.input_schema["properties"]["idempotency_key"];
            let messages = probe
                .as_ref()
                .map(|error| field_messages(error, "idempotency_key"))
                .unwrap_or_default();
            if tool.accepts_arbitrary_idempotency_key() {
                assert_eq!(key["type"], "string", "{who:?} {name}: {key}");
                assert_ne!(key["description"], IMPORT_KEY, "{who:?} {name}");
                let Some(error) = &probe else {
                    panic!("{who:?} {name}: a key of 7 ran");
                };
                match without {
                    // Its refusal names no field: the key made it.
                    Some(without) => assert_ne!(without, format!("{:?}", Err::<(), _>(error)), "{who:?} {name}"),
                    // Its refusal names the key, and only the key.
                    None => assert_eq!(
                        (named_fields(error), messages),
                        (vec!["idempotency_key".to_owned()], vec![KEY_TYPE.to_owned()]),
                        "{who:?} {name}: {error:?}"
                    ),
                }
                flagged.insert(name.clone());
            } else if key.is_object() {
                // An import commit's key names its check; a record's own field is data.
                assert!(
                    key["description"] == IMPORT_KEY || matches!(name.as_str(), "tickets_create" | "tickets_update"),
                    "{who:?} {name}: {key}"
                );
                unflagged.insert(name.clone());
            } else {
                // Refused, never read as a key. A delete reads one whether or not it offers it:
                // only a delete that waits for its owner claims it, and one kept from before a
                // change of mode still replays.
                assert!(probe.is_some(), "{who:?} {name}: ran with an unknown key");
                let delete = DELETES.contains(&name.as_str());
                assert!(
                    delete || !messages.iter().any(|message| message == KEY_TYPE),
                    "{who:?} {name}: {probe:?}"
                );
            }
        }
    }
    // Each kind of tool that takes a key was seen.
    for name in [
        "notes_create",
        "invoices_delete",
        "notes_restore",
        "notes_force_delete",
        "invoices_attach",
        "invoices_detach",
        "articles_action_publish",
        "page_ops_action_ping",
    ] {
        assert!(flagged.contains(name), "{name} in {flagged:?}");
    }
    // One that moves to trash never waits, so it offers none.
    assert!(!flagged.contains("notes_delete"), "{flagged:?}");
    for name in ["orders_import", "tickets_create"] {
        assert!(unflagged.contains(name), "{name} in {unflagged:?}");
    }
}
