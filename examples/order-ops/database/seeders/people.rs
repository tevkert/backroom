use laravel::db::seeder;
use laravel::model::create;

use crate::models::{Role, User};

/// The four people of the walkthrough, one per role. Every password is `password`.
pub const PEOPLE: [(&str, &str, Role); 4] = [
    ("Ada", "ada@example.com", Role::Admin),
    ("Ben", "ben@example.com", Role::Sales),
    ("Dina", "dina@example.com", Role::Dispatcher),
    ("Sam", "sam@example.com", Role::Supervisor),
];

/// Ada (admin), Ben (sales), Dina (dispatcher) and Sam (supervisor).
#[seeder(without_events)]
pub async fn people() -> laravel::Result<()> {
    let password = laravel::hash::make("password").await?;
    for (name, email, role) in PEOPLE {
        create!(User {
            name,
            email,
            password: password.clone(),
            role,
        })
        .await?;
    }
    Ok(())
}
