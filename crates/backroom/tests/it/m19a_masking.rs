//! A `422` with nested paths (`BackroomError::ValidationPaths`) is
//! masked in an approval's reply like any `422`, and classified as a refusal at a run's start.

use crate::common;

use std::sync::atomic::{AtomicBool, Ordering};

use backroom::Keys;
use backroom::approvals::ApprovalStatus;
use backroom::fields::{FieldError, PathReport, PathSegment};
use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Crate {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Crate {
    fn fields(f: &mut Fields<Self>) {
        f.field(Crate::id);
        f.field(Crate::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![restock, ship]
    }
}

/// The nested `422` a write of a shaped field answers.
fn nested() -> BackroomError {
    BackroomError::ValidationPaths(Box::new(PathReport::new(
        "The given data was invalid.",
        [("variants".to_owned(), vec!["1 problem in this field.".into()])].into(),
        vec![FieldError::new(
            "variants",
            vec![PathSegment::Index(2), PathSegment::Key("sku".to_owned())],
            "Too long: at most 64 characters.",
        )],
    )))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ShipInput {
    /// The carrier.
    pub carrier: String,
}

/// Whether the carriers provider answers the nested `422` (only `a_run_whose_start_check_…` sets it).
static CARRIERS_FAIL: AtomicBool = AtomicBool::new(false);

async fn carriers(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    if CARRIERS_FAIL.load(Ordering::SeqCst) {
        return Err(nested());
    }
    Ok(vec![Choice::new("post", "Post")])
}

/// Restocks once an admin approves; its body fails with the nested `422`.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")))]
async fn restock(crates: Targets<Crate>) -> backroom::Result<ActionResponse> {
    let _ = crates;
    Err(nested())
}

/// Ships in the background; its start check reads the carriers again.
#[backroom::action(mutating, roles("admin", "worker"), queued, options(carrier = carriers))]
async fn ship(crates: Targets<Crate>, input: ShipInput) -> backroom::Result<ActionResponse> {
    let _ = (crates, input);
    Ok(ActionResponse::message("Shipped."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn one(app: &Application) -> Keys<Crate> {
    let made = app
        .scope(async move || {
            create!(Crate {
                name: "c1",
                status: "open",
                owner: "team",
            })
            .await
        })
        .await
        .expect("crate created");
    Keys(vec![made.id])
}

/// The approver's reply to an approval whose body failed with nested paths: the masked `422`
/// envelope, with neither the fields nor the paths.
#[laravel::test(app = app)]
async fn an_approver_sees_a_nested_422_masked(app: Application) {
    let keys = one(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let admin_id = admin.id;
    let (status, outcome) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("asker").role("worker")).await?.acting;
            let receipt = bot.run(restock, keys, NoInput {}).await?.pending()?;
            let person = panel.user(admin_id).await?;
            let outcome = person.approve(receipt.approval_id.as_str(), None).await;
            let approval = backroom::approvals::find(&receipt.approval_id)
                .await?
                .expect("approval");
            Ok::<_, BackroomError>((approval.status, outcome))
        })
        .await
        .unwrap();
    assert_eq!(status, ApprovalStatus::Failed);
    let error = outcome.expect_err("the body failed");
    assert_eq!(
        error.envelope(None),
        json!({ "error": { "code": "validation_failed", "message": "It failed when it ran." } })
    );
}

/// A queued run whose start check answers the nested `422` is denied, as a plain `422` is, never
/// failed.
#[laravel::test(app = app)]
async fn a_run_whose_start_check_answers_a_nested_422_is_denied(app: Application) {
    let keys = one(&app).await;
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("shipper").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .run(
                    ship,
                    keys,
                    ShipInput {
                        carrier: "post".to_owned(),
                    },
                )
                .await?
                .queued()?;
            drop(queue);
            CARRIERS_FAIL.store(true, Ordering::SeqCst);
            // A failed run also answers its error here; the stored status says which it was.
            let _ = runs::execute(&receipt.run_id).await;
            CARRIERS_FAIL.store(false, Ordering::SeqCst);
            Ok::<_, BackroomError>(receipt.run_id)
        })
        .await
        .unwrap();
    let run = app
        .scope(async move || runs::find(&run_id).await)
        .await
        .unwrap()
        .expect("run");
    assert_eq!(run.status, RunStatus::Denied, "{:?}", run.error_json);
    let error = run.error_json.unwrap_or_default();
    assert!(error.contains("validation_failed"), "{error}");
}
