//! Articles: admins see everything; the moderator agent sees unpublished articles, edits their
//! title and body, and asks an admin to publish them. Articles carry tags (a many-to-many field),
//! "see also" links to other articles (read-only), and their author's email (admins only).
//! The body is Markdown, `seo` is a struct, "Featured" is a presence toggle, and the review
//! note shows (and is required) only while the article is in review. Reply takes Markdown.

use backroom::prelude::*;

use crate::models::{Article, ArticleStatus, Tag, User};

#[backroom::resource]
impl ModelResource for Article {
    fn options(o: &mut Options<Self>) {
        o.icon("file-text")
            .group("Content")
            .search((Article::id, Article::title, Article::slug))
            .subtitle(Article::status)
            .default_sort(Article::published_at, Direction::Desc)
            // A new article is its creator's, or its owner's when an agent creates it; a bot that acts
            // for nobody can't.
            .owned_by(Article::author_id);
        // The list as a board: one lane per status, the author's email on the cards for admins.
        o.screens(|s| {
            s.index(
                "demo-articles-board",
                (
                    Article::title,
                    Article::status,
                    Article::published_at,
                    Article::author_id,
                ),
            )
            .optional("author_email")
            .label("Board");
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Article::id).filterable(true);
        f.panel("Content", |f| {
            f.field(Article::title).rules(rules![max_length(200)]);
            f.field(Article::slug)
                .filterable(true)
                .search_mode(SearchMode::Exact)
                .slug_from(Article::title)
                .rules(rules![
                    max_length(200),
                    unique,
                    pattern(
                        r"^[\p{Alphabetic}\p{N}]+(?:-[\p{Alphabetic}\p{N}]+)*$",
                        "Letters, digits and single dashes."
                    )
                ]);
            f.field(Article::body).markdown();
            f.field(Article::seo).label("SEO").hide_on_index();
        });
        f.panel("Publishing", |f| {
            // Moderators, people and agents alike, publish through the action.
            f.field(Article::status)
                .default(ArticleStatus::Draft)
                .badge([
                    (ArticleStatus::InReview, Tone::Info),
                    (ArticleStatus::Published, Tone::Positive),
                ])
                .write_roles(["admin"]);
            f.field(Article::author_id);
            f.field(Article::last_edited_by)
                .set_on_save(|ctx| Some(ctx.actor.id.clone()))
                .label("Last edited by");
            // Drafts (never published) sort last both ways, on every database.
            f.field(Article::published_at).read_only().nulls_last();
            // The list leads with when an article went live; when it was drafted or last touched
            // waits in the Columns menu, so the titles keep their room.
            f.field(Article::created_at).optional_on_index();
            f.field(Article::updated_at).optional_on_index();
            f.field(Article::featured_since)
                .label("Featured")
                .toggle()
                .optional_on_index();
            f.field(Article::review_note)
                .label("Review note")
                .help("What the reviewer should check.")
                .visible_when(field(Article::status).eq(ArticleStatus::InReview))
                .required(true)
                .hide_on_index();
            f.via("author_email", Article::author_id, User::email)
                .label("Author's email")
                .read_roles(["admin"]);
        });
        f.panel("Related", |f| {
            f.many(Article::tags)
                .show_on_index()
                .max_items(20)
                // "New tag" beside the picker.
                .create_inline();
            // A self-relation: read-only in the panel (the seeder links articles directly).
            f.many(Article::related_articles).label("See also").read_only();
        });
        f.panel("Internal", |f| {
            f.field(Article::internal_notes).read_roles(["admin"]).redact();
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(
                ["moderator"],
                Ops::READ | Ops::UPDATE | Ops::ACTIONS,
                field(Article::status).ne(ArticleStatus::Published),
            )
            // A writer reads, edits and creates their own articles.
            .owner(["writer"], Ops::READ | Ops::UPDATE | Ops::CREATE, Article::author_id)
    }

    /// Logs status changes after the change commits (mail and webhooks would go here).
    async fn after_update(ctx: &AdminContext, before: &Self, after: &Self) -> backroom::Result<()> {
        if before.status != after.status {
            let (slug, by) = (after.slug.clone(), ctx.actor.id.clone());
            laravel::db::after_commit(move || async move {
                tracing::info!(%slug, %by, "article status changed");
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    fn actions() -> Actions<Self> {
        actions![publish, import_feed, reply]
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::toggle("unassigned", || field(Article::author_id).is_null())
                .label("Unassigned")
                .help("Articles nobody has picked up.")
                .agent(),
            Filter::toggle("featured_tag", || Clause::has(
                Article::tags,
                field(Tag::featured).eq(true)
            ))
            .label("Has a featured tag")
            .agent(),
            // By tag names: any of them, all of them, or none of them.
            Filter::has_any("tagged", Article::tags, Tag::name)
                .label("Tagged with any of")
                .agent(),
            Filter::has_all("tagged_all", Article::tags, Tag::name).label("Tagged with all of"),
            Filter::has_none("not_tagged", Article::tags, Tag::name).label("Not tagged with"),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("in_review", "In review")
                .filter(field(Article::status).eq(ArticleStatus::InReview))
                .help("Waiting for an editor.")
                .badge(Tone::Info)
                .agent(),
            View::new("drafts", "Drafts").filter(field(Article::status).eq(ArticleStatus::Draft)),
            View::new("untagged", "Untagged")
                .filter(Clause::doesnt_have(Article::tags, Clause::all()))
                .help("Articles without a tag you can see."),
            View::new("mine", "My articles").filter_with((Article::author_id,), |ctx: &AdminContext| {
                backroom::parse_human_actor_id(&ctx.actor.id)
                    .and_then(|id| id.as_i64())
                    .map(|id| field(Article::author_id).eq(id))
            }),
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Awaiting review")
                .poll(secs(20))
                .filter(field(Article::status).eq(ArticleStatus::InReview))
                .lower_is_better()
                .on_dashboard(),
            // A few articles a day: whole counts read best as bars.
            Metric::trend("Published", Article::published_at)
                .daily()
                .bars()
                .ranges([Range::Days(30), Range::Days(90)])
                .on_dashboard(),
        ]
    }
}

/// Refuses articles that are already published.
fn not_published(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status").and_then(Value::as_str) == Some("published")).then(|| "Already published.".to_owned())
}

/// What Publish sets on an article, but for its time: that is the approval's, unknown until then.
fn publish_preview(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "published" })
}

/// Publishes the selected articles.
#[backroom::action(
    mutating,
    roles("admin", "moderator"),
    approval(by("admin"), ttl = "1h"),
    confirm = "Publish these articles?",
    button = "Publish",
    primary,
    can_run(not_published, Article::status),
    preview(publish_preview, Article::status)
)]
pub async fn publish(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let published = Article::query()
        .filter(Article::id.is_in(articles.keys()))
        .update()
        .status(ArticleStatus::Published)
        .published_at(Some(laravel::now().timestamp()))
        .await?;
    let noun = if published == 1 { "article" } else { "articles" };
    Ok(ActionResponse::message(format!("Published {published} {noun}.")).with_data(json!({ "published": published })))
}

/// Shows what importing the articles feed would bring in, as a file to check first.
#[backroom::action(read_only, roles("admin"), standalone(Article))]
pub async fn import_feed() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("The feed has 1 new article.")
        .download("articles-feed.csv", "/samples/articles-feed.csv"))
}

#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ReplyInput {
    /// What to tell the author.
    pub body: Markdown,
}

/// Replies to the article's author, written in Markdown.
#[backroom::action(read_only, roles("admin"), button = "Reply", show(detail), sheet)]
pub async fn reply(article: One<Article>, input: ReplyInput) -> backroom::Result<ActionResponse> {
    let title = article.model().await?.title;
    Ok(ActionResponse::message(format!(
        "Replied about \u{201c}{title}\u{201d} ({} characters).",
        input.body.chars().count()
    )))
}
