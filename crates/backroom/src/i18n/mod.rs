//! The panel's own text in other languages.
//!
//! The server sends English, and beside each message it can key, a stable `key` and its `params`,
//! so the SPA renders the message in the viewer's language. App text is looked up by its
//! English in a catalog's `app` map in the SPA. Translations live in Laravel's language files
//! (`files.rs`), from which the server builds the [`catalog`] the SPA reads. App code translates on
//! the server too, through `AdminContext::t` and Laravel's own `lang::get!`, whose language is the
//! viewer's (`speak`), and a `localized` widget's data is shown as sent.

pub mod catalog;
pub(crate) mod declared;
pub(crate) mod files;
pub mod locale;
pub(crate) mod messages;
pub mod plural_categories;
pub(crate) mod server;
#[cfg(test)]
mod tests;
pub(crate) mod tooling;

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub use catalog::Catalog;
pub use server::Localized;

/// A keyed message as the wire carries it: a catalog key and its parameters, from which a client
/// renders the text in its own language (a notice's `title_i18n` clauses, an error's `key`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A catalog key with its parameters (`backroom::i18n::Text::key_json`).")
)]
#[non_exhaustive]
pub struct MessageRef {
    /// The catalog key.
    pub key: String,
    /// Its parameters.
    pub params: BTreeMap<String, Value>,
}

impl From<&Key> for MessageRef {
    fn from(key: &Key) -> Self {
        Self {
            key: key.key.to_owned(),
            params: key
                .params
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        }
    }
}

/// A message's key and params: what the SPA looks up in the active catalog's `strings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Key {
    /// The stable key, such as `rule.max_length`.
    pub key: &'static str,
    /// The values its placeholders take. A number that changes the wording is `count`; an
    /// `{ "app": "<English>" }` value is app text the SPA translates on its own.
    pub params: BTreeMap<&'static str, Value>,
}

/// A message the kernel or the app sends a person: its English, and its key when it has one.
/// It derefs to the English and serializes as it, so a `Text` reads and travels like the
/// string it replaced; the key travels in the envelope's `key` / `field_keys` / `paths[].key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    english: String,
    key: Option<Key>,
}

impl Text {
    /// A keyed message: its English rendered from the message table.
    pub(crate) fn keyed(key: &'static str, params: BTreeMap<&'static str, Value>) -> Self {
        let english = messages::render(key, &params);
        Self {
            english,
            key: Some(Key { key, params }),
        }
    }

    /// A message from its English and its key, as stored.
    pub(crate) fn from_parts(english: String, key: Option<Key>) -> Self {
        Self { english, key }
    }

    /// An unkeyed message: app text, or a kernel sentence not keyed yet.
    pub fn plain(english: impl Into<String>) -> Self {
        Self {
            english: english.into(),
            key: None,
        }
    }

    /// The English.
    pub fn english(&self) -> &str {
        &self.english
    }

    /// The key and params, when keyed.
    pub fn key(&self) -> Option<&Key> {
        self.key.as_ref()
    }

    /// The key and params as the envelope sends them (`null` when unkeyed).
    pub fn key_json(&self) -> Value {
        self.key.as_ref().map_or(
            Value::Null,
            |key| serde_json::json!({ "key": key.key, "params": key.params }),
        )
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.english
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.english)
    }
}

impl From<String> for Text {
    fn from(english: String) -> Self {
        Self::plain(english)
    }
}

impl From<&str> for Text {
    fn from(english: &str) -> Self {
        Self::plain(english)
    }
}

impl From<&String> for Text {
    fn from(english: &String) -> Self {
        Self::plain(english.clone())
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.english
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.english == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.english == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        &self.english == other
    }
}

impl Serialize for Text {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.english)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::plain)
    }
}

/// The keys of a field-message map, index for index (`null` where a message is unkeyed): the
/// envelope's `field_keys`.
pub(crate) fn field_keys(fields: &BTreeMap<String, Vec<Text>>) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(name, texts)| (name.clone(), Value::Array(texts.iter().map(Text::key_json).collect())))
            .collect(),
    )
}

/// A keyed message: `msg!("rule.max_length", count = 80)`. The English comes from the one
/// table in `messages.rs`, so a key and its English can't drift.
macro_rules! msg {
    ($key:literal) => {
        $crate::i18n::Text::keyed($key, ::std::collections::BTreeMap::new())
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut params = ::std::collections::BTreeMap::new();
        $( params.insert(stringify!($name), ::serde_json::json!($value)); )+
        $crate::i18n::Text::keyed($key, params)
    }};
}
pub(crate) use msg;

/// Makes `language` Laravel's for the rest of this request, whatever `APP_LOCALE` says: `lang::get!`,
/// validation messages, and the mail and jobs it sends are then in the viewer's language.
pub(crate) fn speak(language: &str) {
    laravel::lang::set_locale(language);
}

/// Runs `work` in another language than what surrounds it: an approved request runs as whoever
/// asked, inside the approver's request.
pub(crate) use crate::model_shim::in_language;

/// An app-text param: the SPA renders it through the catalog's `app` map.
pub(crate) fn app(english: &str) -> Value {
    serde_json::json!({ "app": english })
}
