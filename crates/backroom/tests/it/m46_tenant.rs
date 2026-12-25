//! A tenant-bound panel for `inspect --explain`: tasks scoped to the actor's `team_id` claim, an
//! `access` hook that stops `stopped` people before the tenancy applies, a copy, a standalone
//! action, global notices, and `auditor`s exempt from the tenancy.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;

use crate::common;

#[model(table = "m46_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub team_id: i64,
}

/// Counts the actor's tasks.
#[backroom::action(read_only, roles("admin", "member"), standalone(Task))]
pub async fn tally() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Counted."))
}

#[backroom::resource]
impl ModelResource for Task {
    fn options(o: &mut Options<Self>) {
        o.slug("tasks");
        o.tenant(Task::team_id);
        o.duplicate();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Task::title).human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member", "stopped", "auditor"], Ops::ALL)
    }

    /// `stopped` people do nothing.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(if ctx.actor.has_role("stopped") {
            Access::Deny
        } else {
            decided
        })
    }

    fn actions() -> Actions<Self> {
        actions![tally]
    }
}

/// A notice for every team: no tenant column.
#[model(table = "m46_notices")]
#[derive(Admin)]
pub struct Notice {
    pub id: i64,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for Notice {
    fn options(o: &mut Options<Self>) {
        o.slug("notices");
        o.global();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member"], Ops::ALL)
    }
}

/// The tenant-bound application.
pub fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["auditor"]))
            .discover(module_path!()),
    )
    .create()
}
