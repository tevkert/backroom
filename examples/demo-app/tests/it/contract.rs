//! The demo's replies are checked against the wire contract.

use backroom_test_support::wire::ContractLog;
use laravel::testing::prelude::*;

/// An app from `common` counts the admin API's replies it checks, so a helper that forgot the
/// contract fails here.
#[laravel::test(app = crate::common::create)]
async fn demo_replies_are_checked(app: Application) {
    let log = app.resolve::<ContractLog>().await;
    let before = log.checked();
    app.get("/api/admin/v2/schema").await.assert_status(401);
    assert_eq!(log.checked(), before + 1, "the reply was checked");
    backroom_test_support::assert_contract_clean(&app).await;
}
