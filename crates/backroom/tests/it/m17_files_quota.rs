//! The quota window that counts uploaded bytes.

use crate::common;

use laravel::testing::prelude::*;

/// A window holding more than 2³¹ bytes counts exactly.
#[laravel::test(app = common::create)]
async fn a_quota_window_counts_past_two_gigabytes(app: Application) {
    let wide: i64 = (1_i64 << 31) + 7;
    app.scope(async move || {
        laravel::db::table("backroom_quotas")
            .insert(laravel::db::values! {
                actor_kind: "human",
                actor_id: "user:1",
                name: "upload_bytes",
                window_start: 0_i64,
                count: wide,
            })
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("a wide window is stored");
    assert_eq!(
        common::count(&app, "SELECT MAX(count) FROM backroom_quotas").await,
        wide
    );
}
