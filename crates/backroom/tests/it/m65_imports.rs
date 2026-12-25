//! An update may carry a round-tripped status or a related label through check and commit.
use crate::{
    common,
    m39_fixtures::{checked_on, commit_on, fake_local, id},
    m65_fixtures::{Status, admin, read, seed},
};
use backroom::{import::ImportModes, prelude::*};
use laravel::{
    model::{BelongsTo, model},
    testing::prelude::*,
};

#[model(table = "m65_queues")]
#[derive(Admin)]
pub struct Queue {
    pub id: i64,
    pub name: String,
    pub team_id: i64,
}

#[backroom::resource]
impl ModelResource for Queue {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub team_id: i64,
    pub status: Status,
    pub queue_id: Option<i64>,
    #[belongs_to]
    pub queue: BelongsTo<Option<Queue>>,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn options(o: &mut Options<Self>) {
        o.slug("tickets");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT)
                .match_on(Self::title)
                .alias(Self::status, ["Phase"])
                .resolve(Self::queue_id, Queue::name);
        });
        o.transitions(Self::status, |t| {
            t.action(confirm).from([Status::Pending]).to(Status::Confirmed);
        });
        o.transitions(Self::queue_id, |t| {
            t.action(clear).from([1_i64]).to_null();
        });
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::title).filterable(true).rules(rules![unique]);
        f.field(Self::status).read_only_on_update();
        f.field(Self::queue_id).read_only_on_update();
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    fn actions() -> Actions<Self> {
        actions![confirm, clear]
    }
}

#[backroom::action(mutating, roles("admin"))]
async fn confirm(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    unreachable!()
}
#[backroom::action(mutating, roles("admin"))]
async fn clear(_ticket: One<Ticket>) -> backroom::Result<ActionResponse> {
    unreachable!()
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

#[laravel::test(app=app)]
async fn imports_write_initial_values_only(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    let key = seed(&app, "before").await;
    for (header, team) in [("status", 2), ("Phase", 3)] {
        let csv = format!("title,team_id,{header},queue_id.name\nbefore,{team},confirmed,Missing\n");
        let check = checked_on(
            &app,
            &user,
            "tickets",
            "tickets.csv",
            csv.as_bytes(),
            json!({"mode":"update"}),
        )
        .await;
        let ignored = &check["result"]["data"]["ignored_columns"];
        assert_eq!(ignored.as_array().unwrap().len(), 2, "{check}");
        for entry in ignored.as_array().unwrap() {
            assert_eq!(entry["reason"], "read_only", "{check}");
        }
        let done = commit_on(&app, &user, "tickets", id(&check)).await;
        assert_eq!(done["result"]["data"]["updated"], 1, "{done}");
        let ticket = read(&app, &key).await;
        assert_eq!(ticket.team_id, team);
        assert_eq!(ticket.status, Status::Pending);
        assert!(ticket.queue_id.is_none());
    }
    let csv = "title,team_id,Phase\nbefore,4,cancelled\ncreated,5,confirmed\n";
    let check = checked_on(
        &app,
        &user,
        "tickets",
        "tickets.csv",
        csv.as_bytes(),
        json!({"mode":"upsert"}),
    )
    .await;
    let done = commit_on(&app, &user, "tickets", id(&check)).await;
    assert_eq!(done["result"]["data"]["updated"], 1, "{done}");
    assert_eq!(done["result"]["data"]["created"], 1, "{done}");
    assert_eq!(read(&app, &key).await.status, Status::Pending);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM m65_tickets WHERE title='created' AND status='confirmed'"
        )
        .await,
        1
    );
}
