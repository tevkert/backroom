//! `common::assert_mcp_never_mentions` refuses
//! a surface that answers an error, which would check nothing. Its own app: a dashboard filter
//! whose option provider fails, so `widgets` answers an error envelope.
use crate::common;
use backroom::prelude::*;
use laravel::testing::prelude::*;

async fn depots(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Err(BackroomError::Internal("the depot service is down".into()))
}

/// Reads the depot, so the filter's default runs its provider on every board request.
#[backroom::widget(roles("admin"), unscoped, filters("depot"))]
async fn by_depot(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new().entry("depots", q.filters().values("depot").join(","), None))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).dashboard(|d| {
        d.filter(
            BoardFilter::select("depot", "Depot")
                .options_with(depots)
                .default("ams"),
        )
        .widget(by_depot)
        .rest()
    }))
    .create()
}

#[laravel::test(app = app)]
#[should_panic(expected = "widgets failed")]
async fn mcp_never_mentions_refuses_a_surface_that_answers_an_error(app: Application) {
    let admin = common::token(&app, "user:m32-mentions", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    common::assert_mcp_never_mentions(&app, &admin_agent, &common::Mentions::default()).await;
}
