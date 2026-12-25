//! Users: admins add people and set their passwords (write-only: the model hashes them and
//! nobody reads them back); ops people see the team and fix names, but only admins change roles or
//! passwords. Agents read the team, but every write is a person's (`deny_agents`).
//! Nobody deletes a user here, and each user's page lists the articles they wrote
//! (the list counts them) and, for a customer, the order lines of their orders: a read-only
//! tab through the orders, one query a page.

use backroom::prelude::*;

use crate::models::{Article, Order, OrderLine, User};

#[backroom::resource]
impl ModelResource for User {
    fn options(o: &mut Options<Self>) {
        o.icon("users")
            .group("People")
            .subtitle(User::email)
            .related(Article::author_id)
            .related_through(Order::customer_id, OrderLine::order_id)
            .badge(Tone::Neutral);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(User::name).rules(rules![max_length(80)]);
        f.field(User::email)
            .email()
            .rules(rules![email, unique])
            .write_roles(["admin"]);
        f.field(User::role)
            .help("The panel role: admin, ops, or moderator.")
            .rules(rules![one_of(["admin", "ops", "moderator"])])
            .default("ops")
            .write_roles(["admin"]);
        f.field(User::locale)
            .label("Language")
            .help("The panel language: en or ru. Empty follows the browser.")
            .rules(rules![one_of(["en", "ru"])]);
        f.field(User::password)
            .password()
            .label("New password")
            .help("Required for new users. When editing, leave it empty to keep the current one.")
            .write_roles(["admin"])
            .rules(rules![min_length(8)]);
        f.count("articles", Article::author_id)
            .label("Articles")
            .help("The articles you can see.")
            .show_on_index();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ | Ops::UPDATE)
            .deny(["admin", "ops"], Ops::DELETE | Ops::ACTIONS)
            .deny_agents(Ops::WRITE)
    }
}
