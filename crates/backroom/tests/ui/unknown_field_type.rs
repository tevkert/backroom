use backroom::Admin;
use laravel::model::model;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, laravel::Enum)]
pub enum Mood {
    Happy,
}

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub mood: Mood,
}

fn main() {}
