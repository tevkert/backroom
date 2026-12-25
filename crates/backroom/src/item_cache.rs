//! Board items cached for a short time, only for callers who read every source
//! unrestricted and aren't viewing as someone.
//!
//! The entry lives in the app's default `laravel::cache` store under `backroom:item:{sha256}`.
//! The hash covers a tagged, length-prefixed encoding of everything the value may depend on.
//! No row scope is in it: a restricted caller never reads or writes the cache.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::context::AdminContext;
use crate::data::WidgetData;
use crate::schema::profile::IsoTimestamp;

/// The shortest `cache_for`.
pub(crate) const MIN: Duration = Duration::from_secs(5);
/// The longest `cache_for`.
pub(crate) const MAX: Duration = Duration::from_secs(24 * 60 * 60);
/// The entry and key format; a change never reads an older entry.
const FORMAT: u32 = 1;

/// The stored entry.
#[derive(Serialize, Deserialize)]
struct Entry {
    v: u32,
    computed_at: IsoTimestamp,
    data: WidgetData,
}

/// A cache key, built field by field: each field is a tag byte, a presence byte and, when
/// present, its length and bytes, so no two field lists encode the same.
pub(crate) struct Key(Vec<u8>);

impl Key {
    /// A key for item `item` of board `board` on panel `panel`.
    pub(crate) fn new(panel: &str, board: &str, item: &str) -> Self {
        let mut key = Self(Vec::new());
        key.text(b'v', env!("CARGO_PKG_VERSION"))
            .text(b'f', &FORMAT.to_string())
            .text(b'p', panel)
            .text(b'b', board)
            .text(b'i', item);
        key
    }

    /// Adds `text` under `tag`.
    pub(crate) fn text(&mut self, tag: u8, text: &str) -> &mut Self {
        self.0.push(tag);
        self.0.push(1);
        self.0.extend((text.len() as u64).to_be_bytes());
        self.0.extend(text.as_bytes());
        self
    }

    /// Adds `text`, or its absence, under `tag`.
    pub(crate) fn opt(&mut self, tag: u8, text: Option<&str>) -> &mut Self {
        match text {
            Some(text) => self.text(tag, text),
            None => {
                self.0.push(tag);
                self.0.push(0);
                self
            }
        }
    }

    /// Adds a list under `tag`: its length, then each element.
    pub(crate) fn list<S: AsRef<str>>(&mut self, tag: u8, items: &[S]) -> &mut Self {
        self.text(tag, &items.len().to_string());
        for item in items {
            self.text(b'.', item.as_ref());
        }
        self
    }

    /// Adds the caller: kind, id, sorted roles, token, read-only flag, claims, surface, and
    /// locale.
    pub(crate) fn caller(&mut self, ctx: &AdminContext) -> &mut Self {
        self.caller_parts(&ctx.actor, ctx.surface.as_str(), ctx.locale())
    }

    fn caller_parts(&mut self, actor: &crate::context::Actor, surface: &str, locale: &str) -> &mut Self {
        let mut roles = actor.roles.clone();
        roles.sort();
        roles.dedup();
        self.text(b'k', actor.kind.as_str())
            .text(b'a', &actor.id)
            .list(b'r', &roles)
            .opt(b't', actor.token_id.as_deref())
            .text(
                b'o',
                match actor.access_mode {
                    crate::AccessMode::ReadOnly => "1",
                    crate::AccessMode::Standard => "s",
                    _ => "0",
                },
            )
            .text(b'c', &actor.claims.canonical_json())
            .text(b's', surface)
            .text(b'l', locale);
        // A delegated agent's owner (absent for everyone else, so earlier keys hold).
        if let Some(owner) = actor.on_behalf_of.as_deref() {
            self.text(b'b', owner);
        }
        self
    }

    /// The store key.
    pub(crate) fn finish(&self) -> String {
        format!("backroom:item:{}", hex::encode(Sha256::digest(&self.0)))
    }
}

/// The entry under `key`: its data and when it was computed. A store error or an entry that
/// doesn't decode is a miss, and is logged.
pub(crate) async fn read(key: &str) -> Option<(IsoTimestamp, WidgetData)> {
    match laravel::cache::get::<Entry>(key).await {
        Ok(Some(entry)) if entry.v == FORMAT => Some((entry.computed_at, entry.data)),
        Ok(Some(_)) | Ok(None) => None,
        Err(error) => {
            tracing::warn!(%error, "backroom: a cached item couldn't be read; computing it");
            None
        }
    }
}

/// Stores `data` under `key` for `ttl`. A failure is logged and ignored.
pub(crate) async fn write(key: &str, computed_at: &IsoTimestamp, data: &WidgetData, ttl: Duration) {
    let entry = Entry {
        v: FORMAT,
        computed_at: *computed_at,
        data: data.clone(),
    };
    let ttl = match jiff::SignedDuration::try_from(ttl) {
        Ok(ttl) => ttl,
        Err(error) => {
            tracing::warn!(%error, "backroom: a cache duration is out of range");
            return;
        }
    };
    if let Err(error) = laravel::cache::put(key, &entry, ttl).await {
        tracing::warn!(%error, "backroom: a computed item couldn't be cached");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_never_run_together() {
        let mut a = Key::new("p", "dashboard", "x");
        a.text(b'q', "ab").text(b'q', "c");
        let mut b = Key::new("p", "dashboard", "x");
        b.text(b'q', "a").text(b'q', "bc");
        assert_ne!(a.finish(), b.finish());
        let mut c = Key::new("p", "dashboard", "x");
        c.opt(b'q', None);
        let mut d = Key::new("p", "dashboard", "x");
        d.opt(b'q', Some(""));
        assert_ne!(c.finish(), d.finish());
        assert!(a.finish().starts_with("backroom:item:"));
    }

    /// Two callers that differ only in their claims never share an entry.
    #[test]
    fn claims_are_part_of_the_caller() {
        let actor = |team: i64| crate::context::Actor {
            id: "agent:bot".into(),
            kind: crate::context::ActorKind::Agent,
            roles: vec!["viewer".into()],
            token_id: Some("t".into()),
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: [("team_id", team)].into_iter().collect(),
        };
        let key = |actor: &crate::context::Actor| {
            let mut key = Key::new("p", "dashboard", "x");
            key.caller_parts(actor, "api", "en");
            key.finish()
        };
        assert_eq!(key(&actor(7)), key(&actor(7)));
        assert_ne!(key(&actor(7)), key(&actor(8)));
        let mut none = actor(7);
        none.claims = crate::claims::Claims::new();
        assert_ne!(key(&actor(7)), key(&none));
    }
}
