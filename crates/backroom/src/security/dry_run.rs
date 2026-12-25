//! The preflight CRUD dry run. A create, update or delete runs its own pre-write steps
//! (authorization and scope, field gates, relation deltas, server values, the version check,
//! required fields, upload tokens without consuming them, conditions and the record rules) and
//! stops there: no `validate` hook, store write, hook, relation or file change, audit row or row
//! lock. The answer says what the real call would write.

use serde::Serialize;
use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::context::{Actor, AdminContext, BackroomResult};
use crate::resource::{ErasedResource, Row};
use crate::security::can_read_field;
use crate::security::enforce::Labels;

/// What a dry run found (`200 { status: "dry_run", .. }`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "A CRUD dry run's answer (`backroom::security::dry_run::DryRun`).",
        rename = "ResourceDryRun"
    )
)]
pub struct DryRun {
    /// Always `dry_run`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String", extend("const" = "dry_run")))]
    pub status: &'static str,
    /// `create`, `update` or `delete`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::wire::records::DryOp"))]
    pub op: &'static str,
    /// `{ field, before, after, origin? }` for a column (`before` only when the actor may read the
    /// row now), `{ field, add, remove }` for a relation delta, `{ field, create, update, delete,
    /// rows, labels? }` for an inline field; `[]` for a delete.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "What would change: `{ field, before?, after, origin? }`, `{ field, add, remove }` or an inline field's rows."
        )
    )]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "Vec<crate::wire::records::ResourceDryChange>")
    )]
    pub changes: Vec<Value>,
    /// How many written fields the actor may not read, changed or not.
    pub changes_hidden: u64,
    /// For a delete: whether the record would move to trash.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "bool"))]
    pub trashes: Option<bool>,
    /// Whether the real call would wait for the owner's confirmation.
    pub confirmation: bool,
    /// Why the real call would be refused although every check passed (`confirmation_unsupported`:
    /// a permanent delete inside a larger write, which can't wait for the owner on its own).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::wire::records::DryRefusal"))]
    pub refused: Option<&'static str>,
    /// What `refused` means, in words: the message the real call's `403` would carry. A `200`
    /// with a diff reads as "allowed" unless the refusal is spelled out beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The message the real call's refusal would carry, beside `refused`.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub refusal_message: Option<crate::i18n::Text>,
    /// The relation titles of the keys the changes show, by field and key, for the rows the actor
    /// may list (as a record reply has them). Only the HTTP routes look them up, and never for a
    /// row the actor can't read.
    #[serde(skip_serializing_if = "Labels::is_empty")]
    pub labels: Labels,
    /// Whether the actor may not read the row, so the answer echoes only the body.
    #[serde(skip)]
    pub(crate) blind: bool,
}

impl DryRun {
    pub(crate) fn new(op: &'static str) -> Self {
        Self {
            status: "dry_run",
            op,
            changes: Vec::new(),
            changes_hidden: 0,
            trashes: None,
            confirmation: false,
            refused: None,
            refusal_message: None,
            labels: Labels::new(),
            blind: false,
        }
    }
}

/// Where a dry write leaves its answer: the pipeline stops with [`stop`] once it is set. A
/// `labelled` cell (the HTTP routes') also asks for the relation titles of what the answer shows;
/// the import check, MCP and `Acting` don't, so a dry run there costs no label query. A `quiet`
/// cell's answer is only counted, never shown (an import check's row past its samples), so its
/// values aren't projected as a read would show them either.
#[derive(Debug, Default)]
pub(crate) struct DryCell {
    answer: std::sync::Mutex<Option<DryRun>>,
    labelled: bool,
    quiet: bool,
}

impl DryCell {
    /// A cell whose answer carries `labels`.
    pub(crate) fn labelled() -> Self {
        Self {
            labelled: true,
            ..Self::default()
        }
    }

    /// A cell whose answer is counted and never shown.
    pub(crate) fn quiet() -> Self {
        Self {
            quiet: true,
            ..Self::default()
        }
    }

    /// Whether the answer is shown, so its values are projected as a read shows them.
    pub(crate) const fn is_shown(&self) -> bool {
        !self.quiet
    }

    /// Whether the answer carries `labels`.
    pub(crate) const fn is_labelled(&self) -> bool {
        self.labelled
    }
}

/// The error a dry write stops on, so its transaction rolls back; the answer is in the cell.
pub(crate) fn stop() -> crate::BackroomError {
    crate::BackroomError::Internal("backroom: dry run stop".to_owned())
}

/// Takes the cell's answer when the write stopped on it; otherwise the write's own outcome.
pub(crate) fn answer<T>(cell: &DryCell, outcome: crate::BackroomResult<T>) -> crate::BackroomResult<DryRun> {
    let taken = cell.answer.lock().map(|mut cell| cell.take()).unwrap_or_default();
    match (taken, outcome) {
        (Some(dry), _) => Ok(dry),
        (None, Err(error)) => Err(error),
        (None, Ok(_)) => Err(crate::BackroomError::Internal(
            "backroom: a dry run finished without an answer".to_owned(),
        )),
    }
}

/// Stores `dry` and stops the write.
pub(crate) fn finish(cell: &DryCell, dry: DryRun) -> crate::BackroomError {
    if let Ok(mut slot) = cell.answer.lock() {
        *slot = Some(dry);
    }
    stop()
}

/// Who wrote a column: the server (a server value, the tenant stamp, an inline parent's key,
/// tenant or position, an appended position) or the resource's `before_save`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Server,
    Derived,
}

/// Each column's [`Origin`], recorded where its value was inserted. It depends only on who wrote
/// the column, never on whether the value equals what the body sent: such a comparison would tell
/// the actor whether a value it guessed is one it can't see.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origins(std::collections::BTreeMap<String, Origin>);

impl Origins {
    /// Records `name` as the server's.
    pub(crate) fn server(&mut self, name: &str) {
        self.0.insert(name.to_owned(), Origin::Server);
    }

    /// Records `name` as set by `before_save`, which runs last and so wins over the server.
    pub(crate) fn derived(&mut self, name: &str) {
        self.0.insert(name.to_owned(), Origin::Derived);
    }

    fn of(&self, name: &str) -> Option<&'static str> {
        self.0.get(name).map(|origin| match origin {
            Origin::Server => "server",
            Origin::Derived => "derived",
        })
    }
}

/// One previewed row: the raw values that decide what changed, and the copies a read would show.
pub(crate) struct RowSides<'a> {
    /// The stored row as the store returns it (`None` on a create).
    pub(crate) before: Option<&'a Value>,
    /// The stored row projected as a read projects it (`None` on a create or a blind write).
    pub(crate) shown_before: Option<&'a Value>,
    /// The row the save would write.
    pub(crate) write_data: &'a Row,
    /// `write_data` projected as a read would project it once written.
    pub(crate) shown_after: &'a Row,
    /// What the body sent, checked: all a blind answer echoes.
    pub(crate) submitted: &'a Row,
    pub(crate) origins: &'a Origins,
    /// The actor may not read the row: only what it sent is echoed.
    pub(crate) blind: bool,
}

/// Copies of `befores` and `afters` (rows of `res`) as a read would show them: another tenant's
/// link keys become `null` (one query per linked field for all the rows together), and a file
/// value that is a stored key becomes its metadata, on either side (an upload's is metadata
/// already). The originals are left as they are. For an answer that isn't `shown`, plain copies.
pub(crate) async fn shown_rows(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    (befores, afters): (&[&Value], &[&Row]),
    shown: bool,
) -> BackroomResult<(Vec<Value>, Vec<Row>)> {
    if !shown {
        let befores = befores.iter().map(|row| (*row).clone()).collect();
        return Ok((befores, afters.iter().map(|row| (*row).clone()).collect()));
    }
    let mut rows: Vec<Value> = befores.iter().map(|row| (*row).clone()).collect();
    rows.extend(afters.iter().map(|row| Value::Object((*row).clone())));
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, &mut rows)
        .await?;
    let mut shown_afters = Vec::with_capacity(afters.len());
    for row in rows.split_off(befores.len()) {
        let mut row = match row {
            Value::Object(row) => row,
            _ => Row::new(),
        };
        if !crate::files::write::stored_keys(res, &row).is_empty() {
            let record = row.get(res.id_field()).and_then(crate::security::enforce::key_text);
            crate::files::write::project_stored_keys(rt, res, record.as_deref(), &mut row).await?;
        }
        shown_afters.push(row);
    }
    let mut shown_befores = Vec::with_capacity(rows.len());
    for row in rows {
        let projections = crate::files::write::projections(rt, res, &row).await?;
        shown_befores.push(crate::files::write::apply(&projections, row));
    }
    Ok((shown_befores, shown_afters))
}

/// The column changes of a create or update, and how many written fields are hidden.
///
/// Whether a column changed is decided on the raw values, and what shows is the projected copies.
/// A column whose written value equals the stored one drops, and so does one whose two shown
/// values are equal (both hidden), so the answer tells nothing a read doesn't. A blind write
/// echoes only what the body sent.
pub(crate) fn column_changes(res: &dyn ErasedResource, actor: &Actor, sides: &RowSides<'_>) -> (Vec<Value>, u64) {
    let mut changes = Vec::new();
    let mut hidden = 0;
    let write_only = |name: &str| res.field(name).is_some_and(crate::schema::FieldDef::is_write_only);
    if sides.blind {
        // A row the actor can't read: exactly what it sent, never what a hook made of it. An upload
        // the body sent shows as the metadata the check read from its receipt (no hook sets a file
        // field), which describes the file the actor itself uploaded.
        let upload = |name: &str, sent: &Value| {
            sent.get("upload").is_some()
                && res
                    .field(name)
                    .is_some_and(|field| matches!(field.kind, crate::schema::FieldType::File(_)))
        };
        for (name, sent) in sides.submitted {
            let after = if write_only(name) {
                json!("[changed]")
            } else if upload(name, sent) {
                sides.write_data.get(name).unwrap_or(sent).clone()
            } else {
                sent.clone()
            };
            changes.push(json!({ "field": name, "after": after }));
        }
        return (changes, 0);
    }
    for (name, after) in sides.write_data {
        let readable = res.field(name).is_some_and(|field| can_read_field(actor, field));
        // A field the actor can't read counts as hidden whether or not it changes: comparing it
        // with the stored value first would answer whether a guess was right.
        if !readable {
            hidden += 1;
            continue;
        }
        let shown_after = sides.shown_after.get(name).unwrap_or(after);
        let mut change = serde_json::Map::new();
        change.insert("field".to_owned(), json!(name));
        if let Some(before) = sides.before {
            if before.get(name) == Some(after) {
                continue;
            }
            let shown_before = sides
                .shown_before
                .and_then(|shown| shown.get(name))
                .unwrap_or(&Value::Null);
            if shown_before == shown_after {
                continue;
            }
            let value = if write_only(name) {
                json!("[changed]")
            } else {
                shown_before.clone()
            };
            change.insert("before".to_owned(), value);
        }
        let value = if write_only(name) {
            json!("[changed]")
        } else {
            shown_after.clone()
        };
        change.insert("after".to_owned(), value);
        if let Some(origin) = sides.origins.of(name) {
            change.insert("origin".to_owned(), json!(origin));
        }
        changes.push(Value::Object(change));
    }
    (changes, hidden)
}

/// The relation deltas as submitted, `{ field, add, remove }` (the deltas' check already refused
/// a many field the actor can't read).
pub(crate) fn relation_changes(deltas: &crate::relations::RelationDeltas) -> Vec<Value> {
    deltas
        .entries()
        .iter()
        .map(|(name, delta)| {
            json!({
                "field": name,
                "add": delta.get("add").cloned().unwrap_or(Value::Null),
                "remove": delta.get("remove").cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

/// The dry run of `ctx`'s create or update, from what the pipeline computed. `before` is the
/// stored row (raw), and `readable` the same row when the actor may `Get` it now, unprojected;
/// `None` for a create or a blind write.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn of_write(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    cell: &DryCell,
    op: &'static str,
    before: Option<&Value>,
    readable: Option<Value>,
    write_data: &Row,
    submitted: &Row,
    origins: &Origins,
    deltas: &crate::relations::RelationDeltas,
) -> BackroomResult<DryRun> {
    let actor = &ctx.actor;
    let blind = before.is_some() && readable.is_none();
    let befores: Vec<&Value> = readable.iter().collect();
    let (mut shown_befores, shown_afters) =
        shown_rows(rt, ctx, res, (&befores, &[write_data]), cell.is_shown()).await?;
    let shown_before = shown_befores.pop();
    let sides = RowSides {
        before,
        shown_before: shown_before.as_ref(),
        write_data,
        shown_after: shown_afters.first().unwrap_or(write_data),
        submitted,
        origins,
        blind,
    };
    let (mut changes, hidden) = column_changes(res, actor, &sides);
    changes.extend(relation_changes(deltas));
    let mut dry = DryRun::new(op);
    dry.changes = changes;
    dry.changes_hidden = hidden;
    dry.blind = blind;
    if cell.is_labelled() && !blind {
        let shown: Vec<&Value> = dry.changes.iter().collect();
        dry.labels = changes_labels(rt, ctx, res, &shown).await?;
    }
    Ok(dry)
}

/// The relation titles of the values `changes` show (`before`, `after`, `add` and `remove`), in
/// one lookup for all of them: one query per relation field, whatever the number of changes.
pub(crate) async fn changes_labels(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    changes: &[&Value],
) -> BackroomResult<Labels> {
    let mut row = serde_json::Map::new();
    for change in changes {
        let Some(field) = change.get("field").and_then(Value::as_str) else {
            continue;
        };
        let mut values = Vec::new();
        for side in ["before", "after", "add", "remove"] {
            match change.get(side) {
                Some(Value::Array(keys)) => values.extend(keys.iter().cloned()),
                Some(Value::Null) | None => {}
                Some(value) => values.push(value.clone()),
            }
        }
        if let Value::Array(all) = row.entry(field.to_owned()).or_insert_with(|| Value::Array(Vec::new())) {
            all.extend(values);
        }
    }
    if row.is_empty() {
        return Ok(Labels::new());
    }
    crate::security::enforce::labels(rt, ctx, res, &[Value::Object(row)]).await
}

#[cfg(test)]
mod tests {
    use super::{Origins, RowSides, column_changes};
    use crate::context::{Actor, AdminContext};
    use crate::resource::{ListPage, ListQuery, Resource, ResourceStore, Row, StoreCapabilities};
    use crate::schema::{FieldDef, FieldType};
    use crate::{BackroomError, BoxFuture, FilterExpr};
    use serde_json::{Value, json};

    struct Store;

    impl ResourceStore for Store {
        fn capabilities(&self) -> StoreCapabilities {
            StoreCapabilities::default()
        }

        fn list<'a>(
            &'a self,
            _: &'a AdminContext,
            q: ListQuery,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
            Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, None)) })
        }

        fn get<'a>(
            &'a self,
            _: &'a AdminContext,
            _: String,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
            Box::pin(async { Ok(None) })
        }
    }

    struct Docs;

    impl Resource for Docs {
        type Store = Store;

        fn slug(&self) -> &'static str {
            "docs"
        }
        fn label(&self) -> &'static str {
            "Doc"
        }
        fn plural_label(&self) -> &'static str {
            "Docs"
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new(
                    "scan",
                    FieldType::File(crate::files::FileDef::new(crate::files::Accept::PDF)),
                )
                .nullable(),
            ]
        }
        fn store(&self) -> &Self::Store {
            &Store
        }
    }

    fn row(value: Value) -> Row {
        value.as_object().cloned().unwrap_or_default()
    }

    /// The changes of `scan` written from `before` to `after`, with the copies a read shows.
    fn changes(before: &Value, shown_before: &Value, after: &Row, shown_after: &Row) -> Vec<Value> {
        let res = crate::resource::erase(Docs);
        let actor = Actor::agent("agent:test");
        let origins = Origins::default();
        let sides = RowSides {
            before: Some(before),
            shown_before: Some(shown_before),
            write_data: after,
            shown_after,
            submitted: after,
            origins: &origins,
            blind: false,
        };
        column_changes(res.as_ref(), &actor, &sides).0
    }

    #[test]
    fn a_column_written_with_its_stored_value_drops_whatever_its_copies_show() {
        // The same stored key on both sides is no change, even where the shown copies differ (the
        // stored row's copy described, the written one not yet).
        let before = json!({ "id": 1, "scan": "backroom/docs/a.pdf" });
        let shown_before = json!({ "id": 1, "scan": { "name": "a.pdf", "type": "application/pdf", "size": 3 } });
        let after = row(json!({ "scan": "backroom/docs/a.pdf" }));
        assert_eq!(changes(&before, &shown_before, &after, &after), Vec::<Value>::new());
    }

    #[test]
    fn a_changed_file_shows_its_copies_never_a_stored_key() {
        let before = json!({ "id": 1, "scan": "backroom/docs/a.pdf" });
        let shown_before = json!({ "id": 1, "scan": { "name": "a.pdf", "type": "application/pdf", "size": 3 } });
        let after = row(json!({ "scan": "backroom/docs/b.pdf" }));
        let shown_after = row(json!({ "scan": { "name": "b.pdf", "type": "application/pdf", "size": 4 } }));
        assert_eq!(
            changes(&before, &shown_before, &after, &shown_after),
            vec![json!({
                "field": "scan",
                "before": { "name": "a.pdf", "type": "application/pdf", "size": 3 },
                "after": { "name": "b.pdf", "type": "application/pdf", "size": 4 },
            })]
        );
    }

    #[test]
    fn only_a_stored_key_is_projected_on_the_after_side() {
        let res = crate::resource::erase(Docs);
        let keyed = row(json!({ "scan": "backroom/docs/a.pdf" }));
        let uploaded = row(json!({ "scan": { "name": "a.pdf", "type": "application/pdf", "size": 3 } }));
        let cleared = row(json!({ "scan": null }));
        let empty = row(json!({ "scan": "" }));
        let stored = |row: &Row| crate::files::write::stored_keys(res.as_ref(), row);
        assert_eq!(stored(&keyed), vec!["scan".to_owned()]);
        assert!(stored(&uploaded).is_empty() && stored(&cleared).is_empty() && stored(&empty).is_empty());
    }
}
