//! Inline child rows (`f.inline_related`): the set a parent's form edits, read under the parent
//! and versioned per actor, and written inside the parent's locked write.
//!
//! The stages, inside the parent's attempt:
//! - after the parent's version check, [`InlineWrite::plan`]: the field's own gates, the body's
//!   shape, the locked set, the ids, the set version and omissions, the positions, which rows are
//!   unchanged, one authorization per child op, the changed rows' locked read and their write
//!   gates;
//! - while preparing the parent, before its `before_save`, [`InlineWrite::draft`]: each changed row
//!   through its own resource's stages up to its own `before_save`;
//! - after the parent's store write, [`InlineWrite::commit`]: deletes, then updates and creates in
//!   row order, each with its own record rules, `validate`, hooks, checks and audit row.

use std::sync::Arc;

use serde_json::json;

use super::delete::{LockedDelete, delete_locked};
use super::read::{TenancyCheck, finish_rows};
use super::write::{Kernel, LockedWrite, Prepared};
use super::*;
use crate::fields::{FieldError, PathReport, PathSegment};
use crate::model_resource::InlineDrafts;
use crate::relations::sql::KeyKind;
use crate::schema::InlineDef;
use crate::security::FilterValue;
use crate::wire::records::InlineRows;

/// The inline fields of `res`, with their declarations.
fn inline_fields(res: &dyn ErasedResource) -> impl Iterator<Item = (&FieldDef, &InlineDef)> {
    res.fields().iter().filter_map(|field| match &field.kind {
        FieldType::Inline(def) => Some((field, &**def)),
        _ => None,
    })
}

/// `fk = key`: the child rows of the parent `key`.
fn parent_filter(parent: &dyn ErasedResource, def: &InlineDef, key: &str) -> FilterExpr {
    let val = match KeyKind::of(parent) {
        KeyKind::Integer => key
            .parse::<i64>()
            .map_or_else(|_| FilterValue::Str(key.to_owned()), FilterValue::Int),
        KeyKind::Uuid | KeyKind::Text => FilterValue::Str(key.to_owned()),
    };
    FilterExpr::Eq {
        col: def.fk.clone(),
        val,
    }
}

/// The child's `List` scope for `ctx`'s actor; `None` when the actor can't list the child, so the
/// inline field is unknown to them.
async fn list_scope(child: &dyn ErasedResource, ctx: &AdminContext) -> BackroomResult<Option<Option<FilterExpr>>> {
    match authorize(child, ctx, Op::List).await {
        Ok(scope) => Ok(Some(scope)),
        Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A parent's child rows as one actor reaches them.
struct ChildSet {
    /// The rows the actor may list, in order: by position (nulls last), then key.
    rows: Vec<Value>,
    /// More rows than the field holds, or rows the actor can't list: the set isn't written inline.
    locked: bool,
}

/// The child rows under `filter` (one parent's) that `list_scope` lets the actor list: at most
/// `max_items + 1` candidate keys, then the rows themselves with the parent in the read's own
/// clause (locked, in key order, for a write), then a count of every row the parent has. A row
/// that moved to another parent after its key was picked doesn't come back.
async fn read_set(
    child: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &InlineDef,
    filter: &FilterExpr,
    list_scope: Option<FilterExpr>,
    lock: bool,
) -> BackroomResult<ChildSet> {
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    let scope = FilterExpr::and_opt(Some(filter.clone()), list_scope);
    let max = u64::from(def.max_items);
    let candidates = child
        .store()
        .list_keys(&live, ListQuery::default(), scope.clone(), max + 1)
        .await?;
    write_point!(InlineCandidates);
    let mut rows: Vec<Value> = child
        .store()
        .get_many(&live, &candidates, scope, lock)
        .await?
        .into_iter()
        .flatten()
        .collect();
    let physical = child.store().count(&live, Some(filter.clone())).await?;
    let locked = candidates.len() as u64 > max || physical > rows.len() as u64;
    sort_rows(child, def, &mut rows);
    rows.truncate(def.max_items as usize);
    Ok(ChildSet { rows, locked })
}

/// Orders child rows by their position (nulls last), then by key.
fn sort_rows(child: &dyn ErasedResource, def: &InlineDef, rows: &mut [Value]) {
    let key = child.id_field();
    let integer = KeyKind::of(child) == KeyKind::Integer;
    let position = |row: &Value| {
        def.order_by
            .as_ref()
            .and_then(|column| row.get(column))
            .and_then(Value::as_i64)
    };
    let key_of = |row: &Value| row.get(key).cloned().unwrap_or(Value::Null);
    rows.sort_by(|a, b| {
        let by_position = match (position(a), position(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        by_position.then_with(|| key_order(integer, &key_of(a), &key_of(b)))
    });
}

/// Where a sent row's `id` is among the stored rows.
#[derive(Debug, PartialEq)]
enum Located {
    /// No `id`: a new row.
    New,
    /// The stored row at this place.
    At(usize),
    /// The stored row at this place, already named by an earlier row.
    Duplicate(usize),
    /// None of the stored rows.
    Unknown,
}

/// Each sent id's place among the `stored` keys. Keys compare as the child's key kind reads them,
/// so `7` and `"7"` are one key, and so is a UUID in either case.
fn locate(kind: KeyKind, stored: &[&Value], sent: &[Option<&Value>]) -> Vec<Located> {
    let stored: Vec<Option<String>> = stored.iter().map(|key| crate::tenancy::typed_key(kind, key)).collect();
    let mut seen = vec![false; stored.len()];
    sent.iter()
        .map(|id| {
            let Some(id) = id else {
                return Located::New;
            };
            let typed = crate::tenancy::typed_key(kind, id);
            match typed.and_then(|typed| stored.iter().position(|key| key.as_ref() == Some(&typed))) {
                None => Located::Unknown,
                Some(at) if seen[at] => Located::Duplicate(at),
                Some(at) => {
                    seen[at] = true;
                    Located::At(at)
                }
            }
        })
        .collect()
}

/// Two keys in key order: as numbers for an integer key, else as text.
fn key_order(integer: bool, a: &Value, b: &Value) -> std::cmp::Ordering {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if integer {
        let number = |value: &Value| text(value).parse::<i64>().ok();
        number(a).cmp(&number(b))
    } else {
        text(a).cmp(&text(b))
    }
}

/// The set's version for `actor`: a hash of each row's typed key and its version as `actor` reads
/// it, in the set's order. It moves when a row the actor reads is added, removed, reordered or
/// changes a value the actor reads, and depends on nothing else.
fn set_version(child: &dyn ErasedResource, actor: &Actor, rows: &[Value]) -> String {
    let kind = KeyKind::of(child);
    let key = child.id_field();
    let entries: Vec<Value> = rows
        .iter()
        .map(|row| {
            let typed = crate::tenancy::typed_key(kind, row.get(key).unwrap_or(&Value::Null)).unwrap_or_default();
            json!([typed, version(child, actor, row)])
        })
        .collect();
    let mut hash = crate::schema::canonical::canonical_hash(&Value::Array(entries));
    hash.truncate(32);
    hash
}

// --- Reads ----------------------------------------------------------------------------------------

/// The inline rows of the parent `row` of `res`, by inline field the actor reads (`names`: only
/// those): the rows the actor may list, projected by the child's read gates and trimmed to the
/// field's columns, the key and the position; their labels; the set version; whether it's locked.
pub(crate) async fn inline_replies(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    row: &Value,
    names: Option<&[String]>,
) -> BackroomResult<std::collections::BTreeMap<String, InlineRows>> {
    let through = ctx.through_inline(res.slug());
    let ctx = &through;
    let trashed = crate::lifecycle::is_trashed(res, row);
    let mut replies = std::collections::BTreeMap::new();
    for (field, def) in inline_fields(res) {
        if names.is_some_and(|names| !names.contains(&field.name)) || !can_read_field(&ctx.actor, field) {
            continue;
        }
        let Some(child) = rt.resource(&def.child) else {
            continue;
        };
        let child = child.as_ref();
        let Some(scope) = list_scope(child, ctx).await? else {
            continue;
        };
        let filter = parent_filter(res, def, &record_id(res, row));
        let mut set = read_set(child, ctx, def, &filter, scope, false).await?;
        crate::tenancy::LinkGuard::new(rt, ctx, child)
            .hide(ctx, &mut set.rows)
            .await?;
        let version = set_version(child, &ctx.actor, &set.rows);
        let mut keep: Vec<String> = def.fields.clone();
        keep.push(child.id_field().to_owned());
        keep.extend(def.order_by.clone());
        let rows = finish_rows(rt, child, ctx, set.rows, Some(&keep), TenancyCheck::Done, None).await?;
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|row| match row {
                Value::Object(mut object) => {
                    object.retain(|name, _| keep.contains(name));
                    Value::Object(object)
                }
                other => other,
            })
            .collect();
        let labels = labels(rt, ctx, child, &rows).await?;
        let rows = rows
            .into_iter()
            .filter_map(|row| match row {
                Value::Object(object) => Some(object),
                _ => None,
            })
            .collect();
        replies.insert(
            field.name.clone(),
            InlineRows {
                rows,
                version,
                labels,
                // A trashed parent takes no write, its rows included.
                locked: set.locked || trashed,
            },
        );
    }
    Ok(replies)
}

// --- The write ------------------------------------------------------------------------------------

/// One inline field's value in a write's body, taken out before the column checks.
pub(crate) struct InlineBody {
    field: String,
    value: Value,
}

/// Takes every inline field's key out of `body`, as `split_body` takes the many fields'.
pub(crate) fn split_inline(res: &dyn ErasedResource, body: &mut Row) -> Vec<InlineBody> {
    let names: Vec<String> = body
        .keys()
        .filter(|name| {
            res.field(name)
                .is_some_and(|field| matches!(field.kind, FieldType::Inline(_)))
        })
        .cloned()
        .collect();
    names
        .into_iter()
        .filter_map(|field| body.remove(&field).map(|value| InlineBody { field, value }))
        .collect()
}

/// What happens to one row of the body.
enum Change {
    /// A stored row the write leaves as it is: nothing runs for it.
    Unchanged,
    /// A stored row the write updates (its canonical key).
    Kept(String),
    /// A row the write creates.
    New,
}

/// One row of the body, planned.
struct RowWrite {
    /// Its index in the body's `rows`.
    index: usize,
    change: Change,
    /// The stored row (a stored row's).
    before: Option<Value>,
    /// The columns the actor sent that change (all of a new row's), checked.
    submitted: Row,
    visible: Option<Value>,
    /// The position the plan gives it, when it gets a new one.
    position: Option<i64>,
    /// Its checks up to its own `before_save`.
    prepared: Option<Prepared>,
}

/// One inline field's part of a write.
struct FieldWrite<'a> {
    /// The write's context, reaching the child through this field.
    ctx: AdminContext,
    field: &'a FieldDef,
    def: &'a InlineDef,
    child: &'a dyn ErasedResource,
    store: &'a dyn crate::resource::AtomicStore,
    /// The child's write gates, from the ops authorized for this write.
    gates: WriteGates,
    rows: Vec<RowWrite>,
    /// The stored rows the body leaves out, in key order (canonical keys).
    deletes: Vec<String>,
    /// The parent's key (`None` on a create, until the parent is written).
    parent_key: Option<Value>,
    create_scope: Option<FilterExpr>,
    update_scope: Option<FilterExpr>,
    delete_scope: Option<FilterExpr>,
    /// A dry run whose deletes the delegated actor's mode would hold.
    held: bool,
}

/// The inline child rows of one write, by field.
pub(crate) struct InlineWrite<'a> {
    fields: Vec<FieldWrite<'a>>,
    drafts: Option<Arc<InlineDrafts>>,
}

/// A `422` on the inline field `name` alone.
fn field_invalid(name: &str, message: Text) -> BackroomError {
    BackroomError::Validation {
        message: invalid_message(),
        fields: [(name.to_owned(), vec![message])].into(),
    }
}

/// A `422` with `paths` inside the inline field `name`, which carries one summary message.
fn path_invalid(name: &str, paths: Vec<FieldError>) -> BackroomError {
    let summary = problems_summary(paths.len());
    invalid_with_paths(invalid_message(), [(name.to_owned(), vec![summary])].into(), paths)
}

/// A path to row `index`, then `rest`.
fn row_path(index: usize, rest: impl IntoIterator<Item = PathSegment>) -> Vec<PathSegment> {
    let index = u32::try_from(index).unwrap_or(u32::MAX);
    std::iter::once(PathSegment::Index(index)).chain(rest).collect()
}

/// A `403` naming the inline field `name`, with `message`.
fn field_forbidden(name: &str, message: Text) -> BackroomError {
    BackroomError::ForbiddenFields {
        message,
        fields: [(name.to_owned(), vec![msg!("refusal.field")])].into(),
    }
}

/// The body's value of one inline field, in shape.
struct Shaped {
    version: Option<String>,
    /// Each row's `id` (absent or `null`: a new row) and its other keys.
    rows: Vec<(Option<Value>, Row)>,
}

/// I2: `{ rows: [..], version? }` (no `version` on create), at most `max_items` rows, each an
/// object whose keys are `id` and the field's columns.
fn shape(name: &str, def: &InlineDef, value: &Value, creating: bool) -> BackroomResult<Shaped> {
    let wrong = || field_invalid(name, msg!("inline.shape"));
    let Some(object) = value.as_object() else {
        return Err(wrong());
    };
    if object.keys().any(|key| key != "rows" && key != "version") || (creating && object.contains_key("version")) {
        return Err(wrong());
    }
    let version = match object.get("version") {
        None => None,
        Some(Value::String(version)) => Some(version.clone()),
        Some(_) => return Err(wrong()),
    };
    let Some(Value::Array(rows)) = object.get("rows") else {
        return Err(wrong());
    };
    if rows.len() > def.max_items as usize {
        return Err(field_invalid(
            name,
            msg!("rule.shape.too_many_items", count = def.max_items),
        ));
    }
    let mut paths = Vec::new();
    let mut shaped = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let Some(row) = row.as_object() else {
            paths.push(FieldError::new(name, row_path(index, []), msg!("inline.row_shape")));
            continue;
        };
        let mut columns = row.clone();
        let id = columns.remove("id").filter(|id| !id.is_null());
        for key in columns.keys().filter(|key| !def.fields.contains(key)) {
            paths.push(FieldError::new(
                name,
                row_path(index, [PathSegment::Key(key.clone())]),
                msg!("rule.unknown_field"),
            ));
        }
        shaped.push((id, columns));
    }
    if !paths.is_empty() {
        return Err(path_invalid(name, paths));
    }
    Ok(Shaped { version, rows: shaped })
}

/// The only shared part of a proposed set and a replacement. No positions,
/// authorization of changes, hooks or audit work happen in this reader.
struct InlineSetReader<'a, 'c> {
    rt: &'a PanelRuntime,
    ctx: &'c AdminContext,
    res: &'a dyn ErasedResource,
    lock: bool,
}
struct InlineSelection<'a> {
    field: &'a FieldDef,
    def: &'a InlineDef,
    child: &'a dyn ErasedResource,
    store: &'a dyn crate::resource::AtomicStore,
    through: AdminContext,
    shaped: Shaped,
    visible: Vec<Value>,
    set: ChildSet,
    selected: Vec<Option<usize>>,
    omitted: Vec<usize>,
    version: String,
    parent_key: Option<Value>,
    filter: Option<FilterExpr>,
}

impl<'a> InlineSetReader<'a, '_> {
    async fn read(
        self,
        name: &str,
        body: Option<&Value>,
        before: Option<&Value>,
        readable: bool,
    ) -> BackroomResult<InlineSelection<'a>> {
        let Self { rt, ctx, res, lock } = self;
        let actor = &ctx.actor;

        let unknown = || field_invalid(name, msg!("rule.unknown_field"));
        let Some(field) = res.field(name) else {
            return Err(unknown());
        };
        let FieldType::Inline(def) = &field.kind else {
            return Err(unknown());
        };
        // I1: the field's own gates; a child the actor can't list makes the field unknown.
        if !can_read_field(actor, field) {
            return Err(unknown());
        }
        let child = rt.resource(&def.child).map(AsRef::as_ref).ok_or_else(unknown)?;
        let through = ctx.through_inline(res.slug());
        let Some(list) = list_scope(child, &through).await? else {
            return Err(unknown());
        };
        let creating = before.is_none();
        let op = if creating { WriteOp::Create } else { WriteOp::Update };
        if body.is_some() && !can_write_field_on(actor, field, op) {
            return Err(forbidden_fields(res, [name.to_owned()]));
        }
        let store = child.atomic_store().ok_or_else(|| {
            BackroomError::Internal(format!("the inline child `{}` has no atomic store", child.slug()))
        })?;
        // I2: the shape.
        let shaped = body.map(|v| shape(name, def, v, creating)).transpose()?;
        // A whole-set replacement would otherwise confirm membership, even with no ids sent.
        if body.is_some() && !creating && !readable {
            return Err(forbidden_fields(res, [name.to_owned()]));
        }
        // I3: the set, locked under the parent's lock (a create has none).
        let parent_key = before.and_then(|before| before.get(res.id_field()).cloned());
        let filter = before.map(|before| parent_filter(res, def, &record_id(res, before)));
        let set = match &filter {
            Some(filter) => read_set(child, &through, def, filter, list, lock).await?,
            None => ChildSet {
                rows: Vec::new(),
                locked: false,
            },
        };
        let mut visible = set.rows.clone();
        let Some(shaped) = shaped else {
            crate::tenancy::LinkGuard::new(rt, &through, child)
                .hide(&through, &mut visible)
                .await?;
            let selected = (0..set.rows.len()).map(Some).collect();
            let version = set_version(child, actor, &visible);
            let shaped = Shaped {
                version: None,
                rows: vec![(None, Row::new()); set.rows.len()],
            };
            return Ok(InlineSelection {
                field,
                def,
                child,
                store,
                through,
                shaped,
                visible,
                set,
                selected,
                omitted: Vec::new(),
                version,
                parent_key,
                filter,
            });
        };
        // I5 (first): a locked set takes no inline write at all.
        let reads = |name: &str| child.field(name).is_some_and(|field| can_read_field(actor, field));
        if set.locked || (!creating && !reads(child.id_field())) {
            return Err(forbidden_fields(res, [name.to_owned()]));
        }
        // I4: each id is one of the locked rows, once.
        let stored: Vec<&Value> = set
            .rows
            .iter()
            .map(|row| row.get(child.id_field()).unwrap_or(&Value::Null))
            .collect();
        let sent: Vec<Option<&Value>> = shaped.rows.iter().map(|(id, _)| id.as_ref()).collect();
        let mut selected: Vec<Option<usize>> = Vec::with_capacity(sent.len());
        let mut paths = Vec::new();
        for (index, found) in locate(KeyKind::of(child), &stored, &sent).into_iter().enumerate() {
            let id_path = || row_path(index, [PathSegment::Key("id".to_owned())]);
            selected.push(match found {
                Located::New => None,
                Located::At(at) => Some(at),
                Located::Duplicate(at) => {
                    paths.push(FieldError::new(name, id_path(), msg!("inline.duplicate_row")));
                    Some(at)
                }
                Located::Unknown => {
                    paths.push(FieldError::new(name, id_path(), msg!("inline.unknown_row")));
                    None
                }
            });
        }
        if !paths.is_empty() {
            return Err(path_invalid(name, paths));
        }
        // A visible id can still be unknown, even when the actor cannot read rank.
        // Refuse before any comparison or position error can depend on hidden ordering.
        if !creating && def.order_by.as_deref().is_some_and(|column| !reads(column)) {
            return Err(forbidden_fields(res, [name.to_owned()]));
        }
        // I5: the set version, and no omission without it.

        crate::tenancy::LinkGuard::new(rt, &through, child)
            .hide(&through, &mut visible)
            .await?;
        let current = set_version(child, actor, &visible);
        if shaped.version.as_ref().is_some_and(|version| *version != current) {
            return Err(BackroomError::RecordChanged);
        }
        let omitted: Vec<usize> = (0..set.rows.len())
            .filter(|at| !selected.contains(&Some(*at)))
            .collect();
        if !omitted.is_empty() && shaped.version.is_none() {
            return Err(BackroomError::RecordChanged);
        }
        Ok(InlineSelection {
            field,
            def,
            child,
            store,
            through,
            shaped,
            visible,
            set,
            selected,
            omitted,
            version: current,
            parent_key,
            filter,
        })
    }
}

pub(super) async fn evaluate_rows(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    name: &str,
    body: Option<&Value>,
    before: Option<&Value>,
) -> BackroomResult<Option<Vec<Row>>> {
    let InlineSelection {
        child,
        def,
        through,
        shaped,
        visible,
        set,
        selected,
        omitted,
        filter,
        version: _projected_version,
        ..
    } = InlineSetReader {
        rt,
        ctx,
        res,
        lock: false,
    }
    .read(name, body, before, true)
    .await?;
    if set.locked {
        return Ok(None);
    }
    let ctx = &through.with_trashed(crate::context::Trashed::Without);
    let mut rows = Vec::new();
    let mut updates = Vec::new();
    let mut creates = false;
    for (index, ((_, mut columns), at)) in shaped.rows.into_iter().zip(selected).enumerate() {
        let mut row = at.and_then(|i| visible[i].as_object()).cloned().unwrap_or_default();
        let op = if let Some(i) = at {
            columns.retain(|n, v| {
                child.field(n).is_none_or(|f| {
                    !can_read_field(&ctx.actor, f)
                        || visible[i].get(n) != set.rows[i].get(n)
                        || stored_form(f, Some(v)) != stored_form(f, row.get(n))
                })
            });
            if !columns.is_empty() {
                updates.push(record_id(child, &set.rows[i]));
            }
            WriteOp::Update
        } else {
            creates = true;
            row = super::evaluate::defaults(child, ctx);
            WriteOp::Create
        };
        for (n, mut value) in columns {
            let field = child
                .field(&n)
                .ok_or_else(|| field_invalid(name, msg!("rule.unknown_field")))?;
            if !can_write_field_on(&ctx.actor, field, op) {
                return Err(forbidden_fields(res, [name.to_owned()]));
            }
            super::evaluate::scalar(field, op, &mut value).map_err(|message| {
                path_invalid(
                    name,
                    vec![FieldError::new(
                        name,
                        row_path(index, [PathSegment::Key(n.clone())]),
                        message,
                    )],
                )
            })?;
            row.insert(n, value);
        }
        rows.push(row);
    }
    let caps = child.store().capabilities();
    if creates {
        let mut given = vec![def.fk.as_str()];
        given.extend(def.order_by.as_deref());
        if !caps.create || !can_create_with_fields_given(child, &ctx.actor, &given) {
            return Err(BackroomError::forbidden());
        }
        draft_create(child, ctx).await?;
    }
    let deletes = omitted
        .iter()
        .map(|&i| record_id(child, &set.rows[i]))
        .collect::<Vec<_>>();
    for (ids, op, allowed) in [(updates, Op::Update, caps.update), (deletes, Op::Delete, caps.delete)] {
        if ids.is_empty() {
            continue;
        }
        if !allowed {
            return Err(BackroomError::forbidden());
        }
        let mut scope = filter.clone();
        if op == Op::Update {
            scope = FilterExpr::and_opt(scope, authorize(child, ctx, Op::Get).await?);
        }
        scope = FilterExpr::and_opt(scope, authorize(child, ctx, op).await?);
        let found = child.store().get_many(ctx, &ids, scope, false).await?;
        if found.len() != ids.len() || found.iter().any(Option::is_none) {
            return Err(BackroomError::forbidden());
        }
    }
    Ok(Some(rows))
}

impl<'a> InlineWrite<'a> {
    /// I1–I6 up to the drafts, for each inline field of the body, under the parent's lock (`before`
    /// is the parent's locked row, `None` on create). Every error is the write's answer.
    pub(super) async fn plan<S: Send>(
        w: &LockedWrite<'a, S>,
        bodies: &[InlineBody],
        before: Option<&Value>,
        readable: bool,
    ) -> BackroomResult<Self> {
        let mut fields = Vec::with_capacity(bodies.len());
        for body in bodies {
            fields.push(FieldWrite::plan(w, body, before, readable).await?);
        }
        Ok(Self { fields, drafts: None })
    }

    /// The child rows the plan writes: each one it creates or changes, and each one it deletes.
    pub(super) fn touched(&self) -> u64 {
        self.fields
            .iter()
            .map(|field| {
                let changed = field
                    .rows
                    .iter()
                    .filter(|row| !matches!(row.change, Change::Unchanged))
                    .count();
                (changed + field.deletes.len()) as u64
            })
            .sum()
    }

    /// The drafts the parent's hooks see, once [`draft`](Self::draft) ran.
    pub(super) fn drafts(&self) -> Option<Arc<InlineDrafts>> {
        self.drafts.clone()
    }

    /// I6: each changed row through its own resource's stages up to its own `before_save`, with the
    /// kernel's values (the parent's key, its tenant from `parent` (the parent's effective row) and
    /// the planned position); then the drafts.
    pub(super) async fn draft<S: Send>(&mut self, w: &LockedWrite<'_, S>, parent: &Row) -> BackroomResult<()> {
        let mut drafts = InlineDrafts::default();
        for field in &mut self.fields {
            field.draft(w, parent).await?;
            let rows = field
                .rows
                .iter()
                .map(|row| {
                    let stored = row.before.as_ref().and_then(Value::as_object).cloned();
                    let effective = match &row.prepared {
                        Some(prepared) => prepared.effective.clone(),
                        None => stored.clone().unwrap_or_default(),
                    };
                    (effective, stored)
                })
                .collect();
            drafts.push(
                &field.field.name,
                field.def.model.map(|model| model.id),
                rows,
                field.deletes.len(),
            );
        }
        self.drafts = Some(Arc::new(drafts));
        Ok(())
    }

    /// I7, after the parent's store write (`parent` is the written row): each field's deletes, then
    /// its updates and creates in row order.
    pub(super) async fn commit<S: Send>(&mut self, w: &LockedWrite<'_, S>, parent: &Value) -> BackroomResult<()> {
        for field in &mut self.fields {
            field.commit(w, parent).await?;
        }
        Ok(())
    }

    /// A dry run's answer gains `{ field, create, update, delete, rows }` per inline field (and
    /// its `labels` when `cell` asks for them and the answer isn't blind), and the mode's refusal
    /// of a delete it would hold.
    pub(super) async fn dry_answer(&self, rt: &PanelRuntime, cell: &DryCell, dry: &mut DryRun) -> BackroomResult<()> {
        let labelled = cell.is_labelled() && !dry.blind;
        for field in &self.fields {
            let answer = field.dry_answer(rt, labelled, cell.is_shown()).await?;
            dry.changes.push(answer);
            if field.held && dry.refused.is_none() {
                dry.refused = Some("confirmation_unsupported");
                dry.refusal_message = Some(msg!("refusal.confirmation_unsupported"));
            }
        }
        Ok(())
    }
}

impl<'a> FieldWrite<'a> {
    /// This field's dry answer: its counts, and each created, updated and deleted row with the
    /// changes a read of it would show (the child's read gates, its stored rows and their new values
    /// projected together, so another tenant's link keys hide for all rows in one query per linked
    /// field) and how many written fields the actor can't read.
    async fn dry_answer(&self, rt: &PanelRuntime, labelled: bool, shown: bool) -> BackroomResult<Value> {
        use crate::security::dry_run::{RowSides, column_changes, shown_rows};
        let ctx = &self.ctx;
        let child = self.child;
        let planned: Vec<(&RowWrite, &Prepared)> = self
            .rows
            .iter()
            .filter(|row| !matches!(row.change, Change::Unchanged))
            .filter_map(|row| row.prepared.as_ref().map(|prepared| (row, prepared)))
            .collect();
        let befores: Vec<&Value> = planned.iter().filter_map(|(row, _)| row.before.as_ref()).collect();
        let afters: Vec<&Row> = planned.iter().map(|(_, prepared)| &prepared.write_data).collect();
        let (shown_befores, shown_afters) = shown_rows(rt, ctx, child, (&befores, &afters), shown).await?;
        let mut shown_befores = shown_befores.into_iter();
        let fk_readable = child
            .field(&self.def.fk)
            .is_some_and(|field| crate::security::can_read_field(&ctx.actor, field));
        let mut rows = Vec::with_capacity(planned.len() + self.deletes.len());
        let mut counts = (0, 0);
        for ((row, prepared), shown_after) in planned.iter().zip(&shown_afters) {
            let shown_before = row.before.as_ref().and_then(|_| shown_befores.next());
            let sides = RowSides {
                before: row.before.as_ref(),
                shown_before: shown_before.as_ref(),
                write_data: &prepared.write_data,
                shown_after,
                submitted: &row.submitted,
                origins: &prepared.origins,
                blind: false,
            };
            let (mut changes, mut hidden) = column_changes(child, &ctx.actor, &sides);
            let mut entry = serde_json::Map::new();
            match &row.change {
                Change::Kept(id) => {
                    counts.1 += 1;
                    entry.insert("change".to_owned(), json!("update"));
                    entry.insert("index".to_owned(), json!(row.index));
                    entry.insert("id".to_owned(), json!(id));
                }
                _ => {
                    counts.0 += 1;
                    entry.insert("change".to_owned(), json!("create"));
                    entry.insert("index".to_owned(), json!(row.index));
                    // A new parent's key is known only once the parent is written: the server
                    // sets it, with a value the preview can't show yet.
                    if self.parent_key.is_none() && !prepared.write_data.contains_key(&self.def.fk) {
                        if fk_readable {
                            changes.push(json!({ "field": self.def.fk, "after": null, "origin": "server" }));
                        } else {
                            hidden += 1;
                        }
                    }
                }
            }
            entry.insert("changes".to_owned(), Value::Array(changes));
            entry.insert("changes_hidden".to_owned(), json!(hidden));
            rows.push(Value::Object(entry));
        }
        for id in &self.deletes {
            rows.push(json!({ "change": "delete", "id": id }));
        }
        let mut answer = json!({
            "field": self.field.name,
            "create": counts.0,
            "update": counts.1,
            "delete": self.deletes.len(),
        });
        if labelled {
            let shown: Vec<&Value> = rows
                .iter()
                .filter_map(|row| row.get("changes").and_then(Value::as_array))
                .flatten()
                .collect();
            let labels = crate::security::dry_run::changes_labels(rt, ctx, child, &shown).await?;
            if !labels.is_empty() {
                answer["labels"] = json!(labels);
            }
        }
        answer["rows"] = Value::Array(rows);
        Ok(answer)
    }

    /// I1–I6 for one inline field, up to the drafts.
    #[expect(clippy::too_many_lines, reason = "the inline stages in order, each short")]
    async fn plan<S: Send>(
        w: &LockedWrite<'a, S>,
        body: &InlineBody,
        before: Option<&Value>,
        readable: bool,
    ) -> BackroomResult<Self> {
        let name = body.field.as_str();
        let actor = &w.ctx.actor;
        let InlineSelection {
            field,
            def,
            child,
            store,
            through,
            shaped,
            visible,
            set,
            selected,
            omitted,
            parent_key,
            filter,
            ..
        } = InlineSetReader {
            rt: w.rt,
            ctx: w.ctx,
            res: w.res,
            lock: w.dry.is_none(),
        }
        .read(name, Some(&body.value), before, readable)
        .await?;
        // I6: the positions, and the reorder gate on the rows' relative order.
        let order_field = def.order_by.as_deref().and_then(|column| child.field(column));
        let mut positions: Vec<Option<i64>> = vec![None; shaped.rows.len()];
        let mut reorder_refused = None;
        if let (Some(order_field), Some(column)) = (order_field, &def.order_by) {
            let desired: Vec<crate::positions::Slot<usize>> = selected
                .iter()
                .enumerate()
                .map(|(index, at)| match at {
                    Some(at) => crate::positions::Slot::Kept(*at, set.rows[*at].get(column).and_then(Value::as_i64)),
                    None => crate::positions::Slot::New(index),
                })
                .collect();
            let range = order_field.int_range.unwrap_or((i64::MIN, i64::MAX));
            let planned = crate::positions::plan(&desired, 1, range)
                .ok_or_else(|| field_invalid(name, msg!("inline.no_room")))?;
            for (index, position) in planned {
                positions[index] = Some(position);
            }
            let mut last: Option<usize> = None;
            let mut new_seen = false;
            let mut reordered = false;
            for at in &selected {
                match at {
                    Some(at) => {
                        reordered |= new_seen || last.is_some_and(|last| *at < last);
                        last = Some(*at);
                    }
                    None => new_seen = true,
                }
            }
            if reordered && !can_write_field_on(actor, order_field, WriteOp::Update) {
                let message = msg!("refusal.inline_reorder", field = crate::i18n::app(&field.label));
                reorder_refused = Some(field_forbidden(name, message));
            }
        }
        // I6: what changes; an unchanged row runs nothing.
        let mut rows = Vec::with_capacity(shaped.rows.len());
        for (index, ((_, columns), at)) in shaped.rows.into_iter().zip(&selected).enumerate() {
            let position = positions[index];
            let Some(at) = at else {
                rows.push(RowWrite {
                    index,
                    change: Change::New,
                    before: None,
                    visible: None,
                    submitted: columns,
                    position,
                    prepared: None,
                });
                continue;
            };
            let stored_row = &set.rows[*at];
            // A column counts as unchanged only when the actor reads it (as an import's row).
            let same = |column: &str, value: &Value| {
                child.field(column).is_some_and(|field| {
                    can_read_field(actor, field)
                        && visible[*at].get(column) == stored_row.get(column)
                        && stored_form(field, Some(value)) == stored_form(field, stored_row.get(column))
                })
            };

            let changed: Row = columns
                .into_iter()
                .filter(|(column, value)| !same(column, value))
                .collect();
            let change = if changed.is_empty() && position.is_none() {
                Change::Unchanged
            } else {
                Change::Kept(record_id(child, stored_row))
            };
            rows.push(RowWrite {
                index,
                change,
                before: Some(stored_row.clone()),
                visible: Some(visible[*at].clone()),
                submitted: changed,
                position,
                prepared: None,
            });
        }
        let mut deletes: Vec<&Value> = omitted.iter().map(|at| &set.rows[*at]).collect();
        let integer = KeyKind::of(child) == KeyKind::Integer;
        deletes.sort_by(|a, b| {
            key_order(
                integer,
                a.get(child.id_field()).unwrap_or(&Value::Null),
                b.get(child.id_field()).unwrap_or(&Value::Null),
            )
        });
        let deletes: Vec<String> = deletes.into_iter().map(|row| record_id(child, row)).collect();
        let mut planned = Self {
            ctx: through,
            field,
            def,
            child,
            store,
            gates: WriteGates::new(false, false),
            rows,
            deletes,
            parent_key,
            create_scope: None,
            update_scope: None,
            delete_scope: None,
            held: false,
        };
        // A refused reorder leaves the child's denied row, as its other refused ops do.
        if let Some(refusal) = reorder_refused {
            return Err(planned.fail(w, "resource.updated", None, None, refusal, false));
        }
        planned.authorize(w, filter.as_ref()).await?;
        Ok(planned)
    }

    /// I6: one authorization per child op the body needs, the changed stored rows' one locked
    /// read under the update and get scopes and the parent, and each changed row's write gates.
    async fn authorize<S: Send>(&mut self, w: &LockedWrite<'_, S>, filter: Option<&FilterExpr>) -> BackroomResult<()> {
        let through = self.ctx.clone();
        let (rt, ctx, child) = (w.rt, &through, self.child);
        let actor = &ctx.actor;
        let capabilities = child.store().capabilities();
        let creates = self.rows.iter().any(|row| matches!(row.change, Change::New));
        let kept: Vec<String> = self
            .rows
            .iter()
            .filter_map(|row| match &row.change {
                Change::Kept(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        if creates {
            if !capabilities.create {
                return Err(BackroomError::Unsupported("create"));
            }
            self.create_scope = authorize(child, ctx, Op::Create)
                .await
                .map_err(|error| self.fail(w, "resource.created", None, None, error, true))?;
            let mut given = vec![self.def.fk.as_str()];
            given.extend(self.def.order_by.as_deref());
            if !can_create_with_fields_given(child, actor, &given) {
                let refusal = BackroomError::Forbidden(msg!("refusal.create_needs_fields"));
                return Err(self.fail(w, "resource.created", None, None, refusal, true));
            }
        }
        if !kept.is_empty() {
            if !capabilities.update {
                return Err(BackroomError::Unsupported("update"));
            }
            self.update_scope = authorize(child, ctx, Op::Update)
                .await
                .map_err(|error| self.fail(w, "resource.updated", None, None, error, true))?;
            // A changed row must be one the actor may also open (and under this parent).
            let get = authorize(child, ctx, Op::Get)
                .await
                .map_err(|error| self.fail(w, "resource.updated", None, None, error, true))?;
            let scope = FilterExpr::and_opt(FilterExpr::and_opt(self.update_scope.clone(), get), filter.cloned());
            let live = ctx.with_trashed(crate::context::Trashed::Without);
            let found = child.store().get_many(&live, &kept, scope, w.dry.is_none()).await?;
            let mut found = found.into_iter();
            for at in 0..self.rows.len() {
                let Change::Kept(id) = &self.rows[at].change else {
                    continue;
                };
                match found.next().flatten() {
                    Some(fresh) => self.rows[at].before = Some(fresh),
                    None => {
                        let label = crate::i18n::app(&self.field.label);
                        let refusal = BackroomError::Forbidden(msg!("refusal.change_field", field = label));
                        return Err(self.fail(w, "resource.updated", Some(id), None, refusal, true));
                    }
                }
            }
        }
        if !self.deletes.is_empty() {
            if !capabilities.delete {
                return Err(BackroomError::Unsupported("delete"));
            }
            self.delete_scope = authorize(child, ctx, Op::Delete)
                .await
                .map_err(|error| self.fail(w, "resource.deleted", None, None, error, true))?;
            // Each omitted row must be in the delete scope, checked here so a dry run says so too.
            if self.delete_scope.is_some() {
                let scope = FilterExpr::and_opt(self.delete_scope.clone(), filter.cloned());
                let live = ctx.with_trashed(crate::context::Trashed::Without);
                let found = child
                    .store()
                    .get_many(&live, &self.deletes, scope, w.dry.is_none())
                    .await?;
                if let Some((id, _)) = self.deletes.iter().zip(&found).find(|(_, row)| row.is_none()) {
                    let label = crate::i18n::app(&self.field.label);
                    let refusal = BackroomError::Forbidden(msg!("refusal.change_field", field = label));
                    return Err(self.fail(w, "resource.deleted", Some(id), None, refusal, true));
                }
            }
            // A delete the delegated actor's mode holds for its owner can't wait inside this write.
            if crate::approvals::delete_confirmer(child, actor).is_some() {
                if w.dry.is_some() {
                    self.held = true;
                } else {
                    let refusal = BackroomError::Forbidden(msg!("refusal.confirmation_unsupported"));
                    return Err(self.fail(w, "resource.deleted", None, None, refusal, true));
                }
            }
        }
        self.gates = WriteGates::new(creates, !kept.is_empty());
        // Each changed row's keys through the child's write gates (their own answers, unprojected).
        let gates = self.gates;
        for at in 0..self.rows.len() {
            let row = &self.rows[at];
            let (op, event, id) = match &row.change {
                Change::Unchanged => continue,
                Change::Kept(id) => (WriteOp::Update, "resource.updated", Some(id.clone())),
                Change::New => (WriteOp::Create, "resource.created", None),
            };
            let index = row.index;
            let sent = std::mem::take(&mut self.rows[at].submitted);
            match check_writes(rt, child, ctx, &gates, op, sent).await {
                Ok(checked) => self.rows[at].submitted = checked,
                Err(error) => return Err(self.fail(w, event, id.as_deref(), Some(index), error, false)),
            }
        }
        Ok(())
    }

    /// I6: each changed row's stages up to its own `before_save` (a dry run on an update also
    /// runs its record rules, now that its parent is known).
    async fn draft<S: Send>(&mut self, w: &LockedWrite<'_, S>, parent: &Row) -> BackroomResult<()> {
        let tenant = match (
            w.res.declared_tenancy().column(),
            self.child.declared_tenancy().column(),
        ) {
            (Some(parent_column), Some(column)) => parent
                .get(parent_column)
                .filter(|value| !value.is_null())
                .map(|value| (column.to_owned(), value.clone())),
            _ => None,
        };
        for at in 0..self.rows.len() {
            let row = &self.rows[at];
            let (id, event) = match &row.change {
                Change::Unchanged => continue,
                Change::Kept(id) => (Some(id.clone()), "resource.updated"),
                Change::New => (None, "resource.created"),
            };
            let mut kernel = Kernel::default();
            if let (Some(position), Some(column)) = (row.position, &self.def.order_by) {
                kernel.values.insert(column.clone(), json!(position));
            }
            if id.is_some() {
                let stored = row.before.as_ref().and_then(|before| before.get(&self.def.fk));
                kernel
                    .held
                    .insert(self.def.fk.clone(), stored.cloned().unwrap_or(Value::Null));
            } else {
                match &self.parent_key {
                    Some(key) => {
                        kernel.values.insert(self.def.fk.clone(), key.clone());
                    }
                    None => kernel.pending.push(self.def.fk.clone()),
                }
                if let Some((column, value)) = &tenant {
                    kernel.values.insert(column.clone(), value.clone());
                }
            }
            let index = row.index;
            let child_write = self.child_write(w, id.as_deref());
            // A child's own stages can't reach another inline write, but the compiler can't see
            // that through the shared `prepare`.
            let prepared =
                Box::pin(child_write.prepare(&row.submitted, row.before.as_ref(), row.visible.clone(), &kernel, None))
                    .await
                    .map_err(|error| self.fail(w, event, id.as_deref(), Some(index), error, true))?;
            if w.dry.is_some() && self.parent_key.is_some() {
                let op = if id.is_some() { WriteOp::Update } else { WriteOp::Create };
                let rows = WriteRows::plain(op, &row.submitted, &prepared.effective, row.before.as_ref());
                record_rules(self.child, &self.ctx, &rows, id.as_deref(), prepared.readable.as_ref())
                    .await
                    .map_err(|error| self.fail(w, event, id.as_deref(), Some(index), error, true))?;
            }
            self.rows[at].prepared = Some(prepared);
        }
        Ok(())
    }

    /// I7: the deletes in key order, then each changed row's record rules, `validate`, store write,
    /// hooks, checks and audit row, in row order.
    async fn commit<S: Send>(&mut self, w: &LockedWrite<'_, S>, parent: &Value) -> BackroomResult<()> {
        let through = self.ctx.clone();
        let (rt, ctx, child) = (w.rt, &through, self.child);
        let parent_key = parent.get(w.res.id_field()).cloned();
        let filter = parent_filter(w.res, self.def, &record_id(w.res, parent));
        for id in &self.deletes {
            let read_scope = FilterExpr::and_opt(self.delete_scope.clone(), Some(filter.clone()));
            let deleted = delete_locked(
                rt,
                ctx,
                child,
                child.slug(),
                id,
                self.delete_scope.clone(),
                read_scope,
                &super::DeleteCheck::Client(None),
            )
            .await
            .map_err(|error| self.fail(w, "resource.deleted", Some(id), None, error, true))?;
            if let LockedDelete::Refused(_) = deleted {
                let refusal = BackroomError::Forbidden(msg!(
                    "refusal.change_field",
                    field = crate::i18n::app(&self.field.label)
                ));
                return Err(self.fail(w, "resource.deleted", Some(id), None, refusal, true));
            }
        }
        for at in 0..self.rows.len() {
            let (id, event, scope, eligible) = match &self.rows[at].change {
                Change::Unchanged => continue,
                Change::Kept(id) => (
                    Some(id.clone()),
                    "resource.updated",
                    self.update_scope.clone(),
                    crate::relations::EligibleOp::Set,
                ),
                Change::New => (
                    None,
                    "resource.created",
                    self.create_scope.clone(),
                    crate::relations::EligibleOp::Create,
                ),
            };
            let Some(mut prepared) = self.rows[at].prepared.take() else {
                continue;
            };
            let row = &self.rows[at];
            let index = row.index;
            // A new parent's key, now that it is written.
            if id.is_none()
                && self.parent_key.is_none()
                && let Some(key) = &parent_key
            {
                prepared.write_data.insert(self.def.fk.clone(), key.clone());
                prepared.effective.insert(self.def.fk.clone(), key.clone());
            }
            let child_write = self.child_write(w, id.as_deref());
            let none = crate::relations::RelationDeltas::default();
            let deltas = crate::relations::CheckedDeltas {
                op: eligible,
                fields: Vec::new(),
                had_entries: false,
            };
            let fail = |error| self.fail(w, event, id.as_deref(), Some(index), error, true);
            let stored = child_write
                .store(&prepared, &row.submitted, row.before.as_ref(), &none, None, None)
                .await
                .map_err(fail)?;
            child_write
                .finish(
                    scope,
                    &row.submitted,
                    &deltas,
                    row.before.as_ref(),
                    prepared,
                    stored,
                    false,
                )
                .await
                .map_err(|error| self.fail(w, event, id.as_deref(), Some(index), error, true))?;
        }
        Ok(())
    }

    /// The child's own locked write of one row (`id`: a stored row's), inside the parent's attempt.
    fn child_write<'b, S>(&'b self, w: &LockedWrite<'b, S>, id: Option<&'b str>) -> LockedWrite<'b> {
        LockedWrite {
            rt: w.rt,
            ctx: &self.ctx,
            res: self.child,
            store: self.store,
            slug: self.child.slug(),
            target: id.map(|id| (id, None)),
            guard: None,
            dry: w.dry,
            reached: None,
            child_denied: std::sync::Mutex::default(),
            event: None,
            key: None,
            claim: None,
        }
    }

    /// A child op's error as the parent's: a refusal leaves the child's denied row (`event`, on
    /// the stored row `id`); then [`rekey`](Self::rekey).
    fn fail<S>(
        &self,
        w: &LockedWrite<'_, S>,
        event: &'static str,
        id: Option<&str>,
        index: Option<usize>,
        error: BackroomError,
        project: bool,
    ) -> BackroomError {
        if error.is_forbidden() {
            let mut entry = AuditEntry::new(event, Outcome::Denied).resource(self.child.slug());
            if let Some(id) = id {
                entry = entry.record(id).subject(id);
            }
            if let Ok(mut cell) = w.child_denied.lock() {
                *cell = Some(entry);
            }
        }
        self.rekey(index, error, project)
    }

    /// A child row's error, re-keyed onto the inline field: first projected through the child's
    /// gates (`project`; the write gates' own answers echo the caller's keys and aren't), then a
    /// `422` moves under `[index, column, ..]`, a refusal names the field with the child's message,
    /// and a stored row gone from its scope is an unknown row.
    fn rekey(&self, index: Option<usize>, error: BackroomError, project: bool) -> BackroomError {
        let error = if project {
            project_errors(self.child, &self.ctx, &self.gates, error)
        } else {
            error
        };
        let name = self.field.name.as_str();
        let at = |rest: Vec<PathSegment>| match index {
            Some(index) => row_path(index, rest),
            None => rest,
        };
        match error {
            BackroomError::Validation { message, fields } => {
                let mut paths: Vec<FieldError> = fields
                    .into_iter()
                    .flat_map(|(column, messages)| {
                        let path = at(vec![PathSegment::Key(column)]);
                        messages
                            .into_iter()
                            .map(move |message| FieldError::new(name, path.clone(), message))
                    })
                    .collect();
                if paths.is_empty() {
                    paths.push(FieldError::new(name, at(Vec::new()), message));
                }
                path_invalid(name, paths)
            }
            BackroomError::ValidationPaths(report) => {
                let PathReport { message, fields, paths } = *report;
                let mut moved: Vec<FieldError> = paths
                    .into_iter()
                    .map(|problem| {
                        let path = at(std::iter::once(PathSegment::Key(problem.field))
                            .chain(problem.path)
                            .collect());
                        FieldError::new(name, path, problem.message)
                    })
                    .collect();
                for (column, messages) in fields {
                    let nested = moved.iter().any(|problem| {
                        problem.path.get(usize::from(index.is_some())) == Some(&PathSegment::Key(column.clone()))
                    });
                    if nested {
                        continue;
                    }
                    for message in messages {
                        moved.push(FieldError::new(
                            name,
                            at(vec![PathSegment::Key(column.clone())]),
                            message,
                        ));
                    }
                }
                if moved.is_empty() {
                    moved.push(FieldError::new(name, at(Vec::new()), message));
                }
                path_invalid(name, moved)
            }
            BackroomError::ForbiddenFields { message, .. } | BackroomError::Forbidden(message) => {
                field_forbidden(name, message)
            }
            BackroomError::NotFound if index.is_some() => path_invalid(
                name,
                vec![FieldError::new(
                    name,
                    at(vec![PathSegment::Key("id".to_owned())]),
                    msg!("inline.unknown_row"),
                )],
            ),
            other => other,
        }
    }
}

// --- Manifest and tools ---------------------------------------------------------------------------

/// The inline fields of `res` that `ctx`'s actor reads: the field's own read gates, and the
/// child's `List`. A failing policy leaves its field out.
pub(crate) async fn readable_inline(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for (field, def) in inline_fields(res) {
        if !can_read_field(&ctx.actor, field) {
            continue;
        }
        let Some(child) = rt.resource(&def.child) else {
            continue;
        };
        match list_scope(child.as_ref(), &ctx.through_inline(res.slug())).await {
            Ok(Some(_)) => {
                names.insert(field.name.clone());
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(resource = res.slug(), field = %field.name, %error, "backroom: an inline field's child couldn't be authorized; it's absent");
            }
        }
    }
    names
}

/// [`readable_inline`] without a runtime at hand: found from `ctx` when `res` has inline fields.
pub(crate) async fn readable_inline_of(
    rt: Option<&PanelRuntime>,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> std::collections::BTreeSet<String> {
    if inline_fields(res).next().is_none() {
        return std::collections::BTreeSet::new();
    }
    match rt {
        Some(rt) => readable_inline(rt, ctx, res).await,
        None => match ctx.runtime().await {
            Ok(rt) => readable_inline(&rt, ctx, res).await,
            Err(error) => {
                tracing::warn!(resource = res.slug(), %error, "backroom: no panel runtime to check the inline fields; they're absent");
                std::collections::BTreeSet::new()
            }
        },
    }
}

/// What the actor may do with one inline field's rows.
#[derive(Clone, Copy, Default)]
struct Abilities {
    create: bool,
    update: bool,
    delete: bool,
    reorder: bool,
}

/// The child abilities of `field` for the actor, each ANDed with the field's own write gate. A row
/// whose removal would wait for the actor's owner can't be removed here.
async fn abilities_of(child: &dyn ErasedResource, ctx: &AdminContext, field: &FieldDef, def: &InlineDef) -> Abilities {
    let actor = &ctx.actor;
    if !crate::security::can_write_field(actor, field) {
        return Abilities::default();
    }
    let allowed = |op: Op| async move { authorize(child, ctx, op).await.is_ok() };
    let capabilities = child.store().capabilities();
    let mut given = vec![def.fk.as_str()];
    given.extend(def.order_by.as_deref());
    let create = capabilities.create && can_create_with_fields_given(child, actor, &given) && allowed(Op::Create).await;
    let update = capabilities.update && allowed(Op::Update).await && allowed(Op::Get).await;
    let delete =
        capabilities.delete && crate::approvals::delete_confirmer(child, actor).is_none() && allowed(Op::Delete).await;
    let reorder = update
        && def
            .order_by
            .as_deref()
            .and_then(|column| child.field(column))
            .is_some_and(|column| can_write_field_on(actor, column, WriteOp::Update));
    Abilities {
        create,
        update,
        delete,
        reorder,
    }
}

/// The child columns of `def` that the actor reads, in the field's order.
fn columns<'c>(child: &'c dyn ErasedResource, actor: &Actor, def: &InlineDef) -> Vec<&'c FieldDef> {
    def.fields
        .iter()
        .filter_map(|name| child.field(name))
        .filter(|field| can_read_field(actor, field))
        .collect()
}

/// The inline body's schema: `{ rows: [{ id?, <column>.. }], version? }`, its columns' schemas
/// from `column`, `id` and `version` only for an update.
fn body_schema(def: &InlineDef, key: Option<Value>, columns: serde_json::Map<String, Value>) -> Value {
    let mut properties = serde_json::Map::new();
    let update = key.is_some();
    if let Some(key) = key {
        properties.insert("id".to_owned(), key);
    }
    properties.extend(columns);
    let mut schema = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["rows"],
        "properties": {
            "rows": {
                "type": "array",
                "maxItems": def.max_items,
                "items": { "type": "object", "additionalProperties": false, "properties": properties },
            },
        },
    });
    if update {
        schema["properties"]["version"] = json!({ "type": "string" });
    }
    schema
}

/// The child key's schema.
fn key_schema(child: &dyn ErasedResource) -> Value {
    child
        .field(child.id_field())
        .map_or_else(
            || json!({ "type": ["integer", "string"] }),
            |key| key.json_schema_for(None),
        )
        .as_object()
        .map(|object| {
            let mut object = object.clone();
            object.remove("x-admin");
            Value::Object(object)
        })
        .unwrap_or_default()
}

/// The manifest entries of the inline fields among `fields` (the projected entries of `res`):
/// the body's schema with each child column's own entry for this actor, the create and update
/// forms, and `x-admin.inline`.
pub(crate) async fn publish_inline(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    fields: &mut [crate::wire::manifest::FieldSchema],
) {
    for entry in fields.iter_mut() {
        let Some(field) = res.field(&entry.admin.name) else {
            continue;
        };
        let FieldType::Inline(def) = &field.kind else {
            continue;
        };
        let Some(child) = rt.resource(&def.child) else {
            continue;
        };
        let child = child.as_ref();
        let through = ctx.through_inline(res.slug());
        let ctx = &through;
        let actor = &ctx.actor;
        let shown = columns(child, actor, def);
        let layout = child.layout();
        let none = crate::relations::Availability::none();
        let read: serde_json::Map<String, Value> = shown
            .iter()
            .map(|column| {
                let schema = crate::schema::projection::field_entry(rt, ctx, child, &layout, column, &none);
                (column.name.clone(), serde_json::to_value(schema).unwrap())
            })
            .collect();
        let write = |op: WriteOp| -> serde_json::Map<String, Value> {
            shown
                .iter()
                .filter(|column| can_write_field_on(actor, column, op))
                .map(|column| {
                    let mut schema = crate::schema::field_schema_for(child.fields(), column, Some(op));
                    if let Some(object) = schema.as_object_mut() {
                        object.remove("x-admin");
                    }
                    (column.name.clone(), schema)
                })
                .collect()
        };
        let object = |value: Value| match value {
            Value::Object(doc) => doc,
            _ => unreachable!("inline body object"),
        };
        entry.inline_body(object(body_schema(def, Some(key_schema(child)), read)));
        let abilities = abilities_of(child, ctx, field, def).await;
        let hints = &mut entry.admin;
        hints.inline(Some(crate::wire::manifest::InlineHints {
            resource: child.slug().into(),
            key: child.id_field().into(),
            max_items: def.max_items,
            can_create: abilities.create,
            can_update: abilities.update,
            can_delete: abilities.delete,
            reorderable: abilities.reorder,
            foreign_key: usable_field(child, actor, &def.fk, |column| column.filterable, "filter")
                .is_ok()
                .then(|| def.fk.clone()),
            order_by: def
                .order_by
                .as_ref()
                .filter(|name| child.field(name).is_some_and(|column| can_read_field(actor, column)))
                .cloned(),
        }));
        hints.create_schema(None);
        hints.update_schema(None);
        if hints.writable_on_create {
            hints.create_schema(Some(object(body_schema(def, None, write(WriteOp::Create)))));
        }
        if hints.writable_on_update {
            let mut columns = write(WriteOp::Update);
            for (name, schema) in write(WriteOp::Create) {
                columns.entry(name).or_insert(schema);
            }
            hints.update_schema(Some(object(body_schema(def, Some(key_schema(child)), columns))));
        }
    }
}

/// The inline field `field`'s property in the `{slug}_create` (`op` create) or `{slug}_update`
/// tool for `ctx`'s actor; `None` when the actor doesn't read it.
pub(crate) async fn inline_tool_schema(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    field: &FieldDef,
    op: WriteOp,
) -> Option<Value> {
    let FieldType::Inline(def) = &field.kind else {
        return None;
    };
    if !readable_inline(rt, ctx, res).await.contains(&field.name) {
        return None;
    }
    let child = rt.resource(&def.child)?;
    let child = child.as_ref();
    let actor = &ctx.actor;
    let ops: &[WriteOp] = match op {
        WriteOp::Create => &[WriteOp::Create],
        WriteOp::Update => &[WriteOp::Update, WriteOp::Create],
    };
    let mut properties = serde_json::Map::new();
    for column in columns(child, actor, def) {
        if let Some(op) = ops.iter().copied().find(|op| can_write_field_on(actor, column, *op)) {
            let mut schema = crate::schema::field_schema_for(child.fields(), column, Some(op));
            if let Some(object) = schema.as_object_mut() {
                object.remove("x-admin");
            }
            properties.insert(column.name.clone(), schema);
        }
    }
    let key = (op == WriteOp::Update).then(|| key_schema(child));
    let mut schema = body_schema(def, key, properties);
    let label = &field.label;
    let omitted = if crate::approvals::delete_confirmer(child, actor).is_some() {
        "send every stored row, since omitting one deletes it for good: that needs your owner's confirmation, and a call that would need it here is refused".to_owned()
    } else {
        format!(
            "omitted rows are deleted, which needs `version` from `{}_get`",
            res.slug()
        )
    };
    let mut description = format!(
        "The whole set of {label}, in order. Rows without `id` are created; rows with `id` keep the values you don't send; {omitted}."
    );
    if op == WriteOp::Create {
        description = format!("The rows of {label} to create with the record, in order.");
    }
    schema["description"] = description.into();
    Some(schema)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sent_ids_match_stored_keys_as_the_key_kind_reads_them() {
        let lower = "0191b2c3-d4e5-7f60-8a9b-0c1d2e3f4a5b";
        let other = "0191b2c3-d4e5-7f60-8a9b-0c1d2e3f4a5c";
        let stored = [json!(lower), json!(other)];
        let stored: Vec<&Value> = stored.iter().collect();
        let upper = json!(lower.to_uppercase());
        let again = json!(lower);
        let foreign = json!("0191b2c3-d4e5-7f60-8a9b-0c1d2e3f4a5d");
        let garbage = json!("not a uuid");
        let sent = [Some(&upper), None, Some(&again), Some(&foreign), Some(&garbage)];
        assert_eq!(
            locate(KeyKind::Uuid, &stored, &sent),
            [
                Located::At(0),
                Located::New,
                Located::Duplicate(0),
                Located::Unknown,
                Located::Unknown
            ],
            "an upper-case UUID is the stored row, and naming it again is a duplicate"
        );

        let stored = [json!(7), json!(8)];
        let stored: Vec<&Value> = stored.iter().collect();
        let text = json!("8");
        let number = json!(7);
        assert_eq!(
            locate(KeyKind::Integer, &stored, &[Some(&text), Some(&number)]),
            [Located::At(1), Located::At(0)],
            "`\"8\"` and `8` are one key"
        );
    }
}
