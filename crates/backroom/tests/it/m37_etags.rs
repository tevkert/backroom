//! The ETags of the manifest, the banner and a dashboard item, pinned. Each hashes its reply's
//! content with the keys sorted, so moving a reply onto another Rust type keeps it, while a change
//! in what the reply says (a key that was absent becoming `null`, a number becoming a string)
//! doesn't. The fixture reads nothing the database numbers: the person has a fixed id, the
//! banner and the widget are constants, so the tags are the same on every database.

use backroom::prelude::*;
use backroom::{ActorKind, Banner, Tone};
use laravel::testing::prelude::*;

use crate::common;

mod fx {
    use backroom::prelude::*;

    #[backroom::widget(roles("admin"))]
    pub async fn pinned(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(7).label("Pinned"))
    }
}

async fn banner(_: &AdminContext) -> backroom::Result<Option<Banner>> {
    Ok(Some(Banner::new("pinned-1", Tone::Info, "Pinned for the ETag test.")))
}

fn app() -> Application {
    common::configure_with(common::panel().banner(banner).widget(fx::pinned)).create()
}

/// A person with a fixed id (never the database's next one), signed in on the session mount: the
/// manifest names them, and the item tag hashes them. A Bearer token would add its random id.
async fn admin(app: &Application) -> common::User {
    common::ensure_token_user(app, "user:93701", ActorKind::Human, &["admin"]).await;
    app.scope(async || common::User::find(93701).await)
        .await
        .expect("the person")
        .expect("the person exists")
}

const MANIFEST: &str = "\"80f17d12b48958553121c87e78b28d7a83aa4cc8066cf5847bfa0306b77e4792\"";
const BANNER: &str = "\"02650c603e4bf4fb222497b871d2807494d91fab185b98a6fda5a1681fba9fb9\"";
// The item key includes the package version, so this tag rolls over on release.
const ITEM: &str = "W/\"9516a5f0d3f337eb407ac336415aeccf1be53355ff22d8b9fd24656f63a88a82\"";

#[laravel::test(app = app)]
async fn the_manifest_banner_and_item_etags_are_pinned(app: Application) {
    let person = admin(&app).await;
    let manifest = app.get("/admin/api/v2/schema").acting_as(&person).await;
    manifest.assert_ok();
    let item = app.get("/admin/api/v2/widgets/pinned").acting_as(&person).await;
    item.assert_ok();
    let banner = app.get("/admin/api/v2/banner").acting_as(&person).await;
    banner.assert_ok();
    let tags = [
        manifest.header("etag").unwrap_or_default().to_owned(),
        banner.header("etag").unwrap_or_default().to_owned(),
        item.header("etag").unwrap_or_default().to_owned(),
    ];
    assert_eq!(
        tags,
        [MANIFEST, BANNER, ITEM],
        "the pinned ETags changed: what the replies say changed"
    );
}
