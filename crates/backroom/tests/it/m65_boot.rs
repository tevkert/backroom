//! Rebuild one declaration at a time. Boot never needs the tables for invalid declarations.
use crate::common;
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use std::cell::Cell;

thread_local! { static CASE: Cell<&'static str> = const { Cell::new("") }; }

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub status: String,
    pub title: String,
    pub queue_id: Option<i64>,
    pub note: Option<String>,
    pub team_id: i64,
    pub score: f64,
    #[belongs_to]
    pub queue: BelongsTo<Option<Queue>>,
}

#[model(table = "m65_queues")]
#[derive(Admin)]
pub struct Queue {
    pub id: i64,
    pub name: String,
}
#[backroom::resource]
impl ModelResource for Queue {
    fn fields(f: &mut Fields<Self>) {
        if CASE.get() == "inline" {
            f.inline_related("items", Item::queue_id)
                .fields((Item::title, Item::status))
                .order_by(Item::team_id);
        }
    }
}

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Mirror {
    pub id: i64,
    pub status: String,
    pub title: String,
}

async fn titles(_: &AdminContext, _: &DraftValues) -> backroom::Result<Vec<(String, String)>> {
    unreachable!("boot inspects declarations only")
}

#[backroom::resource]
impl ModelResource for Mirror {
    fn fields(f: &mut Fields<Self>) {
        if CASE.get() == "mirror_choice" {
            f.field(Self::title).options_depends_on((Self::status,), titles);
        }
        if CASE.get() == "mirror_target" {
            f.field(Self::title).read_only_on_update();
            f.field(Self::status)
                .read_only_on_update()
                .options_depends_on((Self::title,), titles);
        } else if CASE.get() != "mirror" {
            f.field(Self::status).read_only();
        }
    }
}

#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        match CASE.get() {
            "key" => {
                o.transitions(Self::id, |t| {
                    t.action(change).from([1_i64]).to(2_i64);
                });
            }
            "float" => {
                o.transitions(Self::score, |t| {
                    t.action(change).from([1.0]).to(2.0);
                });
            }
            "cleared_from" => {
                o.transitions(Self::note, |t| {
                    t.action(change).from_null().to("b");
                });
            }
            "cleared_to" => {
                o.transitions(Self::note, |t| {
                    t.action(change).from(["a"]).to_null();
                });
            }
            "released" => {
                o.transitions(Self::queue_id, |t| {
                    t.action(change).from([1_i64]).to_null();
                });
            }
            "inline" => {
                o.transitions(Self::team_id, |t| {
                    t.action(change).from([1_i64]).to(2_i64);
                });
            }
            _ => {
                o.transitions(Self::status, |t| {
                    match CASE.get() {
                        "missing" => {
                            t.action(missing).from(["a"]).to("b");
                        }
                        "source" => {
                            t.action(change).to("b");
                        }
                        "destination" => {
                            t.action(change).from(["a"]).to("b").to("c");
                        }
                        "self" => {
                            t.action(change).from(["a"]).to("a");
                        }
                        "null" => {
                            t.action(change).from_null().to("a");
                        }
                        "value" => {
                            t.action(change).from(["a"]).to("far too long");
                        }
                        "blank_from" => {
                            t.action(change).from([""]).to("b");
                        }
                        "blank_to" => {
                            t.action(change).from(["a"]).to("");
                        }
                        "read" => {
                            t.action(read).from(["a"]).to("b");
                        }
                        "instant" => {
                            t.action(quick).from(["a"]).to("b");
                        }
                        "reveals" => {
                            t.action(secret).from(["a"]).to("b");
                        }
                        "standalone" => {
                            t.action(alone).from(["a"]).to("b");
                        }
                        _ => {
                            t.action(change).from(["a"]).to("b");
                        }
                    }
                    if CASE.get() == "duplicate" {
                        t.action(change).from(["c"]).to("b");
                    }
                });
                if CASE.get() == "column" {
                    o.transitions(Self::status, |_| {});
                }
            }
        }
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::team_id).read_only();
        f.field(Self::score).read_only();
        if ["cleared_from", "cleared_to"].contains(&CASE.get()) {
            f.field(Self::note).read_only().required(true);
        }
        if CASE.get() == "released" {
            f.field(Self::queue_id).read_only().required(true);
        }
        let status = f.field(Self::status);
        match CASE.get() {
            "writable" => {}
            "writable_patch" => {
                status.writable();
            }
            "writable_create_only" => {
                status.writable().read_only_on_update();
            }
            "hidden" => {
                status.hide_on_update();
            }
            "stamp" => {
                status.read_only().set_on_save(|_| "a".to_owned());
            }
            "blank_from" | "blank_to" => {
                status.read_only().required(true);
            }
            "value" => {
                status.read_only().rules(rules![max_length(2)]);
            }
            _ => {
                status.read_only();
            }
        }
    }
    fn actions() -> Actions<Self> {
        actions![change, read, quick, secret, alone]
    }
}

#[backroom::action(mutating, roles("admin"))]
async fn change(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"))]
async fn missing(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(read_only, roles("admin"))]
async fn read(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("read"))
}
#[backroom::action(mutating, roles("admin"), instant)]
async fn quick(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"), reveals)]
async fn secret(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, standalone(Item), roles("admin"))]
async fn alone() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}

#[laravel::test]
async fn invalid_edges_and_independent_writers_are_refused_at_boot() {
    for (case, why) in [
        ("missing", "isn't in this resource's `actions()`"),
        ("duplicate", "bound to a transition twice"),
        ("column", "two `transitions(..)`"),
        ("key", "is the key"),
        ("writable", "is writable on update"),
        ("writable_patch", "is opened with `.writable()`"),
        ("writable_create_only", "is opened with `.writable()`"),
        ("hidden", "is writable on update"),
        ("stamp", "gets a server value"),
        ("source", "has no source"),
        ("destination", "exactly one destination"),
        ("self", "moves from where it moves to"),
        ("null", "isn't nullable"),
        ("float", "isn't an enum"),
        ("value", "far too long"),
        ("blank_to", "refuses: This field is required."),
        ("cleared_to", "refuses: This field is required."),
        ("read", "it is read-only"),
        ("instant", "it is instant"),
        ("reveals", "it reveals a secret"),
        ("standalone", "it is standalone"),
        ("inline", "which is a transition column"),
        ("mirror", "same table"),
        (
            "mirror_target",
            "`mirrors`: transition column `status` cannot have dependent choices",
        ),
        (
            "mirror_choice",
            "dependent choices for `title` cannot depend on transition column `status`",
        ),
        ("named", "lives on the `reporting` connection"),
    ] {
        CASE.set(case);
        let app = common::configure_on(common::panel().discover(module_path!()), "sqlite::memory:").create();
        let err = app.boot().await.expect_err(case).to_string();
        assert!(err.contains(why), "{case}: {err}");
    }
}

/// A row may still hold a blank from before its column was required: a transition may leave it.
/// Only text is never cleared: a required column of another type may be.
#[laravel::test]
async fn a_transition_may_leave_a_blank_required_text_and_clear_another_required_column() {
    for case in ["blank_from", "cleared_from", "released"] {
        CASE.set(case);
        let app = common::configure_on(common::panel().discover(module_path!()), "sqlite::memory:").create();
        let problem = app
            .boot()
            .await
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(!problem.contains("the transition of"), "{case}: {problem}");
    }
}

#[model(table = "m65_remote", connection = "reporting")]
#[derive(Admin)]
pub struct Remote {
    pub id: i64,
    pub status: String,
}
#[backroom::resource]
impl ModelResource for Remote {
    fn options(o: &mut Options<Self>) {
        if CASE.get() == "named" {
            o.transitions(Self::status, |t| {
                t.action(remote).from(["a"]).to("b");
            });
        }
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::status).read_only();
    }
    fn actions() -> Actions<Self> {
        if CASE.get() == "named" {
            actions![remote]
        } else {
            actions![]
        }
    }
}
#[backroom::action(mutating, roles("admin"))]
async fn remote(_item: One<Remote>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
