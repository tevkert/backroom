//! Reorderable lists: a resource whose rows people drag into order and agents move one at a time,
//! by an integer position column the kernel assigns, optionally ordered separately per value of a
//! partition column.

/// Positions are written this far apart, so most moves land in a gap and write one row.
pub(crate) const STEP: i64 = 1024;

/// The most rows of one partition a move reads and locks.
pub(crate) const REORDER_MAX: u64 = 1_000;

/// A resource's reorder declaration (`o.reorderable(..)`): the position column, and the column
/// whose value partitions the order, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reorder {
    /// The integer column rows are ordered by.
    pub column: String,
    /// The column whose value partitions the order (`None`: one order for the whole list).
    pub within: Option<String>,
}

impl Reorder {
    pub(crate) fn new(column: &str) -> Self {
        Self {
            column: column.to_owned(),
            within: None,
        }
    }
}

/// What a move did: the moved row's new version (`None` once the actor can't read it), its
/// position, whether anything was written, and how many other rows were renumbered. It is also
/// the reply of `PATCH /resources/{slug}/reorder`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "ReorderReply"))]
#[non_exhaustive]
pub struct Reordered {
    /// The moved row's key.
    pub id: String,
    /// Its version after the move, as the actor reads it.
    pub version: Option<String>,
    /// Its position.
    pub position: i64,
    /// `false` when the row already sat there and nothing was written.
    pub moved: bool,
    /// How many other rows the move renumbered.
    pub renumbered: u32,
}

/// Where a move puts its row: right after a row (`None`: at the top) or right before one (`None`:
/// at the bottom). Build one freely; a `match` on it needs a `_` arm, as a later place (next to a
/// row by its position, say) may join these.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Place {
    /// Right after this row; `None` is the top.
    After(Option<String>),
    /// Right before this row; `None` is the bottom.
    Before(Option<String>),
}

/// A move's request body, `{ "id", "after" }` or `{ "id", "before" }` (keys as strings or
/// integers, `null` for the top or the bottom): the row's key and its place.
///
/// # Errors
///
/// `422` for an unknown key, a missing or malformed `id`, a key that isn't a string or an
/// integer, or not exactly one of `after` and `before`.
pub(crate) fn request(body: &serde_json::Map<String, serde_json::Value>) -> crate::BackroomResult<(String, Place)> {
    use crate::i18n::msg;
    use serde_json::Value;
    let wrong =
        |field: &str, message: crate::i18n::Text| crate::BackroomError::invalid_field(field.to_owned(), message);
    if let Some(unknown) = body
        .keys()
        .find(|key| !matches!(key.as_str(), "id" | "after" | "before"))
    {
        return Err(wrong(unknown, msg!("rule.unknown_field")));
    }
    let key = |field: &str, value: &Value| match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) if number.is_i64() || number.is_u64() => Ok(number.to_string()),
        _ => Err(wrong(field, msg!("reorder.neighbour"))),
    };
    // The moved row's key is the request's own: a malformed one is said about it, never as a
    // neighbour outside the list.
    let id = match body.get("id") {
        Some(Value::Number(number)) if !(number.is_i64() || number.is_u64()) => {
            return Err(wrong("id", msg!("rule.shape.whole_number")));
        }
        Some(value @ (Value::String(_) | Value::Number(_))) => key("id", value)?,
        _ => return Err(wrong("id", msg!("rule.required"))),
    };
    let neighbour = |field: &str, value: &Value| match value {
        Value::Null => Ok(None),
        value => key(field, value).map(Some),
    };
    match (body.get("after"), body.get("before")) {
        (Some(after), None) => Ok((id, Place::After(neighbour("after", after)?))),
        (None, Some(before)) => Ok((id, Place::Before(neighbour("before", before)?))),
        _ => Err(wrong("after", msg!("reorder.place"))),
    }
}
