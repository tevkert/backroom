//! One import row: built from a decoded record, matched to a stored record, and, when it fails,
//! turned into a row error with the kernel's own (projected) message.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};

use super::mapping::{Fields, Header, Seen, Slot};
use super::source::{Raw, Record};
use crate::AdminContext;
use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::resource::{ErasedResource, ListQuery};
use crate::schema::{FieldDef, FieldType, WriteOp};
use crate::security::{FilterExpr, FilterValue, Op, can_read_field, enforce};
use crate::wire::imports::{ImportErrorCode, ImportFieldChange, ImportFormat, ImportMode, ImportRowError};

/// The longest value a sample shows.
const CLIP: usize = 200;

/// The most changes one sample lists.
const SAMPLE_CHANGES: usize = 32;

/// The record as the file had it, for the errors file.
#[derive(Clone, Debug)]
pub(crate) enum Echo {
    /// A CSV record's cells, as read (formula guards included).
    Cells(Vec<String>),
    /// A JSONL line's object.
    Object(Map<String, Value>),
    /// A record that couldn't be read.
    None,
}

/// A row ready for the kernel.
#[derive(Clone, Debug)]
pub(crate) struct Ready {
    pub(crate) row: u64,
    pub(crate) line: u64,
    /// The fields it writes.
    pub(crate) data: crate::resource::Row,
    pub(super) operands: std::collections::BTreeMap<usize, Value>,
    pub(super) expected: Option<Result<[u8; 16], ()>>,
    pub(super) inherited: crate::resource::Row,
    /// The match value, typed (an update or upsert).
    pub(crate) matched_by: Option<Value>,
    /// The key a create writes (the match column is the key and the actor may write it).
    pub(crate) key: Option<Value>,
    /// `_version`, for an update.
    pub(crate) version: Option<String>,
    pub(crate) echo: Echo,
}

/// A row error.
#[derive(Clone, Debug)]
pub(crate) struct Failed {
    pub(crate) error: ImportRowError,
    /// Decided by the file alone, before any kernel call.
    pub(crate) codec: bool,
    pub(crate) echo: Echo,
}

impl Failed {
    fn codec(row: u64, line: u64, field: Option<&str>, code: ImportErrorCode, message: String, echo: Echo) -> Self {
        Self {
            error: ImportRowError {
                row,
                line,
                field: field.map(str::to_owned),
                code,
                message,
            },
            codec: true,
            echo,
        }
    }

    /// The `reason` a run's outcome list shows: the message, after the field when there is one.
    pub(crate) fn reason(&self) -> String {
        match &self.error.field {
            Some(field) => format!("{field}: {}", self.error.message),
            None => self.error.message.clone(),
        }
    }
}

/// A row built from a record, or why it can't be.
pub(crate) enum Built {
    Ready(Box<Ready>),
    Failed(Failed),
    /// The errors file's "more errors" line.
    Skip,
}

/// Builds row `row` from `record`. `header` is the CSV header (`None` for JSONL), `seen` the
/// JSONL keys noted so far.
pub(crate) fn build(fields: &Fields<'_>, header: Option<&Header>, seen: &mut Seen, row: u64, record: Record) -> Built {
    let Record { line, raw } = record;
    match raw {
        Raw::Bad(code) => {
            let message = match code {
                ImportErrorCode::TooLong => msg!("import.too_long"),
                _ => msg!("import.parse"),
            };
            Built::Failed(Failed::codec(row, line, None, code, message.to_string(), Echo::None))
        }
        Raw::Cells(cells) => match header {
            Some(header) => csv(fields, header, row, line, cells),
            None => Built::Failed(Failed::codec(
                row,
                line,
                None,
                ImportErrorCode::Parse,
                msg!("import.parse").to_string(),
                Echo::None,
            )),
        },
        Raw::Object(object) => jsonl(fields, seen, row, line, object),
    }
}

fn csv(fields: &Fields<'_>, header: &Header, row: u64, line: u64, cells: Vec<String>) -> Built {
    if header.is_more(&cells) {
        return Built::Skip;
    }
    let echo = Echo::Cells(cells.clone());
    // A short record is read as if its missing cells were empty; a long one is malformed.
    if cells.len() > header.slots.len() {
        return Built::Failed(Failed::codec(
            row,
            line,
            None,
            ImportErrorCode::Parse,
            msg!("import.parse").to_string(),
            echo,
        ));
    }
    let mut ready = Ready {
        row,
        line,
        data: Map::new(),
        expected: None,
        operands: Default::default(),
        inherited: Map::new(),
        matched_by: None,
        key: None,
        version: None,
        echo: Echo::None,
    };
    let invalid = |name: &str, echo: Echo| {
        Built::Failed(Failed::codec(
            row,
            line,
            Some(name),
            ImportErrorCode::Invalid,
            msg!("import.invalid").to_string(),
            echo,
        ))
    };
    for (at, slot) in header.slots.iter().enumerate() {
        let cell = cells.get(at).cloned().unwrap_or_default();
        match slot {
            Slot::Field { name, matches } => {
                let dest = &header.names[at];
                if let Some(i) = fields.config.binding(dest) {
                    let Some(field) = fields.lookup_field(i) else {
                        return invalid(dest, echo);
                    };
                    let value = if cell.is_empty() {
                        Value::Null
                    } else {
                        let Ok(typed) = super::typing::type_cell(field, super::csv::unguard(cell)) else {
                            return invalid(dest, echo);
                        };
                        typed
                    };
                    ready.operands.insert(i, value);
                    continue;
                }
                let Some(field) = fields.field(name) else { continue };
                let Ok(value) = super::typing::type_cell(field, super::csv::unguard(cell)) else {
                    return invalid(name, echo);
                };
                if *matches {
                    ready.matched_by = Some(value.clone());
                }
                ready.data.insert(name.clone(), value);
            }
            Slot::Key { writes } => {
                let Some(field) = fields.field(&fields.key) else {
                    continue;
                };
                let Ok(value) = super::typing::type_cell(field, super::csv::unguard(cell)) else {
                    return invalid(&fields.key, echo);
                };
                if *writes {
                    ready.key = Some(value.clone());
                }
                ready.matched_by = Some(value);
            }
            Slot::Match { name } => {
                let Some(field) = fields.field(name) else { continue };
                let Ok(value) = super::typing::type_cell(field, super::csv::unguard(cell)) else {
                    return invalid(name, echo);
                };
                ready.matched_by = Some(value);
            }
            Slot::Version if !cell.is_empty() => ready.version = Some(cell),
            _ => {}
        }
    }
    ready.echo = echo;
    finish(fields, ready)
}

fn jsonl(fields: &Fields<'_>, seen: &mut Seen, row: u64, line: u64, object: Map<String, Value>) -> Built {
    if object.contains_key("_more") && fields.field("_more").is_none() {
        return Built::Skip;
    }
    let echo = Echo::Object(object.clone());
    let mut ready = Ready {
        row,
        line,
        data: Map::new(),
        expected: None,
        operands: Default::default(),
        inherited: Map::new(),
        matched_by: None,
        key: None,
        version: None,
        echo: Echo::None,
    };
    // A bad value can stop decoding early. Still freeze all destinations
    // observed by the binding scan, including those later in the object.
    if fields.config.mapped() {
        for (key, value) in &object {
            let filled = !(value.is_null() || value.as_str() == Some(""));
            seen.note(key, fields.renamed(key), &fields.bind(key, filled));
        }
    }
    for (key, value) in object {
        let name = fields.renamed(&key).to_owned();
        let filled = !(value.is_null() || value.as_str() == Some(""));
        let slot = fields.bind(&key, filled);
        if !fields.config.mapped() {
            seen.note(&key, &name, &slot);
        }
        if matches!(slot, Slot::Field { .. })
            && let Some(i) = fields.config.binding(&name)
        {
            let typed = if value.is_null() {
                Value::Null
            } else {
                let Some(field) = fields.lookup_field(i) else {
                    return invalid_key(row, line, &name, echo);
                };
                if !value.is_string() && !(matches!(field.kind, FieldType::Integer) && value.is_i64()) {
                    return invalid_key(row, line, &name, echo);
                }
                let Ok(typed) = coerce(field, &value) else {
                    return invalid_key(row, line, &name, echo);
                };
                typed
            };
            ready.operands.insert(i, typed);
            continue;
        }
        match slot {
            Slot::Field { name, matches } => {
                if matches {
                    match fields.field(&name).map(|field| coerce(field, &value)) {
                        Some(Ok(typed)) => ready.matched_by = Some(typed),
                        _ => return invalid_key(row, line, &name, echo),
                    }
                }
                ready.data.insert(name, value);
            }
            Slot::Key { writes } => match fields.field(&fields.key).map(|field| coerce(field, &value)) {
                Some(Ok(typed)) => {
                    if writes {
                        ready.key = Some(typed.clone());
                    }
                    ready.matched_by = Some(typed);
                }
                _ => return invalid_key(row, line, &fields.key, echo),
            },
            Slot::Match { name } => match fields.field(&name).map(|field| coerce(field, &value)) {
                Some(Ok(typed)) => ready.matched_by = Some(typed),
                _ => return invalid_key(row, line, &name, echo),
            },
            Slot::Version => {
                ready.version = match value {
                    Value::String(text) if !text.is_empty() => Some(text),
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                };
            }
            Slot::Ignored(_) => {}
            // The key the actor sent is named; its value never is.
            Slot::Refused(message) => {
                return Built::Failed(Failed::codec(
                    row,
                    line,
                    Some(&key),
                    ImportErrorCode::Invalid,
                    message.to_string(),
                    echo,
                ));
            }
        }
    }
    ready.echo = echo;
    finish(fields, ready)
}

fn invalid_key(row: u64, line: u64, name: &str, echo: Echo) -> Built {
    Built::Failed(Failed::codec(
        row,
        line,
        Some(name),
        ImportErrorCode::Invalid,
        msg!("import.invalid").to_string(),
        echo,
    ))
}

/// An update or upsert needs a match value: an empty one never matches a `NULL` row and never
/// becomes a create.
fn finish(fields: &Fields<'_>, ready: Ready) -> Built {
    if let Some(match_on) = &fields.match_on
        && ready
            .matched_by
            .as_ref()
            .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
    {
        return Built::Failed(Failed::codec(
            ready.row,
            ready.line,
            Some(match_on),
            ImportErrorCode::Required,
            msg!("rule.required").to_string(),
            ready.echo,
        ));
    }
    Built::Ready(Box::new(ready))
}

/// A JSONL match value as its field's type (the API's coercion, as a CSV cell's).
fn coerce(field: &FieldDef, value: &Value) -> Result<Value, ()> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => return Ok(Value::Null),
        _ => return Err(()),
    };
    super::typing::type_cell(field, text)
}

/// The text a match value compares by.
pub(crate) fn match_text(field: Option<&FieldDef>, value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        _ => return None,
    };
    Some(match field.map(|field| &field.kind) {
        Some(FieldType::Uuid) => text.to_ascii_lowercase(),
        _ => text,
    })
}

/// What a match value found.
#[derive(Clone, Debug)]
pub(crate) enum Found {
    /// One visible record: its stored row.
    One(Value),
    /// More than one.
    Many,
}

/// Looks up the stored records the rows' match values name, in the actor's `Update` ∩ `Get`
/// scope. A value it doesn't return has no visible match.
///
/// # Errors
///
/// The store's error (`Unsupported` from a store that doesn't take the filter included), never
/// a silent "no match".
pub(crate) fn lookup<'a>(
    res: &'a dyn ErasedResource,
    ctx: &'a AdminContext,
    fields: &'a Fields<'_>,
    rows: &'a [&'a Ready],
    limit: u64,
) -> futures::future::BoxFuture<'a, BackroomResult<HashMap<String, Found>>> {
    Box::pin(lookup_in(res, ctx, fields, rows, limit))
}

async fn lookup_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    fields: &Fields<'_>,
    rows: &[&Ready],
    limit: u64,
) -> BackroomResult<HashMap<String, Found>> {
    let mut found = HashMap::new();
    let Some(match_on) = &fields.match_on else {
        return Ok(found);
    };
    let field = fields.field(match_on);
    let mut values = Vec::new();
    let mut texts = BTreeSet::new();
    for row in rows {
        if let Some(value) = &row.matched_by
            && let Some(text) = match_text(field, value)
            && texts.insert(text)
        {
            values.push(value.clone());
        }
    }
    if values.is_empty() {
        return Ok(found);
    }
    let (Some(update), Some(get)) = (scope(res, ctx, Op::Update).await?, scope(res, ctx, Op::Get).await?) else {
        return Ok(found);
    };
    let scope = FilterExpr::and_opt(update, get);
    if *match_on == fields.key {
        let ids: Vec<String> = texts.into_iter().collect();
        let stored = res.store().get_many(ctx, &ids, scope, false).await?;
        for (id, row) in ids.into_iter().zip(stored) {
            if let Some(row) = row {
                found.insert(id, Found::One(row));
            }
        }
        return Ok(found);
    }
    let query = ListQuery {
        page: 1,
        per_page: limit,
        filter: Some(FilterExpr::In {
            col: match_on.clone(),
            vals: values.iter().filter_map(filter_value).collect(),
        }),
        ..ListQuery::default()
    };
    let page = res.store().list(ctx, query, scope).await?;
    for row in page.data {
        let Some(text) = row.get(match_on).and_then(|value| match_text(field, value)) else {
            continue;
        };
        found
            .entry(text)
            .and_modify(|entry| *entry = Found::Many)
            .or_insert(Found::One(row));
    }
    Ok(found)
}

/// The actor's scope for `op`; `None` when it may not do `op` at all (no record is visible).
async fn scope(res: &dyn ErasedResource, ctx: &AdminContext, op: Op) -> BackroomResult<Option<Option<FilterExpr>>> {
    match enforce::authorize(res, ctx, op).await {
        Ok(scope) => Ok(Some(scope)),
        Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

fn filter_value(value: &Value) -> Option<FilterValue> {
    Some(match value {
        Value::String(text) => FilterValue::Str(text.clone()),
        Value::Bool(flag) => FilterValue::Bool(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(int) => FilterValue::Int(int),
            None => FilterValue::Float(number.as_f64()?),
        },
        _ => return None,
    })
}

/// What one row does, once matched.
pub(crate) enum Plan {
    Create,
    /// An update of the record with this key (the stored row as the lookup read it).
    Update {
        id: String,
        stored: Value,
    },
    Failed(Failed),
}

/// Decides what `ready` does in `mode`, from the lookup's answer. "Never fall back": an update
/// with no visible match is `not_found`, never a create.
pub(crate) fn plan(
    res: &dyn ErasedResource,
    fields: &Fields<'_>,
    found: &HashMap<String, Found>,
    ready: &Ready,
) -> Plan {
    if fields.mode == ImportMode::Create {
        return Plan::Create;
    }
    let field = fields.match_on.as_deref().and_then(|name| fields.field(name));
    let hit = ready
        .matched_by
        .as_ref()
        .and_then(|value| match_text(field, value))
        .and_then(|text| found.get(&text));
    let failed = |code, message: String| {
        Plan::Failed(Failed {
            error: ImportRowError {
                row: ready.row,
                line: ready.line,
                field: fields.match_on.clone(),
                code,
                message,
            },
            codec: false,
            echo: ready.echo.clone(),
        })
    };
    match (hit, fields.mode) {
        (Some(Found::One(stored)), _) => Plan::Update {
            id: match stored.get(res.id_field()) {
                Some(Value::String(id)) => id.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            },
            stored: stored.clone(),
        },
        (Some(Found::Many), _) => failed(ImportErrorCode::Ambiguous, msg!("import.ambiguous").to_string()),
        (None, ImportMode::Upsert) if ready.version.is_some() => {
            failed(ImportErrorCode::RecordChanged, BackroomError::RecordChanged.to_string())
        }
        (None, ImportMode::Upsert) if fields.creates_match() => Plan::Create,
        // An update, or an upsert whose match value the actor can't write on a create (the
        // record it made would never match the row): one message whether no record has the
        // value or the actor can't see it.
        (None, _) => failed(ImportErrorCode::NotFound, BackroomError::NotFound.to_string()),
    }
}

/// The body a row sends: the fields its op writes (an update never its match column, which it
/// can't change); for a CSV update, a nullable text field's empty cell keeps a stored `""`
/// (export writes `""` and `null` alike, so a round trip mustn't turn one into the other; a JSONL
/// value says which it is); for a create, the key when the actor may write it.
pub(crate) fn body(fields: &Fields<'_>, ready: &Ready, stored: Option<&Value>) -> crate::resource::Row {
    let res = fields.res;
    let op = if stored.is_some() {
        WriteOp::Update
    } else {
        WriteOp::Create
    };
    let mut data = ready.data.clone();
    data.retain(|name, _| {
        fields.writes_on(name, op) && (op == WriteOp::Create || fields.match_on.as_deref() != Some(name.as_str()))
    });
    match stored {
        Some(stored) if fields.format == ImportFormat::Csv => {
            for (name, value) in &mut data {
                let text = res
                    .field(name)
                    .is_some_and(|field| matches!(field.kind, FieldType::String | FieldType::Text));
                if text && value.is_null() && stored.get(name).and_then(Value::as_str) == Some("") {
                    *value = Value::String(String::new());
                }
            }
        }
        Some(_) => {}
        None => {
            if fields.format == ImportFormat::Csv {
                // On a CSV create, an empty cell for a non-nullable field with a default omits the
                // key so the field's default applies (matching an omitted column). Required fields
                // without defaults stay `null` and fail validation.
                data.retain(|name, value| {
                    if !value.is_null() || fields.match_on.as_deref() == Some(name.as_str()) {
                        return true;
                    }
                    let defaulted = res.field(name).is_some_and(|field| {
                        !field.nullable
                            && (field.default.is_some()
                                || matches!(
                                    field.server,
                                    Some(
                                        crate::schema::ServerValue::DefaultWith
                                            | crate::schema::ServerValue::SlugFrom { .. }
                                    )
                                ))
                    });
                    !defaulted
                });
            }
            if let Some(key) = &ready.key {
                data.insert(res.id_field().to_owned(), key.clone());
            }
        }
    }
    data
}

/// The row error a kernel error is, or `None` for an error that isn't a row's (the database's,
/// a cancel, a lost run): those end the chunk.
pub(crate) fn kernel_error(
    res: &dyn ErasedResource,
    ready: &Ready,
    error: &BackroomError,
    reached_write: bool,
) -> Option<Failed> {
    let first = |fields: &std::collections::BTreeMap<String, Vec<crate::i18n::Text>>| {
        fields
            .iter()
            .next()
            .map(|(name, messages)| (name.clone(), messages.first().cloned()))
    };
    let relation = |name: &str| {
        res.field(name)
            .is_some_and(|field| matches!(field.kind, FieldType::Relation(_) | FieldType::Many(_)))
    };
    let (code, field, message) = match error {
        BackroomError::Forbidden(message) => (ImportErrorCode::Denied, None, message.to_string()),
        BackroomError::ForbiddenFields { message, fields } => (
            ImportErrorCode::Denied,
            fields.keys().next().cloned(),
            message.to_string(),
        ),
        BackroomError::NotFound => (ImportErrorCode::NotFound, None, error.to_string()),
        BackroomError::RecordChanged | BackroomError::RelationRace => (
            ImportErrorCode::RecordChanged,
            None,
            BackroomError::RecordChanged.to_string(),
        ),
        BackroomError::Conflict(message) => (ImportErrorCode::Exists, None, message.to_string()),
        BackroomError::UniqueConflict { columns, .. } => (
            ImportErrorCode::Exists,
            columns.first().cloned(),
            msg!("rule.taken").to_string(),
        ),
        BackroomError::Validation { message, fields } => {
            let taken = fields.iter().find(|(_, messages)| {
                messages
                    .iter()
                    .any(|text| text.key().is_some_and(|key| key.key == "rule.taken"))
            });
            match (taken, first(fields)) {
                (Some((name, text)), _) => (
                    ImportErrorCode::Exists,
                    Some(name.clone()),
                    text.first().map_or_else(|| message.to_string(), ToString::to_string),
                ),
                (None, Some((name, text))) => {
                    let code = if relation(&name) {
                        ImportErrorCode::Relation
                    } else if reached_write {
                        ImportErrorCode::Validate
                    } else {
                        ImportErrorCode::Invalid
                    };
                    (
                        code,
                        Some(name),
                        text.map_or_else(|| message.to_string(), |text| text.to_string()),
                    )
                }
                (None, None) => (
                    if reached_write {
                        ImportErrorCode::Validate
                    } else {
                        ImportErrorCode::Invalid
                    },
                    None,
                    message.to_string(),
                ),
            }
        }
        BackroomError::ValidationPaths(report) => {
            let (name, text) = match first(&report.fields) {
                Some((name, text)) => (Some(name), text),
                None => (None, None),
            };
            let code = if name.as_deref().is_some_and(relation) {
                ImportErrorCode::Relation
            } else if reached_write {
                ImportErrorCode::Validate
            } else {
                ImportErrorCode::Invalid
            };
            (
                code,
                name,
                text.map_or_else(|| report.message.to_string(), |text| text.to_string()),
            )
        }
        _ => return None,
    };
    let field = field.map(|name| {
        res.import_config()
            .and_then(|config| {
                ready
                    .operands
                    .keys()
                    .map(|&i| &config.resolvers[i])
                    .find(|r| r.fk == name)
            })
            .map_or(name, |r| r.header.clone())
    });
    Some(Failed {
        error: ImportRowError {
            row: ready.row,
            line: ready.line,
            field,
            code,
            message,
        },
        codec: false,
        echo: ready.echo.clone(),
    })
}

/// Whether a cell of `field` may be echoed back to `ctx`'s actor (in the errors file, a sample's
/// `after`): a field it may read now, not write-only, not redacted in audit.
pub(crate) fn echoes(ctx: &AdminContext, field: Option<&FieldDef>) -> bool {
    field.is_some_and(|field| can_read_field(&ctx.actor, field) && !field.is_write_only() && !field.redact_in_audit)
}

/// A dry run's changes as a sample: column changes whose `after` may be echoed (the rest count as
/// hidden), clipped, at most 32.
pub(crate) fn sample_changes(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    changes: &[Value],
    hidden: u64,
) -> (Vec<ImportFieldChange>, u64) {
    let mut out = Vec::new();
    let mut hidden = hidden;
    for change in changes {
        let Some(name) = change.get("field").and_then(Value::as_str) else {
            continue;
        };
        let Some(after) = change.get("after") else {
            // A relation delta: no cell to show.
            continue;
        };
        if !echoes(ctx, res.field(name)) || out.len() >= SAMPLE_CHANGES {
            hidden += 1;
            continue;
        }
        out.push(ImportFieldChange {
            field: name.to_owned(),
            before: change.get("before").map(clip),
            after: clip(after),
        });
    }
    (out, hidden)
}

/// A value clipped to 200 characters (with `…`).
pub(crate) fn clip(value: &Value) -> Value {
    match value {
        Value::String(text) if text.chars().count() > CLIP => {
            Value::String(text.chars().take(CLIP).chain(['…']).collect())
        }
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
        other => {
            let text = other.to_string();
            if text.chars().count() > CLIP {
                Value::String(text.chars().take(CLIP).chain(['…']).collect())
            } else {
                other.clone()
            }
        }
    }
}
