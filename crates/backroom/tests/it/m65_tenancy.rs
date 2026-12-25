//! Even when the edge itself changes a link, the final check compares it with the original tenant.
use crate::{
    common,
    m65_fixtures::{API, act, admin, approve, deliver, queued},
};
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;

#[model(table = "m65_queues")]
#[derive(Admin)]
pub struct Queue {
    pub id: i64,
    pub name: String,
    pub team_id: i64,
}
#[backroom::resource]
impl ModelResource for Queue {
    fn options(o: &mut Options<Self>) {
        o.tenant(Self::team_id).title(Self::name);
    }
    fn fields(f: &mut Fields<Self>) {
        f.inline_related("tickets", Item::queue_id)
            .fields((Item::title, Item::status));
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}
#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub team_id: i64,
    pub queue_id: Option<i64>,
    #[belongs_to]
    pub queue: BelongsTo<Option<Queue>>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        o.slug("tickets").tenant(Self::team_id);
        o.transitions(Self::queue_id, |t| {
            t.action(transfer).from([1_i64]).to(3_i64);
            t.action(approved).from([1_i64]).to(3_i64);
            t.action(enqueued).from([1_i64]).to(3_i64);
        });
        o.transitions(Self::status, |t| {
            t.action(confirm).from(["pending"]).to("confirmed");
        });
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::queue_id).read_only_on_update();
        f.field(Self::status).read_only_on_update();
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    fn actions() -> Actions<Self> {
        actions![transfer, approved, enqueued, confirm]
    }
}

#[backroom::action(mutating, roles("admin"))]
async fn confirm(_item: One<Item>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"))]
async fn transfer(item: One<Item>) -> backroom::Result<ActionResponse> {
    assert_eq!(item.model().await?.queue_id, Some(3));
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"), approval(by("admin")))]
async fn approved(item: One<Item>) -> backroom::Result<ActionResponse> {
    assert_eq!(item.model().await?.queue_id, Some(3));
    Ok(ActionResponse::updated(1, 1))
}
#[backroom::action(mutating, roles("admin"), queued)]
async fn enqueued(item: One<Item>) -> backroom::Result<ActionResponse> {
    item.run(async |row: Item| {
        assert_eq!(row.queue_id, Some(3));
        Ok::<_, BackroomError>(())
    })
    .await?;
    Ok(ActionResponse::updated(1, 1))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .actor_resolver(|_| async { Ok(Some(ResolvedHuman::new(["admin"]).claim("team_id", 1_i64))) })
            .tenancy(Tenancy::claim("team_id"))
            .discover(module_path!()),
    )
    .create()
}

#[laravel::test(app=app)]
async fn cross_tenant_guard_is_rolled_back_on_every_path(app: Application) {
    let token = admin(&app).await;
    let key = app
        .scope(async || {
            use laravel::db::{table, values};
            common::insert_rows(
                "m65_queues",
                vec![
                    values! {id:1_i64,name:"ours",team_id:1_i64},
                    values! {id:3_i64,name:"theirs",team_id:2_i64},
                ],
            )
            .await
            .unwrap();
            table("m65_tickets")
                .insert_get_id(values! {queue_id:1_i64,title:"desk",team_id:1_i64}, "id")
                .await
                .unwrap()
        })
        .await;
    let id = key.to_string();
    for action in ["transfer", "approved", "enqueued", "inline"] {
        match action {
            "transfer" => {
                let response = act(&app, &token, action, &[&id]).await;
                assert_eq!(response.status(), 409, "{}", response.text());
            }
            "approved" => {
                let ask = act(&app, &token, action, &[&id]).await.assert_status(202).json();
                let result = approve(&app, ask["approval_id"].as_str().unwrap()).await;
                assert!(!result.status().is_success(), "{}", result.text());
            }
            "enqueued" => {
                let run = queued(&app, &token, action, &[&id]).await;
                let done = deliver(&app, &run).await;
                assert_eq!(done.status, backroom::runs::RunStatus::Failed, "{:?}", done.error_json);
            }
            _ => {
                let reply = app
                    .patch(format!("{API}/resources/queues/records/1"))
                    .token(&token)
                    .json(json!({"tickets":{"rows":[{"id":key,"status":"confirmed"}]}}))
                    .await;
                assert!(
                    reply.status().is_client_error() && reply.text().contains("Status"),
                    "{}",
                    reply.text()
                );
            }
        }
        let row = app.scope(async || Item::find(key).await.unwrap().unwrap()).await;
        assert_eq!(row.queue_id, Some(1));
        assert_eq!(row.status, "pending");
    }
}
