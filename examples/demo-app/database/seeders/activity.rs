//! Agent and human activity through backroom's public kernel API: the same checks, audit rows and
//! approvals as the API and MCP. History is placed in the past with backroom's scoped clock, so no
//! `backroom_*` table is written by hand.

use backroom::approvals::{self, ActionRequest};
use backroom::prelude::*;
use backroom::testing::travel_to;
use backroom::{AccessMode, Acting, BackroomResult, NoInput, PanelRuntime, Token};
use laravel::db::seeder;
use laravel::http::StatusCode;
use laravel::numeric::Decimal;
use laravel::time::{Span, ToSpan, ZonedDateTime};

use crate::admin::{
    RepriceInput, RescrapeInput, RestockInput, page_answers, publish, refund, reprice, rescrape, restock,
};
use crate::models::{Article, ArticleStatus, Category, Order, OrderStatus, Product, User};

/// The walkthrough's articles stay untouched, so the README's agent steps still work on them.
const WALKTHROUGH: [&str; 3] = ["hello-backroom", "agents-with-guardrails", "release-notes-0-1"];

#[seeder(without_events)]
pub async fn activity() -> laravel::Result<()> {
    let panel = backroom::panel().await?;
    let ada = person(&panel, "admin@example.com").await?;
    let lena = person(&panel, "lena@example.com").await?;
    let otto = person(&panel, "ops@example.com").await?;

    let minted = panel.mint(Token::agent("moderator-agent").role("moderator")).await?;
    println!("moderator-agent's token (shown once): {}", minted.secret.expose());
    let moderator = minted.acting.via(Surface::Mcp);
    let pricing = panel
        .mint(Token::agent("pricing-bot").role("pricing").expires_in(90.days()))
        .await?
        .acting
        .via(Surface::Api);
    panel
        .mint(
            Token::service("catalog-feed")
                .role("catalog")
                .read_only()
                .expires_in(30.days()),
        )
        .await?;
    panel
        .mint(Token::agent("writer-bot").role("writer").expires_in(30.days()))
        .await?;
    let cleanup = panel
        .mint(Token::agent("cleanup-bot").role("cleanup"))
        .await?
        .acting
        .via(Surface::Mcp);

    // Ada's and Otto's own agents: each asks its owner before it does what can't be undone.
    let tidy = panel
        .mint(
            Token::delegated(owner_key(&ada)?, "tidy")
                .role("admin")
                .mode(AccessMode::Standard),
        )
        .await?
        .acting
        .via(Surface::Mcp);
    let catalog = panel
        .mint(
            Token::delegated(owner_key(&otto)?, "catalog")
                .role("ops")
                .mode(AccessMode::Standard),
        )
        .await?
        .acting
        .via(Surface::Api);

    // Each part in a frame of its own (see `out_of_line`).
    out_of_line(|| requests(&panel, &ada, &lena, &otto, &moderator, &pricing, &catalog)).await?;
    out_of_line(|| housekeeping(&ada, &otto, &cleanup, &tidy, &moderator)).await
}

/// Agents and people ask; Ada and Otto decide.
async fn requests(
    panel: &PanelRuntime,
    ada: &Acting,
    lena: &Acting,
    otto: &Acting,
    moderator: &Acting,
    pricing: &Acting,
    catalog: &Acting,
) -> laravel::Result<()> {
    let mut drafts = Article::query()
        .filter(Article::status.ne(ArticleStatus::Published) & !Article::slug.is_in(WALKTHROUGH))
        .order_by(Article::id)
        .get()
        .await?
        .into_iter();
    let mut next = || {
        drafts
            .next()
            .ok_or_else(|| laravel::Error::msg("the archive has too few unpublished articles"))
    };

    // Last week, an importer agent (minted then, so its token predates its edits) fixed two titles;
    // its token was revoked since.
    let imported = [next()?, next()?];
    let importer = travel_to(ago(6.days())?, async {
        let importer = panel.mint(Token::agent("old-importer").role("moderator")).await?;
        let bot = importer.acting.clone().via(Surface::Api);
        for article in &imported {
            bot.update(article)
                .set(Article::title, format!("{} (imported)", article.title))
                .send()
                .await?;
        }
        Ok::<_, BackroomError>(importer)
    })
    .await?;
    let bot = importer.acting.via(Surface::Api);
    panel.revoke(&importer.record.id).await?;
    expect(
        bot.update(&imported[0]).set(Article::title, "Again").send().await,
        StatusCode::UNAUTHORIZED,
    )?;

    // Two days ago, the moderator agent asked to publish an article; nobody decided in time.
    let late = next()?;
    travel_to(
        ago(2.days())?,
        ask_to_publish(moderator, &late, "Proofread; no open comments."),
    )
    .await?
    .pending()?;
    approvals::expire_overdue().await?;

    // Today, over MCP: it edits a draft, is refused when it tries to publish or delete through
    // CRUD, and asks for four publications.
    let draft = next()?;
    moderator
        .update(&draft)
        .set(Article::body, format!("{}\n\nEdited for clarity.", draft.body))
        .send()
        .await?;
    expect(
        moderator
            .update(&draft)
            .set(Article::status, ArticleStatus::Published)
            .send()
            .await,
        StatusCode::FORBIDDEN,
    )?;
    expect(moderator.delete(&draft).send().await, StatusCode::FORBIDDEN)?;
    ask_to_publish(moderator, &next()?, "Proofread twice, and every link works.")
        .await?
        .pending()?;
    let approved = ask_to_publish(moderator, &next()?, "The editor signed it off this morning.")
        .await?
        .pending()?;
    let rejected = ask_to_publish(moderator, &next()?, "The topic is in the news today.")
        .await?
        .pending()?;
    let stale_target = next()?;
    let stale = ask_to_publish(moderator, &stale_target, "This is the final version.")
        .await?
        .pending()?;

    // A person asks too (Ada must approve it), then edits the article the agent wanted published,
    // so that request goes stale.
    lena.run(publish, &next()?, NoInput {}).await?.pending()?;
    lena.update(&stale_target)
        .set(
            Article::body,
            format!("{}\n\nUpdated with the latest numbers.", stale_target.body),
        )
        .send()
        .await?;

    // The pricing agent, over the API: refused a direct price edit, asks to reprice twice.
    let tote = product("BAG-0001").await?;
    let mug = product("CER-0201").await?;
    expect(
        pricing
            .update(&tote)
            .set(Product::price, "19.90".parse::<Decimal>()?)
            .send()
            .await,
        StatusCode::FORBIDDEN,
    )?;
    pricing
        .run(
            reprice,
            &tote,
            RepriceInput::new("22.90", "Competitors dropped to 22.50."),
        )
        .await?
        .pending()?;
    let repriced = pricing
        .run(reprice, &mug, RepriceInput::new("19.50", "Cost went up 8%."))
        .await?
        .pending()?;
    // It also files products, and so does Otto's agent.
    out_of_line(|| file_products(pricing, catalog, &tote)).await?;

    // Decisions: Ada approves one, rejects one, and the stale one can't run; Otto (ops) approves
    // the mug.
    ada.approve(&approved, Some("Looks good.")).await?;
    ada.reject(&rejected, Some("Needs a sharper headline first.")).await?;
    expect(ada.approve(&stale, None).await, StatusCode::CONFLICT)?;
    otto.approve(&repriced, Some("Matches the new cost.")).await?;
    Ok(())
}

/// Housekeeping, people at work, background runs and the bell.
async fn housekeeping(
    ada: &Acting,
    otto: &Acting,
    cleanup: &Acting,
    tidy: &Acting,
    moderator: &Acting,
) -> laravel::Result<()> {
    // Housekeeping: the cleanup agent trashes two abandoned orders. Ada's own agent asks her to
    // delete one for good, and she restores the other.
    let abandoned = Order::query()
        .filter(Order::status.eq(OrderStatus::Pending))
        .order_by(Order::placed_on)
        .limit(2)
        .get()
        .await?;
    for order in &abandoned {
        cleanup.delete(order).send().await?;
    }
    tidy.force_delete(&abandoned[0]).await?.pending()?;
    ada.restore(&abandoned[1]).await?.completed()?;
    // Ada trashes an old shipped order: outside the cleanup agent's scope, so only admins see it in
    // Deleted.
    let old_shipped = Order::query()
        .filter(Order::status.eq(OrderStatus::Shipped))
        .order_by(Order::placed_on)
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no shipped order"))?;
    ada.delete(&old_shipped).send().await?;

    // People at work: Otto restocks the towels, Ada refunds an order and adds a colleague.
    otto.run(restock, &product("HOME-0102").await?, RestockInput { quantity: 24 })
        .await?
        .completed()?;
    let shipped = Order::query()
        .filter(Order::status.eq(OrderStatus::Shipped) & Order::id.ne(old_shipped.id))
        .order_by(Order::placed_on)
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no shipped order"))?;
    ada.run(refund, &shipped, NoInput {}).await?.completed()?;
    ada.resource("users")
        .create(json!({
            "name": "Noah North",
            "email": "noah@example.com",
            "role": "ops",
            "password": "correct horse battery",
        }))
        .await?;

    // Background work (inline on the `sync` queue): Otto rescrapes three products, one of whose
    // supplier pages doesn't answer, then a product whose page is down, so the run fails. The
    // runs list has both, and Otto's bell their notices.
    // Picked by what their pages do, not by id: ids keep counting between tests on a server.
    // Products on sale only, inside Otto's scope (the demo limits ops to products on sale).
    let (mut answering, mut silent): (Vec<Product>, Vec<Product>) = Product::query()
        .filter(Product::active.eq(true))
        .order_by(Product::id)
        .get()
        .await?
        .into_iter()
        .partition(|product| page_answers(&product.sku));
    if answering.len() < 2 || silent.len() < 2 {
        return Err(laravel::Error::msg("too few products on sale to rescrape"));
    }
    let down = silent.remove(1);
    let three = vec![answering.remove(0), answering.remove(0), silent.remove(0)];
    otto.run(rescrape, &three, RescrapeInput::default()).await?.queued()?;
    otto.run(rescrape, &down, RescrapeInput::default()).await?.queued()?;

    // The bell: notices from the app, and one from the moderator agent (`agent_notifications`).
    Notice::new("Nightly stock sync finished")
        .body("Every product was checked; a few are running low.")
        .to_roles(["admin", "ops"])
        .link(Link::list::<Product>(field(Product::stock).lt(10)))
        .send()
        .await?;
    Notice::new("Payment provider maintenance tonight")
        .body("Refunds wait in the provider's queue until 02:00 UTC.")
        .tone(Tone::Warning)
        .to_roles(["admin"])
        .send()
        .await?;
    moderator
        .notify(
            Notice::new("Articles are waiting for review")
                .body("I asked to publish four drafts; each request has a note.")
                .to_roles(["admin"]),
        )
        .await?;
    Ok(())
}

/// Two agents file the tote. The pricing agent's attach (the tote among the gifts) runs at once;
/// the detach by Otto's (the tote out of Travel) waits for him, since each placement holds a
/// position.
async fn file_products(pricing: &Acting, catalog: &Acting, tote: &Product) -> laravel::Result<()> {
    let category = |name: &'static str| async move {
        Category::query()
            .filter(Category::name.eq(name))
            .first()
            .await?
            .ok_or_else(|| laravel::Error::msg(format!("no category {name}")))
    };
    let placement = |id: i64| ActionRequest::targets([tote.id.to_string()]).input(json!({ "ids": [id] }));
    pricing
        .resource("products")
        .run("@attach.categories", placement(category("Gifts").await?.id))
        .await?
        .completed()?;
    catalog
        .resource("products")
        .run("@detach.categories", placement(category("Travel").await?.id))
        .await?
        .pending()?;
    Ok(())
}

/// The future `start` returns, built and boxed in this function's own frame. In a debug build an
/// async function's frame holds a slot as large as each future it awaits, for as long as it runs,
/// and the kernel calls under this seeder run on a test thread's 2 MiB stack: so each part of
/// [`activity`] runs in a frame of its own, gone before the next part starts.
fn out_of_line<F: Future>(start: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(start())
}

/// A seeded person, as the SPA would see them.
async fn person(panel: &PanelRuntime, email: &str) -> laravel::Result<Acting> {
    let user = User::query()
        .filter(User::email.eq(email))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no user {email}")))?;
    Ok(panel.user(user.id).await?.via(Surface::Web))
}

/// A person's id in `users`.
fn owner_key(person: &Acting) -> laravel::Result<i64> {
    person
        .actor()
        .user_key()
        .ok_or_else(|| laravel::Error::msg("a seeded person has a user id"))
}

async fn product(sku: &str) -> laravel::Result<Product> {
    Product::query()
        .filter(Product::sku.eq(sku))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no product {sku}")))
}

/// `by` asks to publish `article`, saying why.
async fn ask_to_publish(by: &Acting, article: &Article, reason: &str) -> BackroomResult<approvals::ActionOutcome> {
    let request = ActionRequest::targets([article.id.to_string()]).reason(reason);
    by.resource("articles").run("publish", request).await
}

fn ago(span: Span) -> laravel::Result<ZonedDateTime> {
    Ok(laravel::now().checked_sub(span)?)
}

/// Expects the kernel to refuse with exactly `status` (403 refusals are in the audit log). Any
/// other outcome, a database failure included, fails the seeder.
fn expect<T>(result: BackroomResult<T>, status: StatusCode) -> laravel::Result<()> {
    match result {
        Err(error) if error.status() == status => Ok(()),
        Err(error) => Err(laravel::Error::msg(format!("expected {status}, got {error:?}"))),
        Ok(_) => Err(laravel::Error::msg(format!("expected {status}, but it succeeded"))),
    }
}
