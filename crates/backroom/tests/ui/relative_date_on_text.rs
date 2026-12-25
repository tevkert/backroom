use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A day relative to today compares only with a date, date-time or timestamp column.
fn stale() -> Clause<Article> {
    Clause::lt_today(Article::title)
}

fn before() -> Clause<Article> {
    field(Article::title).before(RelativeDate::days_ago(7))
}

fn main() {}
