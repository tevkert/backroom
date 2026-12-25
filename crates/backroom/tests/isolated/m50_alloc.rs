//! What a dense JSON body costs in memory: a body of a million values is refused at its
//! 100,001st, before anything builds a tree of it, and a route that reads no body never holds it.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use backroom::ActorKind;
use backroom::action::{ModelAction, QueueSpec};
use backroom::prelude::*;
use backroom::security::tokens::MintRequest;
use futures::future::BoxFuture;
use laravel::testing::prelude::*;

/// Polls a future, keeping the most bytes this thread held above the start while it ran.
struct Metered<F> {
    inner: Pin<Box<F>>,
    running: i64,
    peak: i64,
}

impl<F: Future> Future for Metered<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = &mut *self;
        let mut out = None;
        let info = allocation_counter::measure(|| out = Some(this.inner.as_mut().poll(cx)));
        this.peak = this.peak.max(this.running + info.bytes_max as i64);
        this.running += info.bytes_current;
        out.expect("polled")
    }
}

/// `work`'s output and the most bytes it held at once.
async fn peak_of<T>(work: impl Future<Output = T>) -> (T, usize) {
    let mut metered = Metered {
        inner: Box::pin(work),
        running: 0,
        peak: 0,
    };
    let out = (&mut metered).await;
    (out, usize::try_from(metered.peak).unwrap_or(0))
}

/// `[0,0,…]` of nearly 2 MiB: about a million values, under every byte limit.
fn dense() -> String {
    let zeros = (2 * 1024 * 1024 - 64) / 2;
    format!("[{}]", vec!["0"; zeros].join(","))
}

const MIB: usize = 1024 * 1024;

fn app() -> Application {
    crate::common::create()
}

/// Articles again, with a queued action that runs on every record a query matches, so a request
/// may send a `target_query`.
struct Swept {
    store: ModelStore<crate::common::Article>,
}

impl Resource for Swept {
    type Store = ModelStore<crate::common::Article>;

    fn slug(&self) -> &'static str {
        "swept"
    }
    fn label(&self) -> &'static str {
        "Swept article"
    }
    fn plural_label(&self) -> &'static str {
        "Swept articles"
    }
    fn fields(&self) -> Vec<FieldDef> {
        crate::common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![erase_action(Sweep)]
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// Queued, on up to 1,000 records: above 100 it also takes a `target_query`.
struct Sweep;

impl Action for Sweep {
    type Input = crate::common::PublishInput;

    fn name(&self) -> &'static str {
        "sweep"
    }
    fn label(&self) -> &'static str {
        "Sweep"
    }
    fn description(&self) -> &'static str {
        "Sweeps the articles in the background."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new())
    }
    fn max_targets(&self) -> usize {
        1000
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: crate::common::PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::from(serde_json::json!({}))) })
    }
}

impl<M> ModelAction<M> for Sweep {}

fn swept_app() -> Application {
    crate::common::configure_with(crate::common::panel().resource(Swept {
        store: ModelStore::read_only(crate::common::article_fields()),
    }))
    .create()
}

/// Today each of these held a tree of the whole body, over 200 MiB; under the budget they hold
/// the body and little more.
#[laravel::test(app = app)]
async fn a_dense_body_costs_about_its_bytes(app: Application) {
    let draft = crate::common::article(&app, "Draft", "draft").await;
    let token = crate::common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let admin = crate::common::user(&app, "admin@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let body = dense();

    let url = format!("/api/admin/v2/resources/articles/records/{}", draft.id);
    let (response, peak) = peak_of(async {
        app.patch(&url)
            .token(&token)
            .header("content-type", "application/json")
            .body(body.clone())
            .await
    })
    .await;
    response.assert_status(413);
    // The meter sees at least the request's own copy of the body, so it is measuring.
    assert!((MIB..16 * MIB).contains(&peak), "a bearer PATCH held {peak} bytes");

    let (response, peak) = peak_of(async {
        app.get("/admin")
            .with_cookies_from(&login)
            .header("content-type", "application/json")
            .body(body.clone())
            .await
    })
    .await;
    response.assert_ok();
    assert!((MIB..16 * MIB).contains(&peak), "the shell held {peak} bytes");
}

/// A string is one value to the budget, so JSON hidden inside one must never be parsed whole: a
/// record ID that might be a number, a token's owner that might be quoted JSON. The request still
/// copies the 2 MiB string about a dozen times (as a plain string of the same length does); a
/// tree of it would take over 100 MiB.
#[laravel::test(app = app)]
async fn json_inside_a_string_is_never_parsed_whole(app: Application) {
    crate::common::article(&app, "Draft", "draft").await;
    let token = crate::common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let hidden = dense();

    let ids = serde_json::json!({ "ids": [hidden.clone()] }).to_string();
    for path in ["actions/touch", "actions/touch/dry-run", "actions/publish"] {
        let url = format!("/api/admin/v2/resources/articles/{path}");
        let (response, peak) = peak_of(async {
            app.post(&url)
                .token(&token)
                .header("content-type", "application/json")
                .body(ids.clone())
                .await
        })
        .await;
        assert!(response.status().is_client_error(), "{path}: {}", response.status());
        assert!((MIB..40 * MIB).contains(&peak), "{path} held {peak} bytes");
    }

    // A token's owner reaches the parse only through a trusted mint, with text the app passes on
    // (a session or Bearer mint refuses any owner but the minter before reading it).
    let request = MintRequest::new("helper", ActorKind::Agent)
        .actor_id("agent:helper")
        .on_behalf_of(format!("user:{hidden}"));
    let (minted, peak) =
        peak_of(app.scope(async move || backroom::security::tokens::mint_trusted_on("admin", "test", request).await))
            .await;
    assert!(minted.is_err(), "a token's owner was accepted");
    // The owner is moved, never copied: the action routes above show the meter sees copies.
    assert!(peak < MIB, "a token's owner held {peak} bytes");
}

/// A comma list in one string is one value to the budget, so its items are counted before any is
/// built: a million commas in a filter's `in`, on a text field (100 items at most) or an integer
/// one (100,000), is refused at the list's limit, holding little more than copies of the string.
/// An action's target query reads its filters as MCP does, and is measured; MCP's own call runs
/// on a task the transport spawns, which this meter doesn't see, so it is only checked to be
/// refused. A query string can't exceed 64 KiB (the `http` crate refuses a longer URI), so the
/// list's own URL gets the most it can hold.
#[laravel::test(app = swept_app)]
async fn a_list_in_one_string_is_counted_before_it_is_built(app: Application) {
    let token = crate::common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let commas = ",".repeat(1_000_000);

    for field in ["title", "id"] {
        let body = serde_json::json!({
            "target_query": { "filters": { field: { "in": commas } } },
            "input": {},
        })
        .to_string();
        let (response, peak) = peak_of(async {
            app.post("/api/admin/v2/resources/swept/actions/sweep")
                .token(&token)
                .header("content-type", "application/json")
                .body(body.clone())
                .await
        })
        .await;
        eprintln!("target query on {field}: {peak}");
        response.assert_status(422);
        assert!(
            response.text().contains(&format!("filter.{field}")),
            "{field}: {}",
            response.text()
        );
        assert!(
            (MIB..16 * MIB).contains(&peak),
            "a target query on {field} held {peak} bytes"
        );

        let call = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "articles_list", "arguments": { "filters": { field: { "in": commas } } } },
        })
        .to_string();
        let response = app
            .post("/api/admin/mcp")
            .token(&token)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(call)
            .await;
        assert!(
            response.text().contains(&format!("filter.{field}")),
            "MCP on {field}: {}",
            response.text()
        );
    }

    // The first refusal warms caches (about 2 MiB); a list just past the limit takes it.
    let warm = format!("/api/admin/v2/resources/articles?filter[title][in]={}", ",".repeat(100));
    app.get(&warm).token(&token).await.assert_status(422);
    let url = format!(
        "/api/admin/v2/resources/articles?filter[title][in]={}",
        ",".repeat(65_000)
    );
    let (response, peak) = peak_of(async { app.get(&url).token(&token).await }).await;
    eprintln!("bearer filter: {peak}");
    response.assert_status(422);
    assert!(peak < MIB, "a list's filter held {peak} bytes");
}
