//! Transition graphs and the descriptions of action tools.

use super::*;

use crate::wire::manifest::{ActionEntry, TransitionEdge, TransitionGraph};

impl Endpoint {
    fn literal(&self) -> Option<Value> {
        match self {
            Self::Actor => None,
            Self::Null => Some(Value::Null),
            Self::Value(value) => Some(value.clone()),
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Actor => "you".into(),
            Self::Null => "empty".into(),
            Self::Value(Value::String(text)) => format!("`{text}`"),
            Self::Value(value) => format!("`{value}`"),
        }
    }
}

/// Use the same admission decision as the action list, including column readability.
pub(crate) fn graphs(res: &dyn ErasedResource, actions: &[ActionEntry]) -> Vec<TransitionGraph> {
    res.transitions()
        .iter()
        .filter_map(|transition| {
            let edges: Vec<_> = transition
                .edges
                .iter()
                .filter(|edge| actions.iter().any(|a| a.name == edge.action))
                .map(|edge| TransitionEdge {
                    action: edge.action.into(),
                    from: edge.from.iter().filter_map(Endpoint::literal).collect(),
                    from_actor: edge.from.contains(&Endpoint::Actor),
                    to: edge.destination().literal().unwrap_or(Value::Null),
                    to_actor: edge.destination() == &Endpoint::Actor,
                })
                .collect();
            (!edges.is_empty()).then(|| TransitionGraph {
                column: transition.column.into(),
                edges,
            })
        })
        .collect()
}

pub(crate) fn sentence(res: &dyn ErasedResource, action: &str) -> Option<String> {
    let (transition, edge) = bound(res, action)?;
    let column = transition.column;
    let from = edge
        .from
        .iter()
        .map(Endpoint::describe)
        .collect::<Vec<_>>()
        .join(" or ");
    let to = edge.destination().describe();
    Some(if edge.involves_actor() {
        format!("It sets `{column}` from {from} to {to}.")
    } else {
        format!("It moves `{column}` from {from} to {to}; it refuses other records.")
    })
}
