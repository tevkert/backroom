use laravel::db::seeder;
use laravel::model::row;
use laravel::time::ToSpan;

use crate::models::{Article, ArticleStatus, User};

const TOPICS: [&str; 10] = [
    "Approvals",
    "Audit trails",
    "Scoped tokens",
    "MCP tools",
    "Resource files",
    "Dashboards",
    "Field rules",
    "Global search",
    "Related lists",
    "Release notes",
];

const ANGLES: [&str; 4] = ["in practice", "explained", "five tips", "what we learned"];

/// How many articles the archive adds (the walkthrough's three make 300).
pub const ARTICLES: usize = 297;

/// Rows per `INSERT`: well under SQLite's bound-parameter limit.
const BATCH: usize = 200;

/// 297 more articles written over the last 90 days by the admins and moderators: most published
/// (so the "Published" trend has a shape), some in review, some drafts, so lists page, search
/// finds several, and filters bite. Inserted in batches, so seeding stays fast.
#[seeder(without_events)]
pub async fn archive() -> laravel::Result<()> {
    super::essentials().await?;
    super::people().await?;
    let authors = User::query()
        .filter(User::role.is_in(["admin", "moderator"]))
        .order_by(User::id)
        .get()
        .await?;
    let now = laravel::now();
    let mut rows = Vec::with_capacity(ARTICLES);
    for index in 0..ARTICLES {
        let topic = TOPICS[index % TOPICS.len()];
        let angle = ANGLES[(index / TOPICS.len()) % ANGLES.len()];
        let part = index / (TOPICS.len() * ANGLES.len()) + 1;
        let title = if part == 1 {
            format!("{topic} {angle}")
        } else {
            format!("{topic} {angle}, part {part}")
        };
        let slug = title.to_lowercase().replace(", ", "-").replace(' ', "-");
        let status = match index % 7 {
            0 | 3 => ArticleStatus::Draft,
            5 => ArticleStatus::InReview,
            _ => ArticleStatus::Published,
        };
        // Spread over 2–90 days ago, a little uneven so the trend isn't a straight line.
        let days_ago = i64::try_from(2 + index * 88 / (ARTICLES - 1) + index % 3)?;
        let written = now
            .checked_sub(days_ago.days())?
            .checked_sub(i64::try_from(index % 9)?.hours())?;
        let published_at = match status {
            ArticleStatus::Published => Some(written.checked_add(i64::try_from(index % 3 + 1)?.hours())?.timestamp()),
            _ => None,
        };
        rows.push(row!(Article {
            title: title.as_str(),
            slug: slug.as_str(),
            body: format!("A post about {} — {angle}.", topic.to_lowercase()),
            status,
            author_id: authors.get(index % authors.len().max(1)).map(|author| author.id),
            internal_notes: (index % 4 == 0).then(|| "Check the screenshots before it goes out.".to_owned()),
            published_at,
            review_note: (status == ArticleStatus::InReview).then(|| "Check the facts and the links.".to_owned()),
            created_at: written.timestamp(),
            updated_at: written.timestamp(),
        }));
    }
    while !rows.is_empty() {
        let batch: Vec<_> = rows.drain(..rows.len().min(BATCH)).collect();
        Article::insert(batch).await?;
    }
    Ok(())
}
