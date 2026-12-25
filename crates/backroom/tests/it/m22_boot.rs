//! Dynamic rule boot errors: a dynamic rule on a column the resource doesn't declare, and
//! `o.owned_by(..)` meeting another server value. Each test switches one declaration on (a
//! thread-local read by the resource file) and asserts that boot's message names the resource.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    OwnedByAndDefault,
    OwnedByRemoved,
    OwnerOnRemoved,
    TenantOnRemoved,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m22_notes")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub author_id: i64,
    pub customer_email: String,
    pub region: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn options(o: &mut Options<Self>) {
        if case() != Case::OwnerOnRemoved && case() != Case::TenantOnRemoved {
            o.owned_by(Memo::author_id);
        }
    }

    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::OwnedByAndDefault => {
                f.field(Memo::author_id).default_with(|ctx| ctx.actor.user_key::<i64>());
            }
            Case::OwnedByRemoved | Case::OwnerOnRemoved => f.remove(Memo::author_id),
            Case::TenantOnRemoved => f.remove(Memo::customer_email),
            Case::Valid => {}
        }
    }

    fn policy() -> Policy<Self> {
        let policy = Policy::admins();
        match case() {
            Case::OwnerOnRemoved => policy.owner(["writer"], Ops::READ, Memo::author_id),
            Case::TenantOnRemoved => policy.tenant(["customer"], Ops::READ, Memo::customer_email, "email"),
            _ => policy,
        }
    }
}

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("m22")
                    .admin_roles(["admin"])
                    .discover(module_path!()),
            );
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application()
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
    assert!(
        error.contains("resource `Memo`"),
        "the error names its resource: {error}"
    );
}

#[laravel::test]
async fn a_valid_owned_resource_boots() {
    CASE.set(Case::Valid);
    application().create().boot().await.expect("boots");
}

#[laravel::test]
async fn owned_by_refuses_a_second_server_value() {
    assert_message(
        &boot_error(Case::OwnedByAndDefault).await,
        "field `author_id`: `o.owned_by(..)` sets it, and so does",
    );
}

#[laravel::test]
async fn owned_by_needs_a_declared_field() {
    assert_message(
        &boot_error(Case::OwnedByRemoved).await,
        "`o.owned_by(..)`: `author_id` isn't a field of this resource",
    );
}

#[laravel::test]
async fn dynamic_rules_need_declared_columns() {
    assert_message(
        &boot_error(Case::OwnerOnRemoved).await,
        "policy: `author_id` isn't a field of this resource",
    );
    assert_message(
        &boot_error(Case::TenantOnRemoved).await,
        "policy: `customer_email` isn't a field of this resource",
    );
}
