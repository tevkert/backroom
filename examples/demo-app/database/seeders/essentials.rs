use laravel::db::seeder;
use laravel::model::create;

use crate::models::{Article, ArticleStatus, Category, Seo, User};

/// The people (an admin `admin@example.com` / `password`, an ops user, a second admin, and a
/// human moderator; every password is `password`), two categories, and the three walkthrough
/// articles. The password is hashed once for everyone, so seeding stays fast.
#[seeder(without_events)]
pub async fn essentials() -> laravel::Result<()> {
    let password = laravel::hash::make("password").await?;
    let admin = create!(User {
        name: "Ada Admin",
        email: "admin@example.com",
        password: password.clone(),
        role: "admin",
    })
    .await?;
    // Mia reads the panel in Russian.
    for (name, email, role, locale) in [
        ("Otto Ops", "ops@example.com", "ops", None),
        ("Lena Lambert", "lena@example.com", "admin", None),
        ("Mia Moreau", "mia@example.com", "moderator", Some("ru".to_owned())),
        // A writer, who owns the two drafts below, and a customer, who reads their own
        // orders (the shop seeds `sam@example.net`'s).
        ("Wren Writer", "wren@example.com", "writer", None),
        ("Sam Customer", "sam@example.net", "customer", None),
    ] {
        create!(User {
            name,
            email,
            password: password.clone(),
            role,
            locale,
        })
        .await?;
    }

    // The categories' hand-picked order, 1,024 apart (the list sorts by it and admins drag rows).
    for (position, (name, description)) in [("Engineering", "How we build."), ("Announcements", "News for users.")]
        .into_iter()
        .enumerate()
    {
        create!(Category {
            name,
            description: Some(description.to_owned()),
            position: (position as i32 + 1) * 1024,
        })
        .await?;
    }

    let articles = [
        (
            "Hello, backroom",
            "hello-backroom",
            ArticleStatus::Draft,
            "Our first post.",
        ),
        (
            "Agents with guardrails",
            "agents-with-guardrails",
            ArticleStatus::InReview,
            "Why approvals matter.",
        ),
        (
            "Release notes 0.1",
            "release-notes-0-1",
            ArticleStatus::Published,
            // A Markdown body.
            "## What shipped\n\n- **Approvals** for agent actions\n- An audit log you can *filter*\n\nSee the [changelog](https://example.com/changelog).",
        ),
    ];
    for (title, slug, status, body) in articles {
        create!(Article {
            title,
            slug,
            body,
            status,
            author_id: Some(admin.id),
            internal_notes: Some("Embargoed until legal signs off.".to_owned()),
            published_at: (status == ArticleStatus::Published).then(|| laravel::now().timestamp()),
            // A struct, a presence toggle, and the note an in-review article must carry.
            seo: (status == ArticleStatus::Published).then(|| Seo {
                title: Some(format!("{title} | Backroom")),
                description: Some("What shipped in the first release.".to_owned()),
                keywords: vec!["release".to_owned(), "changelog".to_owned()],
                noindex: false,
            }),
            featured_since: (status == ArticleStatus::Published).then(|| laravel::now().timestamp()),
            review_note: (status == ArticleStatus::InReview).then(|| "Check the approval example.".to_owned()),
        })
        .await?;
    }
    // Wren's own drafts, which a writer's owner rule shows her.
    let wren = User::query()
        .filter(User::email.eq("wren@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the writer was just created"))?;
    for (title, slug) in [
        ("A writer's first draft", "a-writers-first-draft"),
        ("Notes on owner scopes", "notes-on-owner-scopes"),
    ] {
        create!(Article {
            title,
            slug,
            body: "Wren's draft.",
            status: ArticleStatus::Draft,
            author_id: Some(wren.id),
        })
        .await?;
    }
    Ok(())
}
