//! Display names for the actors a response mentions, keyed by kind: humans from the host app's
//! name resolver (one batched call), agents and services from their ID.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::context::ActorKind;
use crate::{PanelRuntime, parse_human_actor_id};

/// The longest display name shown.
const MAX_NAME: usize = 80;

/// Names by kind, then by actor ID: `{ "human": { "user:1": "Ada" }, "agent": {..}, "service": {..} }`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Display names by actor kind, then by actor ID (`backroom::actors::ActorNames`).")
)]
#[non_exhaustive]
pub struct ActorNames {
    /// People.
    pub human: BTreeMap<String, String>,
    /// AI agents.
    pub agent: BTreeMap<String, String>,
    /// Automated services.
    pub service: BTreeMap<String, String>,
}

impl ActorNames {
    /// The name of `id` as an actor of `kind`, or the ID itself.
    pub fn name_of(&self, kind: ActorKind, id: &str) -> String {
        let map = match kind {
            ActorKind::Human => &self.human,
            ActorKind::Agent => &self.agent,
            ActorKind::Service => &self.service,
        };
        map.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }
}

/// The suffix of a person's panel-managed assistant actor ID (`agent:<owner>/backroom.assistant`).
const ASSISTANT_SUFFIX: &str = "/backroom.assistant";

/// If `id` is a person's managed assistant actor ID, returns that person's actor ID (`user:1`).
fn assistant_owner(id: &str) -> Option<&str> {
    id.strip_prefix("agent:")?.strip_suffix(ASSISTANT_SUFFIX)
}

/// The display name of a non-human actor: its ID without a leading `agent:` or `service:`.
pub fn bot_name(id: &str) -> String {
    if let Some(owner) = assistant_owner(id) {
        return cap(&format!("{owner} (assistant)")).unwrap_or_else(|| id.to_owned());
    }
    let name = id
        .strip_prefix("agent:")
        .or_else(|| id.strip_prefix("service:"))
        .unwrap_or(id);
    cap(name).unwrap_or_else(|| id.to_owned())
}

fn cap(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.chars().take(MAX_NAME).collect())
}

/// Names for `actors` (each with the kind its row records). Human names come from the panel's
/// resolver in one call; IDs it doesn't name, unparseable IDs, and every ID of a failed call fall
/// back to the ID itself. Names never fail a response.
pub async fn names(rt: &PanelRuntime, actors: &[(ActorKind, String)]) -> ActorNames {
    let mut names = ActorNames::default();
    let mut humans = Vec::new();
    let mut human_lookup = Vec::new();
    let mut assistants = Vec::new();
    for (kind, id) in actors {
        match kind {
            ActorKind::Human => {
                humans.push(id.clone());
                human_lookup.push(id.clone());
            }
            ActorKind::Agent => {
                if let Some(owner) = assistant_owner(id) {
                    human_lookup.push(owner.to_owned());
                    assistants.push((id.clone(), owner.to_owned()));
                } else {
                    names.agent.insert(id.clone(), bot_name(id));
                }
            }
            ActorKind::Service => {
                names.service.insert(id.clone(), bot_name(id));
            }
        }
    }
    humans.sort();
    humans.dedup();
    human_lookup.sort();
    human_lookup.dedup();
    let user_ids: Vec<_> = human_lookup.iter().filter_map(|id| parse_human_actor_id(id)).collect();
    let resolved = if user_ids.is_empty() {
        None
    } else {
        rt.human_names(user_ids).await
    };
    let resolved = match resolved {
        Some(Ok(resolved)) => resolved,
        Some(Err(error)) => {
            tracing::warn!(error = %error, "backroom: resolving display names failed; showing ids");
            std::collections::HashMap::new()
        }
        None => std::collections::HashMap::new(),
    };
    for id in humans {
        let name = resolved
            .get(&id)
            .and_then(|name| cap(name))
            .unwrap_or_else(|| id.clone());
        names.human.insert(id, name);
    }
    for (id, owner) in assistants {
        let label = resolved.get(&owner).and_then(|name| cap(name)).map_or_else(
            || bot_name(&id),
            |owner_name| cap(&format!("{owner_name} (assistant)")).unwrap_or(owner_name),
        );
        names.agent.insert(id, label);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_are_named_by_their_id() {
        assert_eq!(bot_name("agent:moderator-agent"), "moderator-agent");
        assert_eq!(bot_name("agent:user:1/backroom.assistant"), "user:1 (assistant)");
        assert_eq!(bot_name("service:cron"), "cron");
        assert_eq!(bot_name("user:42"), "user:42", "an agent token may carry any id");
        assert_eq!(bot_name("agent:"), "agent:");
        assert_eq!(
            bot_name(&format!("agent:{}", "x".repeat(100))).chars().count(),
            MAX_NAME
        );
    }
}
