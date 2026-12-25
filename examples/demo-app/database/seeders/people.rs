use laravel::db::seeder;
use laravel::model::row;

use crate::models::User;

const FIRST: [&str; 13] = [
    "Noah", "Ava", "Liam", "Zoe", "Ezra", "Nina", "Hugo", "Iris", "Felix", "Maya", "Jonas", "Clara", "Remy",
];

const LAST: [&str; 2] = ["Fischer", "Laurent"];

/// 26 more people (30 with `essentials`), so the Users list pages and the related-article tabs
/// have more than one author: mostly moderators, some ops. Every password is `password`, with the
/// hash `essentials` made, so seeding hashes once and stays fast at production bcrypt rounds.
#[seeder(without_events)]
pub async fn people() -> laravel::Result<()> {
    super::essentials().await?;
    let password = User::query()
        .filter(User::email.eq("admin@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the admin was just created"))?
        .password;
    let mut rows = Vec::new();
    for (index, (last, first)) in LAST
        .iter()
        .flat_map(|last| FIRST.iter().map(move |first| (last, first)))
        .enumerate()
    {
        let name = format!("{first} {last}");
        let email = format!("{}.{}@example.com", first.to_lowercase(), last.to_lowercase());
        let role = if index % 3 == 2 { "ops" } else { "moderator" };
        rows.push(row!(User {
            name: name.as_str(),
            email: email.as_str(),
            password: password.clone(),
            role,
        }));
    }
    User::insert(rows).await?;
    Ok(())
}
