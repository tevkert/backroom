//! What each column of a file is to an import: a field it writes, the match column, the record's
//! version, a column it ignores (and why), or one it refuses.
//!
//! A CSV file is classified once, from its header, before any row is read. A JSONL file has no
//! header, so each line's keys are classified the same way.

use std::collections::{BTreeMap, BTreeSet};

use crate::AdminContext;
use crate::context::{BackroomError, BackroomResult};
use crate::i18n::{Text, msg};
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, WriteOp};
use crate::security::{can_read_field, can_write_field_on};
use crate::wire::imports::{IgnoredColumn, IgnoredReason, ImportFormat, ImportMode};

use super::config::ImportConfig;

/// The errors file's own columns: a fixed file re-imports with them in place.
pub(crate) const ERROR_COLUMNS: [&str; 6] = [
    "_row",
    "_line",
    "_error_field",
    "_error_code",
    "_error_message",
    "_redacted",
];

/// The JSONL errors file's own keys.
pub(super) const ERROR_KEYS: [&str; 5] = ["_row", "_line", "_error", "_redacted", "_more"];

/// The `_error_code` of the CSV errors file's last line when it stopped early, and the JSONL
/// errors file's key on that line: a re-import skips that line.
pub(crate) const MORE: &str = "more";

/// The most ignored columns a report lists.
const IGNORED_MAX: usize = 256;

/// What one column (a CSV header cell, a JSONL key) is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A field the import writes. `matches`: it is also the match column.
    Field { name: String, matches: bool },
    /// The match column when it is the key, which an update never writes (`writes`: a create may).
    Key { writes: bool },
    /// An update's match column (when it isn't the key), which it reads and never writes.
    Match { name: String },
    /// `_version`, the record's version for an update.
    Version,
    /// A column the import reads past.
    Ignored(IgnoredReason),
    /// A column the import refuses, with the message.
    Refused(Text),
}

/// The actor's view of the resource's fields for one import: which it may write in the mode and
/// which it may read.
pub(crate) struct Fields<'a> {
    pub(super) rt: &'a crate::PanelRuntime,
    pub(super) config: &'a ImportConfig,
    aliases: BTreeMap<String, &'a str>,
    pub(super) padding: Vec<tokio::sync::OnceCell<bool>>,
    pub(super) lookups: BTreeSet<usize>,
    pub(crate) res: &'a dyn ErasedResource,
    pub(crate) mode: ImportMode,
    pub(crate) format: ImportFormat,
    pub(crate) key: String,
    pub(crate) match_on: Option<String>,
    writable: BTreeSet<String>,
    pub(super) readable: BTreeSet<String>,
    pub(super) renames: &'a BTreeMap<String, String>,
    /// A commit's: the columns are the ones its check wrote, whatever the actor may write now.
    frozen: Option<&'a super::request::Ticket>,
}

impl<'a> Fields<'a> {
    /// The fields as `ctx`'s actor may import them in `mode`. A commit passes the ticket with
    /// the columns its check wrote: it writes exactly those, so a column that became writable since
    /// stays ignored, and one the actor may no longer write still reaches the kernel, which
    /// denies it row by row.
    pub(crate) fn of(
        rt: &'a crate::PanelRuntime,
        res: &'a dyn ErasedResource,
        ctx: &AdminContext,
        config: &'a ImportConfig,
        (mode, format): (ImportMode, ImportFormat),
        renames: &'a BTreeMap<String, String>,
        frozen: Option<&'a super::request::Ticket>,
    ) -> Self {
        let actor = &ctx.actor;
        let ops: &[WriteOp] = match mode {
            ImportMode::Create => &[WriteOp::Create],
            ImportMode::Update => &[WriteOp::Update],
            _ => &[WriteOp::Create, WriteOp::Update],
        };
        let declared = config.columns.as_ref();
        let mut writable = BTreeSet::new();
        let mut readable = BTreeSet::new();
        for field in res.fields() {
            if can_read_field(actor, field) {
                readable.insert(field.name.clone());
            }
            let imports = importable(field)
                && declared.is_none_or(|columns| columns.contains(&field.name))
                && ops.iter().any(|op| can_write_field_on(actor, field, *op));
            if frozen.map_or(imports, |ticket| ticket.written.contains(&field.name)) {
                writable.insert(field.name.clone());
            }
        }
        let key = res.id_field().to_owned();
        let match_on = (mode != ImportMode::Create).then(|| config.match_field(&key).to_owned());
        let aliases = config
            .aliases
            .iter()
            .flat_map(|(dest, names)| {
                names
                    .iter()
                    .map(move |name| (super::binding::normalized(name), dest.as_str()))
            })
            .collect();
        let lookups = config
            .resolvers
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let f = res.field(&r.fk)?;
                let target = r.target(rt, res)?;
                (crate::relations::writable::readable_options(ctx, target, &r.lookup)
                    && readable.contains(&r.fk)
                    && crate::relations::writable::parent(f).is_none_or(|p| readable.contains(p)))
                .then_some(i)
            })
            .collect();
        Self {
            padding: config.resolvers.iter().map(|_| tokio::sync::OnceCell::new()).collect(),
            rt,
            config,
            aliases,
            lookups,
            res,
            mode,
            format,
            key,
            match_on,
            writable,
            readable,
            renames,
            frozen,
        }
    }

    /// The field a column names, after the request's `columns` map.
    pub(crate) fn renamed<'n>(&'n self, column: &'n str) -> &'n str {
        if let Some(dest) = self.renames.get(column) {
            return dest;
        }
        if self.aliases.is_empty()
            || self.field(column).is_some()
            || self.config.binding(column).is_some()
            || self.sidecar(column)
            || column == "_version"
        {
            return column;
        }
        self.aliases
            .get(&super::binding::normalized(column))
            .copied()
            .unwrap_or(column)
    }

    pub(super) fn alias(&self, key: &str) -> bool {
        !self.renames.contains_key(key) && self.renamed(key) != key
    }

    pub(super) fn bind(&self, key: &str, filled: bool) -> Slot {
        let name = self.renamed(key);
        let alias = self.alias(key);
        if let Some(ticket) = self.frozen {
            if ticket.mapping.as_ref().is_some_and(|m| m.refused(name, alias, filled)) {
                return Slot::Refused(msg!("import.not_a_field"));
            }
        } else if alias && !self.readable.contains(name) && self.config.binding(name).is_none() {
            return Slot::Refused(msg!("import.not_a_field"));
        }
        self.classify(name, filled)
    }

    pub(super) fn destination<'n>(&'n self, name: &'n str) -> &'n str {
        self.config
            .binding(name)
            .map_or(name, |index| self.config.resolvers[index].fk.as_str())
    }

    pub(super) fn lookup_field(&self, index: usize) -> Option<&FieldDef> {
        let r = &self.config.resolvers[index];
        r.target(self.rt, self.res)?.field(&r.lookup)
    }

    pub(super) fn echo_lookup(&self, ctx: &AdminContext, name: &str) -> bool {
        self.config.binding(name).is_none_or(|i| {
            let r = &self.config.resolvers[i];
            self.lookups.contains(&i)
                && r.target(self.rt, self.res)
                    .is_some_and(|target| crate::relations::writable::readable_options(ctx, target, &r.lookup))
                && self
                    .field(&r.fk)
                    .and_then(crate::relations::writable::parent)
                    .is_none_or(|p| self.field(p).is_some_and(|f| can_read_field(&ctx.actor, f)))
                && super::rows::echoes(ctx, self.lookup_field(i))
        })
    }

    /// The field `name` names.
    pub(crate) fn field(&self, name: &str) -> Option<&'a FieldDef> {
        self.res.field(name)
    }

    /// What column `name` (already renamed) is. `filled`: whether it holds a value (a CSV key
    /// column: whether any of its cells does).
    pub(crate) fn classify(&self, name: &str, filled: bool) -> Slot {
        if let Some(i) = self.config.binding(name) {
            let fk = &self.config.resolvers[i].fk;
            if self.frozen.is_none() && !self.lookups.contains(&i) {
                return Slot::Refused(msg!("import.not_a_field"));
            }
            return if self.writable.contains(fk) {
                Slot::Field {
                    name: fk.clone(),
                    matches: false,
                }
            } else {
                Slot::Ignored(IgnoredReason::ReadOnly)
            };
        }
        if self.sidecar(name) {
            return Slot::Ignored(IgnoredReason::Sidecar);
        }
        if name == "_version" {
            return match self.mode {
                ImportMode::Create => Slot::Ignored(IgnoredReason::Version),
                _ => Slot::Version,
            };
        }
        if name == self.key {
            // A create sets the key from the cell; an update never writes it.
            let writes = self.mode != ImportMode::Update && self.writes_on(name, WriteOp::Create);
            if self.match_on.as_deref() == Some(name) {
                return Slot::Key { writes };
            }
            if !filled {
                return Slot::Ignored(IgnoredReason::Key);
            }
        }
        // An update never writes its match column: it only matches.
        if (self.mode == ImportMode::Update
            || (self.mode == ImportMode::Upsert && !self.writes_on(name, WriteOp::Create)))
            && self.match_on.as_deref() == Some(name)
            && (self.readable.contains(name) || self.frozen.is_some())
        {
            return Slot::Match { name: name.to_owned() };
        }
        if self.writable.contains(name) {
            let field = self.res.field(name);
            if self.format == ImportFormat::Csv && field.is_some_and(|field| takes_json(&field.kind)) {
                return Slot::Refused(msg!("import.use_jsonl"));
            }
            return Slot::Field {
                name: name.to_owned(),
                matches: self.match_on.as_deref() == Some(name),
            };
        }
        if self.readable.contains(name) || (self.frozen.is_some() && self.res.field(name).is_some()) {
            return Slot::Ignored(IgnoredReason::ReadOnly);
        }
        // One message for a column that names no field and one the actor can't read: no oracle.
        Slot::Refused(msg!("import.not_a_field"))
    }

    /// Whether a row's `op` sends column `name`: a field the import writes that the declaration
    /// lets `op` write (`read_only_on_update`, `hide_on_create`, `hide_on_update` name one op).
    /// The actor's roles aren't asked again: a field they no longer may write reaches the kernel,
    /// which denies it.
    pub(crate) fn writes_on(&self, name: &str, op: WriteOp) -> bool {
        self.writable.contains(name) && self.res.field(name).is_some_and(|field| op_allows(field, op))
    }

    /// Whether a row that matches nothing may become a create: a create writes the match value,
    /// or the record it makes would never match the row again.
    pub(crate) fn creates_match(&self) -> bool {
        self.match_on
            .as_deref()
            .is_none_or(|name| self.writes_on(name, WriteOp::Create))
    }

    /// An export sidecar or one of the errors file's columns, when it isn't a field itself.
    fn sidecar(&self, name: &str) -> bool {
        if self.res.field(name).is_some() {
            return false;
        }
        if ERROR_COLUMNS.contains(&name) || ERROR_KEYS.contains(&name) || name == "_labels" {
            return true;
        }
        // Only a field the actor may read has a sidecar: one it can't read is no field to it, so
        // its sidecar is refused like any unknown column.
        let readable = |field: &&FieldDef| self.readable.contains(&field.name);
        let bare = name.trim_start_matches('_');
        let label_of = bare.strip_suffix("_label").and_then(|field| self.res.field(field));
        if label_of
            .filter(readable)
            .is_some_and(|field| matches!(field.kind, FieldType::Relation(_)))
        {
            return true;
        }
        let truncated_of = name.strip_suffix("_truncated").and_then(|field| self.res.field(field));
        truncated_of
            .filter(readable)
            .is_some_and(|field| matches!(field.kind, FieldType::Many(_)))
    }
}

/// Whether an import may write `field` at all: a plain stored column.
pub(crate) fn importable(field: &FieldDef) -> bool {
    !(field.computed
        || field.read_only
        || field.is_relation_derived()
        || matches!(field.kind, FieldType::Many(_) | FieldType::File(_)))
}

/// Whether the declaration lets `op` write `field`, whoever the actor is.
pub(crate) const fn op_allows(field: &FieldDef, op: WriteOp) -> bool {
    !field.hidden_on(op) && !(matches!(op, WriteOp::Update) && field.read_only_on_update)
}

/// Whether `kind` takes a JSON value (CSV can't carry one).
pub(super) fn takes_json(kind: &FieldType) -> bool {
    matches!(kind, FieldType::RawJson) || kind.is_shaped()
}

/// A CSV file's columns, classified from its header.
#[derive(Debug)]
pub(crate) struct Header {
    /// The header's columns after the `columns` map, in the file's order.
    pub(crate) names: Vec<String>,
    pub(super) echo_names: Vec<String>,
    /// What each is.
    pub(crate) slots: Vec<Slot>,
    /// The fields written, in the header's order.
    pub(crate) columns: Vec<String>,
    /// The ignored columns.
    pub(crate) ignored: Vec<IgnoredColumn>,
    /// The column of the errors file's `_error_code`, for its last line.
    pub(crate) error_code: Option<usize>,
}

impl Header {
    /// Classifies a CSV header. `key_filled`: whether any cell of the key's column holds a value.
    ///
    /// # Errors
    ///
    /// `422` naming every refused column, a duplicate or empty header, too many columns, or a
    /// missing match column.
    pub(crate) fn classify(fields: &Fields<'_>, cells: &[String], key_filled: bool) -> BackroomResult<Self> {
        let mut refused: BTreeMap<String, Vec<Text>> = BTreeMap::new();
        if cells.len() > super::MAX_COLUMNS {
            refused
                .entry("file".to_owned())
                .or_default()
                .push(msg!("import.too_many_columns", count = super::MAX_COLUMNS));
            return Err(invalid(refused));
        }
        let names: Vec<String> = cells.iter().map(|cell| fields.renamed(cell).to_owned()).collect();
        let mut seen = BTreeSet::new();
        let mut slots = Vec::with_capacity(names.len());
        let mut columns = Vec::new();
        let mut ignored = Vec::new();
        let mut matched = false;
        for (cell, name) in cells.iter().zip(&names) {
            if name.is_empty() {
                refused
                    .entry("file".to_owned())
                    .or_default()
                    .push(msg!("import.empty_header"));
                slots.push(Slot::Refused(msg!("import.empty_header")));
                continue;
            }
            let slot = fields.bind(cell, name != &fields.key || key_filled);
            // Comparing a refused alias with its destination would reveal
            // which hidden field, if any, the spelling names.
            let identity = match slot {
                Slot::Refused(_) => (true, cell.as_str()),
                _ => (false, fields.destination(name)),
            };
            if !seen.insert(identity) {
                refused
                    .entry(cell.clone())
                    .or_default()
                    .push(msg!("import.duplicate_header"));
                slots.push(Slot::Refused(msg!("import.duplicate_header")));
                continue;
            }
            match &slot {
                Slot::Field { name, matches } => {
                    matched |= *matches;
                    columns.push(name.clone());
                }
                Slot::Key { writes } => {
                    matched = true;
                    // A key a create sets is a written column: approvers see it, and the commit
                    // writes it because its check did.
                    if *writes {
                        columns.push(fields.key.clone());
                    }
                }
                Slot::Match { .. } => matched = true,
                Slot::Ignored(reason) => {
                    if ignored.len() < IGNORED_MAX {
                        ignored.push(IgnoredColumn {
                            column: cell.clone(),
                            reason: *reason,
                        });
                    }
                }
                Slot::Refused(message) => refused.entry(cell.clone()).or_default().push(message.clone()),
                Slot::Version => {}
            }
            slots.push(slot);
        }
        if let Some(match_on) = &fields.match_on
            && !matched
        {
            refused
                .entry(match_on.clone())
                .or_default()
                .push(msg!("import.match_missing", column = match_on.clone()));
        }
        if !refused.is_empty() {
            return Err(invalid(refused));
        }
        let error_code = names.iter().position(|name| name == "_error_code");
        let echo_names = cells
            .iter()
            .zip(&names)
            .map(|(key, name)| {
                if fields.alias(key) || fields.config.binding(name).is_some() {
                    key.clone()
                } else {
                    name.clone()
                }
            })
            .collect();
        Ok(Self {
            echo_names,
            names,
            slots,
            columns,
            ignored,
            error_code,
        })
    }

    /// Whether a record is the errors file's "more errors" line, which an import skips.
    pub(crate) fn is_more(&self, cells: &[String]) -> bool {
        self.error_code
            .and_then(|at| cells.get(at))
            .is_some_and(|code| code == MORE)
    }
}

/// The `422` naming refused columns.
fn invalid(fields: BTreeMap<String, Vec<Text>>) -> BackroomError {
    BackroomError::Validation {
        message: msg!("error.validation_failed"),
        fields,
    }
}

/// The ignored keys and written fields a JSONL file showed, in the order first seen.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    pub(crate) columns: Vec<String>,
    pub(crate) ignored: Vec<IgnoredColumn>,
    names: BTreeSet<String>,
}

impl Seen {
    /// Notes a JSONL key, the field it names (`name`, after the request's `columns` map) and
    /// what it was.
    pub(crate) fn note(&mut self, key: &str, name: &str, slot: &Slot) {
        match slot {
            Slot::Field { name, .. } if self.names.insert(name.clone()) => self.columns.push(name.clone()),
            Slot::Key { writes: true } if self.names.insert(name.to_owned()) => self.columns.push(name.to_owned()),
            Slot::Ignored(reason) if self.ignored.len() < IGNORED_MAX && self.names.insert(format!("\0{key}")) => {
                self.ignored.push(IgnoredColumn {
                    column: key.to_owned(),
                    reason: *reason,
                });
            }
            _ => {}
        }
    }
}
