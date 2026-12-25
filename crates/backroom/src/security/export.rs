//! Export: a bounded result for capped callers (agents and services with a limit), built before any
//! header is sent, or an uncapped stream for people, read in chunks inside the request's laravel
//! context. One `resource.exported` audit row per export: before the response for a bounded one;
//! at the end of a stream (`ok`), or on a mid-stream error or a disconnect (`error`, with the
//! partial count).

use std::sync::Arc;

use futures::StreamExt;
use futures::stream::BoxStream;
use laravel::axum::body::Bytes;
use laravel::context::Context;
use serde_json::Value;

use super::FilterExpr;
use super::enforce::{self, LabelSource, ListRequest, Validated};
use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, Keyset, ListQuery};
use crate::security::Op;

/// The default row limit of a non-human caller's export (formerly a cap for everyone).
pub const EXPORT_ROW_CAP: u64 = crate::resource::DEFAULT_AGENT_EXPORT_LIMIT;

/// Rows per chunk.
const CHUNK: u64 = 500;

/// An export format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportFormat {
    /// Comma-separated values with formula prefixes neutralized.
    Csv,
    /// One JSON object per line.
    Jsonl,
}

impl ExportFormat {
    const fn name(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
        }
    }

    const fn content_type(self) -> &'static str {
        match self {
            Self::Csv => "text/csv; charset=utf-8",
            Self::Jsonl => "application/x-ndjson",
        }
    }
}

/// An export, bounded or streamed.
#[non_exhaustive]
pub enum Export {
    /// A fixed result, built (and audited) before any header is sent.
    Bounded {
        /// The download's file name.
        file_name: String,
        /// Its content type.
        content_type: &'static str,
        /// The encoded rows.
        body: Bytes,
        /// How many rows.
        rows: u64,
    },
    /// Chunks read as the client takes them.
    Streamed {
        /// The download's file name.
        file_name: String,
        /// Its content type.
        content_type: &'static str,
        /// The encoded chunks; an error ends the download early.
        body: BoxStream<'static, BackroomResult<Bytes>>,
    },
}

impl std::fmt::Debug for Export {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bounded { file_name, rows, .. } => f
                .debug_struct("Bounded")
                .field("file_name", file_name)
                .field("rows", rows)
                .finish_non_exhaustive(),
            Self::Streamed { file_name, .. } => f
                .debug_struct("Streamed")
                .field("file_name", file_name)
                .finish_non_exhaustive(),
        }
    }
}

/// What every chunk needs: owned, so the stream outlives the handler.
struct Plan {
    res: Arc<dyn ErasedResource>,
    ctx: AdminContext,
    scope: Option<FilterExpr>,
    query: ListQuery,
    columns: Vec<String>,
    computed: Vec<String>,
    sources: Vec<LabelSource>,
    label_columns: Vec<String>,
    labels_key: String,
    format: ExportFormat,
    keyset: bool,
    with_version: bool,
    /// A derived search, applied by the store's `list_related`.
    terms: crate::resource::RelationTerms,
    /// The via, count, sum and many columns, filled per chunk.
    relations: crate::relations::Filler,
    /// The field-mode many columns, written as their labels.
    many: Vec<String>,
    /// The many columns' label sources (no `_label` column of their own).
    many_sources: Vec<LabelSource>,
    /// Another tenant's link keys export as empty.
    links: crate::tenancy::LinkGuard,
}

/// Exports the rows of `slug` matching `request` inside the `Op::Export` scope: the actor's
/// readable columns (or exactly `fields`, in order), with relation labels.
///
/// A non-human caller with `agent_export_limit() == Some(n)` gets a [`Export::Bounded`] result of at
/// most `n` rows, or a `422` when more match; people (and uncapped callers) get an
/// [`Export::Streamed`] download with no cap.
///
/// # Errors
///
/// As a list (`403`, `422`), `422` for a capped caller over the limit or on a store that can't
/// bound an export, or a store's error.
pub async fn export(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: ListRequest,
    format: ExportFormat,
) -> BackroomResult<Export> {
    export_with_version(rt, ctx, slug, request, format, false).await
}

pub(crate) async fn export_with_version(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: ListRequest,
    format: ExportFormat,
    with_version: bool,
) -> BackroomResult<Export> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    let res = Arc::clone(enforce::resource(rt, slug)?);
    // `trashed=` exports the Export scope ∩ trash access (no `List` intersection, as live
    // export).
    let (mode, scope) =
        enforce::trash_scope(res.as_ref(), ctx, Op::Export, request.trashed.unwrap_or_default()).await?;
    let listed = enforce::checked_list_query(rt, res.as_ref(), ctx.with_trashed(mode), scope, request, None).await?;
    let enforce::ListScope {
        ctx,
        validated: Validated { query, fields, .. },
        scope,
        relations: crate::relations::RelationSpec {
            terms, availability, ..
        },
        ..
    } = listed;
    let ctx = &ctx;
    // A belongs-to that sorts by its target's title exports by its key: the title is another
    // table's, which can change between chunks.
    let mut terms = terms;
    if query
        .sort
        .as_ref()
        .and_then(|sort| res.field(&sort.field))
        .is_some_and(|field| field.by_title.title_sort())
    {
        terms.sort = None;
    }
    // A derived order reads other tables that can change between chunks, so neither mode
    // sorts by one.
    if let Some(sort) = &query.sort
        && let Some(field) = res.field(&sort.field).filter(|field| field.is_relation_derived())
    {
        let message = format!("Export can't sort by {}; sort by an own column.", field.label);
        return Err(BackroomError::Validation {
            message: message.clone().into(),
            fields: [("sort".to_owned(), vec![message.into()])].into(),
        });
    }
    let actor = &ctx.actor;
    // A tab-mode many relation isn't a column.
    let tab = |name: &String| {
        res.field(name).is_some_and(|field| {
            matches!(&field.kind, crate::schema::FieldType::Many(many) if many.mode == crate::schema::ManyMode::Tab)
        })
    };
    let columns: Vec<String> = match fields {
        Some(fields) => {
            if let Some(name) = fields.iter().find(|name| tab(name)) {
                let message = format!("`{name}` is a tab, not a column; export can't write it.");
                return Err(BackroomError::Validation {
                    message: message.clone().into(),
                    fields: [("fields".to_owned(), vec![message.into()])].into(),
                });
            }
            fields
        }
        // The resource's default columns, in its order, cut down to what this caller reads: one
        // who reads none of them gets an empty export, never the full column set.
        None => match res.export_columns() {
            Some(configured) => {
                let readable: Vec<&str> = enforce::readable_fields_with(res.as_ref(), actor, &availability)
                    .map(|field| field.name.as_str())
                    .collect();
                configured
                    .iter()
                    .filter(|name| readable.contains(&name.as_str()) && !tab(name))
                    .cloned()
                    .collect()
            }
            None => enforce::readable_fields_with(res.as_ref(), actor, &availability)
                .map(|field| field.name.clone())
                .filter(|name| !tab(name))
                .collect(),
        },
    };
    let many: Vec<String> = columns
        .iter()
        .filter(|name| {
            res.field(name)
                .is_some_and(|field| matches!(field.kind, crate::schema::FieldType::Many(_)))
        })
        .cloned()
        .collect();
    let derived: Vec<String> = columns
        .iter()
        .filter(|name| res.field(name).is_some_and(|field| field.is_relation_derived()))
        .cloned()
        .collect();
    let relations = crate::relations::Filler::new(rt, ctx, res.as_ref(), &derived).await?;
    let computed: Vec<String> = columns
        .iter()
        .filter(|name| res.field(name).is_some_and(|field| field.computed))
        .cloned()
        .collect();
    let (many_sources, sources): (Vec<LabelSource>, Vec<LabelSource>) = enforce::label_sources(rt, ctx, res.as_ref())
        .await
        .into_iter()
        .filter(|source| columns.contains(&source.field))
        .partition(|source| many.contains(&source.field));
    let mut taken = columns.clone();
    let label_columns: Vec<String> = sources
        .iter()
        .map(|source| {
            let name = enforce::free_name(&format!("{}_label", source.field), &taken);
            taken.push(name.clone());
            name
        })
        .collect();
    let labels_key = enforce::free_name("_labels", &columns);
    let keyset = keyset_ready(res.as_ref(), &query);
    let limit = if actor.is_human() {
        None
    } else {
        res.agent_export_limit()
    };
    if with_version && taken.iter().any(|name| name == "_version") {
        return Err(BackroomError::invalid_field(
            "with_version",
            crate::i18n::msg!("export.version_reserved"),
        ));
    }
    let plan = Plan {
        with_version,
        links: crate::tenancy::LinkGuard::new(rt, ctx, res.as_ref()),
        res,
        ctx: ctx.clone(),
        scope,
        query,
        columns,
        computed,
        sources,
        label_columns,
        labels_key,
        format,
        keyset,
        terms,
        relations,
        many,
        many_sources,
    };
    let file_name = format!("{slug}.{}", format.name());
    match limit {
        Some(limit) => bounded(plan, limit, file_name).await,
        None => Ok(streamed(plan, file_name)),
    }
}

/// Whether the export can read keyset chunks: the store honours keysets and its bounds compare
/// exactly (it gives its own, `bound_form`, or says its listed values do), and the sort is the key
/// or a plain column (no custom `sort_by` / `sort_by_path`, which orders by other columns than the
/// bound holds); a column other than the key must be non-nullable on a store that reads a `NULL`
/// bound. A field declared non-nullable can still hold `NULL` in storage the schema doesn't
/// describe, and a store that can't bound by one would end the export at that row. Any other
/// export reads offset chunks, as does one with the default sort's tie-breakers (a bound holds
/// one column's value), whose order ends with the key and so is total.
fn keyset_ready(res: &dyn ErasedResource, query: &ListQuery) -> bool {
    let store = res.store();
    if !query.then_sort.is_empty()
        || !store.supports_keyset()
        || !store.capabilities().paginate
        || (store.bound_form().is_none() && !store.keyset_by_listed_values())
    {
        return false;
    }
    let Some(sort) = &query.sort else {
        return true;
    };
    let key = sort.field == res.id_field();
    match res.field(&sort.field) {
        None => key,
        Some(field) => {
            !field.computed
                && field.sort_order.is_empty()
                && field.sort_columns() == [field.name.as_str()]
                && (key || (store.supports_null_keyset() && !field.nullable))
        }
    }
}

/// Where the next chunk starts.
#[derive(Clone, Debug)]
enum Cursor {
    /// The first chunk.
    Start,
    /// A keyset bound, after this many chunks.
    After(Keyset, u64),
    /// An offset chunk (0-based), at a fixed stride.
    Chunk(u64),
    /// Nothing more.
    Done,
}

impl Plan {
    /// One chunk of state rows (up to `CHUNK`), and where the next one starts.
    async fn read(&self, cursor: &Cursor) -> BackroomResult<(Vec<Value>, Cursor)> {
        let store = self.res.store();
        let paginate = store.capabilities().paginate;
        let mut query = self.query.clone();
        query.per_page = CHUNK;
        // How many chunks this one makes: every chunk before it was full, so it is also the page
        // an offset read of it would be.
        let read = match cursor {
            Cursor::Done => return Ok((Vec::new(), Cursor::Done)),
            Cursor::Start => 1,
            Cursor::After(after, chunks) => {
                query.after = Some(after.clone());
                chunks + 1
            }
            Cursor::Chunk(chunk) => chunk + 1,
        };
        query.page = if query.after.is_some() { 1 } else { read };
        let keyset = self.keyset && !matches!(cursor, Cursor::Chunk(_));
        query.bounds = keyset && store.bound_form().is_some();
        let page = enforce::list_store(self.res.as_ref(), &self.ctx, &query, self.scope.clone(), &self.terms).await?;
        let rows = page.data;
        let full = rows.len() as u64 >= CHUNK;
        let next = if !paginate || !full {
            Cursor::Done
        } else if keyset {
            // The bound the store read with the chunk's last row, or the listed one where the store
            // says that compares exactly. A row with none (a float that isn't finite, say) goes on
            // by offset: every chunk so far was full, so the rows before the next are the same.
            let bound = match store.bound_form() {
                Some(_) => page
                    .bounds
                    .get(rows.len() - 1)
                    .filter(|_| page.bounds.len() == rows.len())
                    .cloned()
                    .flatten(),
                None => rows.last().and_then(|row| self.listed_bound(row)),
            };
            match bound {
                Some(bound) => Cursor::After(bound, read),
                None => Cursor::Chunk(read),
            }
        } else {
            Cursor::Chunk(read)
        };
        Ok((rows, next))
    }

    /// The keyset bound after `row` by its listed values (a store whose listed values compare
    /// exactly), or `None` when they can't be one.
    fn listed_bound(&self, row: &Value) -> Option<Keyset> {
        let key = row
            .get(self.res.id_field())
            .filter(|key| key.is_string() || key.is_i64() || key.is_u64())?;
        let value = match self
            .query
            .sort
            .as_ref()
            .filter(|sort| sort.field != self.res.id_field())
        {
            Some(sort) => {
                let value = row.get(&sort.field)?;
                let bounded = value.is_string() || value.is_number() || value.is_boolean() || value.is_null();
                if !bounded || (value.is_null() && !self.res.store().supports_null_keyset()) {
                    return None;
                }
                Some(value.clone())
            }
            None => None,
        };
        Some(Keyset::listed(value, key.clone()))
    }

    /// A CSV cell: the value, or a file's read value's `name`.
    fn cell(&self, row: &Value, name: &str) -> Value {
        let value = row.get(name).cloned().unwrap_or(Value::Null);
        match self.res.field(name).map(|field| &field.kind) {
            Some(crate::schema::FieldType::File(_)) => crate::files::serve::csv_name(&value),
            _ => value,
        }
    }

    /// Encodes state rows: sidecars, projection, labels for the chunk, then CSV or JSON lines.
    async fn encode(&self, mut rows: Vec<Value>) -> BackroomResult<String> {
        let res = self.res.as_ref();
        // The precondition covers the whole visible state, before selecting or formatting cells.
        let mut versions = if self.with_version {
            let mut state = rows.clone();
            self.links.hide(&self.ctx, &mut state).await?;
            state
                .iter()
                .map(|row| Value::String(enforce::version(res, &self.ctx.actor, row)))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
        .into_iter();
        if !self.computed.is_empty() {
            res.store().fill_computed(&self.ctx, &mut rows, &self.computed).await?;
        }
        // Relation values per chunk, at most 500 parents per query.
        let truncated = if self.relations.is_empty() {
            crate::relations::read::Truncated::new()
        } else {
            self.relations.fill(&mut rows).await?
        };
        // Each row's truncated many fields, by the state row's key (projection may drop the key).
        let cut: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                row.get(res.id_field())
                    .and_then(enforce::key_text)
                    .and_then(|key| truncated.get(&key).cloned())
                    .unwrap_or_default()
            })
            .collect();
        // File columns become read values (CSV writes their names below).
        let mut rows = rows;
        self.links.hide(&self.ctx, &mut rows).await?;
        crate::files::read_values(&self.ctx, res, &mut rows).await;
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|row| enforce::project(res, &self.ctx.actor, row))
            .collect();
        let labels = enforce::lookup_labels(&self.ctx, &self.sources, &rows).await?;
        let many_labels = enforce::lookup_labels(&self.ctx, &self.many_sources, &rows).await?;
        let linked = |row: &Value, field: &str| -> Vec<(Value, Value)> {
            let by_id = many_labels.get(field);
            row.get(field)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|key| {
                    let label = enforce::key_text(key)
                        .and_then(|id| by_id.and_then(|by_id| by_id.get(&id)).cloned())
                        .filter(|label| !label.is_null())
                        .unwrap_or_else(|| key.clone());
                    (key.clone(), label)
                })
                .collect()
        };
        let label = |row: &Value, field: &str| {
            row.get(field)
                .and_then(enforce::key_text)
                .and_then(|id| labels.get(field).and_then(|by_id| by_id.get(&id)).cloned())
                .unwrap_or(Value::Null)
        };
        let mut out = String::new();
        for (row, cut) in rows.into_iter().zip(cut) {
            let is_many = |name: &String| self.many.contains(name);
            match self.format {
                ExportFormat::Csv => out.push_str(&enforce::csv_line(
                    self.columns
                        .iter()
                        .map(|name| {
                            if is_many(name) {
                                match row.get(name) {
                                    Some(_) => Value::String(many_cell(&linked(&row, name), cut.contains(name))),
                                    None => Value::Null,
                                }
                            } else {
                                self.cell(&row, name)
                            }
                        })
                        .chain(self.sources.iter().map(|source| label(&row, &source.field)))
                        .chain(versions.next()),
                )),
                ExportFormat::Jsonl => {
                    let mut line = serde_json::Map::new();
                    for name in &self.columns {
                        if is_many(name) {
                            if row.get(name).is_some() {
                                let items = linked(&row, name)
                                    .into_iter()
                                    .map(|(id, title)| serde_json::json!({ "id": id, "title": title }))
                                    .collect();
                                line.insert(name.clone(), Value::Array(items));
                                if cut.contains(name) {
                                    line.insert(format!("{name}_truncated"), Value::Bool(true));
                                }
                            }
                        } else if let Some(value) = row.get(name) {
                            line.insert(name.clone(), value.clone());
                        }
                    }
                    if !self.sources.is_empty() {
                        let row_labels: serde_json::Map<String, Value> = self
                            .sources
                            .iter()
                            .map(|source| (source.field.clone(), label(&row, &source.field)))
                            .collect();
                        line.insert(self.labels_key.clone(), Value::Object(row_labels));
                    }
                    if let Some(version) = versions.next() {
                        line.insert("_version".to_owned(), version);
                    }
                    out.push_str(&Value::Object(line).to_string());
                    out.push('\n');
                }
            }
        }
        Ok(out)
    }

    fn header(&self) -> Option<String> {
        (self.format == ExportFormat::Csv).then(|| {
            enforce::csv_line(
                self.columns
                    .iter()
                    .chain(&self.label_columns)
                    .map(|name| Value::String(name.clone()))
                    .chain(self.with_version.then(|| Value::String("_version".to_owned()))),
            )
        })
    }

    fn audit_entry(&self, outcome: Outcome, rows: u64) -> AuditEntry {
        AuditEntry::new("resource.exported", outcome)
            .resource(self.res.slug())
            .after(serde_json::json!({ "format": self.format.name(), "rows": rows }))
    }
}

/// A many field's CSV cell: its labels, each with `\` and `;` backslash-escaped, joined
/// with `"; "`, ending with `"; …"` when the value is truncated. The CSV writer then neutralizes a
/// formula prefix and quotes the cell.
fn many_cell(linked: &[(Value, Value)], truncated: bool) -> String {
    let mut parts: Vec<String> = linked
        .iter()
        .map(|(_, label)| {
            let text = match label {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            text.replace('\\', "\\\\").replace(';', "\\;")
        })
        .collect();
    if truncated {
        parts.push("…".to_owned());
    }
    parts.join("; ")
}

/// Reads at most `limit + 1` rows before anything is sent: more than `limit` is a `422` (not
/// audited, like any refused read); otherwise the fixed result is audited, then returned.
async fn bounded(plan: Plan, limit: u64, file_name: String) -> BackroomResult<Export> {
    let too_many = || {
        BackroomError::invalid_field(
            "filter",
            format!(
                "This export has more than {} rows; narrow the filter.",
                crate::tools::text::thousands(limit)
            ),
        )
    };
    if !plan.res.store().capabilities().paginate {
        return Err(BackroomError::invalid_field(
            "filter",
            "This resource can't bound an export; ask an admin to raise your export limit.",
        ));
    }
    let mut rows: Vec<Value> = Vec::new();
    let mut cursor = Cursor::Start;
    while !matches!(cursor, Cursor::Done) {
        let (chunk, next) = plan.read(&cursor).await?;
        rows.extend(chunk);
        if rows.len() as u64 > limit {
            return Err(too_many());
        }
        cursor = next;
    }
    let count = rows.len() as u64;
    let mut body = plan.header().unwrap_or_default();
    body.push_str(&plan.encode(rows).await?);
    audit::record(&plan.ctx, plan.audit_entry(Outcome::Ok, count)).await?;
    Ok(Export::Bounded {
        file_name,
        content_type: plan.format.content_type(),
        body: Bytes::from(body),
        rows: count,
    })
}

/// The stream's audit row: written once, at the end (`ok`) or on an error or a disconnect (`error`,
/// with the partial count).
struct AuditGuard {
    plan: Arc<Plan>,
    context: Option<Context>,
    rows: u64,
    done: bool,
}

impl AuditGuard {
    async fn finish(&mut self, outcome: Outcome) {
        if self.done {
            return;
        }
        self.done = true;
        let entry = self.plan.audit_entry(outcome, self.rows);
        if let Err(error) = in_context(self.context.as_ref(), audit::record(&self.plan.ctx, entry)).await {
            tracing::error!(%error, resource = self.plan.res.slug(), "backroom: the export's audit row failed");
        }
    }
}

impl Drop for AuditGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let plan = Arc::clone(&self.plan);
        let entry = plan.audit_entry(Outcome::Error, self.rows);
        let record = async move {
            if let Err(error) = audit::record(&plan.ctx, entry).await {
                tracing::error!(%error, resource = plan.res.slug(), "backroom: the export's audit row failed");
            }
        };
        match (tokio::runtime::Handle::try_current(), self.context.clone()) {
            (Ok(handle), Some(context)) => drop(handle.spawn(context.scope(record))),
            (Ok(handle), None) => drop(handle.spawn(record)),
            (Err(_), _) => tracing::error!("backroom: an interrupted export's audit row has no runtime to run on"),
        }
    }
}

async fn in_context<F: std::future::Future>(context: Option<&Context>, future: F) -> F::Output {
    match context {
        Some(context) => context.clone().scope(future).await,
        None => future.await,
    }
}

/// Streams every matching row in chunks, each read and encoded inside the captured laravel context
/// (`Download::try_stream` polls the body after the handler returns).
fn streamed(plan: Plan, file_name: String) -> Export {
    let content_type = plan.format.content_type();
    let plan = Arc::new(plan);
    let header = plan.header();
    let guard = AuditGuard {
        plan: Arc::clone(&plan),
        context: Context::current(),
        rows: 0,
        done: false,
    };
    let chunks = futures::stream::unfold((guard, Cursor::Start), |(mut guard, cursor)| async move {
        if matches!(cursor, Cursor::Done) {
            guard.finish(Outcome::Ok).await;
            return None;
        }
        let plan = Arc::clone(&guard.plan);
        let step = async {
            let (rows, next) = plan.read(&cursor).await?;
            let count = rows.len() as u64;
            let text = plan.encode(rows).await?;
            BackroomResult::Ok((text, count, next))
        };
        match in_context(guard.context.as_ref(), step).await {
            Ok((text, count, next)) => {
                guard.rows += count;
                Some((Ok(Bytes::from(text)), (guard, next)))
            }
            Err(error) => {
                guard.finish(Outcome::Error).await;
                Some((Err(error), (guard, Cursor::Done)))
            }
        }
    });
    // After an error the stream ends: the item after the error is `Done`, which finishes (a
    // no-op, already audited) and stops.
    let header = futures::stream::iter(header.map(|header| Ok(Bytes::from(header))));
    Export::Streamed {
        file_name,
        content_type,
        body: header.chain(chunks).boxed(),
    }
}
