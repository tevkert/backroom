//! How a resource declares imports: [`ImportConfig`] and its builder, the format and mode sets,
//! and the boot rules.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use laravel::model::Column;

use crate::action::QueueSpec;
use crate::context::{AdminContext, BackroomResult};
use crate::security::Op;
use crate::wire::imports::{ImportFormat, ImportMode, ImportSummary};

/// The formats an import accepts: a set of [`ImportFormats::CSV`] and [`ImportFormats::JSONL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportFormats(u8);

impl ImportFormats {
    /// RFC 4180 CSV with a header (`.csv`).
    pub const CSV: Self = Self(1);
    /// One JSON object per line (`.jsonl`).
    pub const JSONL: Self = Self(2);

    /// Whether every format in `other` is in `self`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) const fn has(self, format: ImportFormat) -> bool {
        match format {
            ImportFormat::Csv => self.contains(Self::CSV),
            ImportFormat::Jsonl => self.contains(Self::JSONL),
        }
    }

    /// The formats, in a fixed order.
    pub(crate) fn list(self) -> Vec<ImportFormat> {
        [ImportFormat::Csv, ImportFormat::Jsonl]
            .into_iter()
            .filter(|format| self.has(*format))
            .collect()
    }
}

impl std::ops::BitOr for ImportFormats {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl Default for ImportFormats {
    fn default() -> Self {
        Self::CSV | Self::JSONL
    }
}

/// The modes an import offers: a set of [`ImportModes::CREATE`], [`ImportModes::UPDATE`] and
/// [`ImportModes::UPSERT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportModes(u8);

impl ImportModes {
    /// Every row creates a record.
    pub const CREATE: Self = Self(1);
    /// Every row updates the record it matches (never creates).
    pub const UPDATE: Self = Self(2);
    /// A row updates the record it matches, or creates one.
    pub const UPSERT: Self = Self(4);

    /// Whether every mode in `other` is in `self`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) const fn has(self, mode: ImportMode) -> bool {
        match mode {
            ImportMode::Create => self.contains(Self::CREATE),
            ImportMode::Update => self.contains(Self::UPDATE),
            ImportMode::Upsert => self.contains(Self::UPSERT),
        }
    }

    /// The modes, in a fixed order.
    pub(crate) fn list(self) -> Vec<ImportMode> {
        [ImportMode::Create, ImportMode::Update, ImportMode::Upsert]
            .into_iter()
            .filter(|mode| self.has(*mode))
            .collect()
    }

    /// Whether a mode needs a match column (an update or an upsert).
    pub(crate) const fn matches(self) -> bool {
        self.0 & (Self::UPDATE.0 | Self::UPSERT.0) != 0
    }

    /// Whether a mode creates (a create or an upsert).
    pub(crate) const fn creates(self) -> bool {
        self.0 & (Self::CREATE.0 | Self::UPSERT.0) != 0
    }
}

impl std::ops::BitOr for ImportModes {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl Default for ImportModes {
    fn default() -> Self {
        Self::CREATE
    }
}

/// The operations a mode writes with.
pub(crate) fn mode_ops(mode: ImportMode) -> &'static [Op] {
    match mode {
        ImportMode::Create => &[Op::Create],
        ImportMode::Update => &[Op::Update],
        ImportMode::Upsert => &[Op::Create, Op::Update],
    }
}

/// Which of the two kernel import actions an action is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportStage {
    /// `@import_check`: reads the file and dry-runs every row.
    Check,
    /// `@import`: commits a check.
    Commit,
}

/// The name of the check action.
pub const CHECK: &str = "@import_check";
/// The name of the commit action.
pub const COMMIT: &str = "@import";
/// The upload input of the check action.
pub(crate) const FILE_INPUT: &str = "file";

/// `after_import`'s erased form.
pub(crate) type AfterImportFn =
    Arc<dyn Fn(AdminContext, ImportSummary) -> BoxFuture<'static, BackroomResult<()>> + Send + Sync>;

/// One column of the resource, by name: a typed column (`Order::number`) or its name.
pub trait ImportColumn {
    /// The column's name.
    fn import_column(self) -> String;
}

impl ImportColumn for &str {
    fn import_column(self) -> String {
        self.to_owned()
    }
}

impl ImportColumn for String {
    fn import_column(self) -> String {
        self
    }
}

impl<M, T> ImportColumn for Column<M, T> {
    fn import_column(self) -> String {
        self.name().to_owned()
    }
}

/// Columns of the resource: a typed column, a tuple of them, or names.
pub trait ImportColumns {
    /// The columns' names.
    fn import_columns(self) -> Vec<String>;
}

impl<M, T> ImportColumns for Column<M, T> {
    fn import_columns(self) -> Vec<String> {
        vec![self.name().to_owned()]
    }
}

impl<const N: usize> ImportColumns for [&str; N] {
    fn import_columns(self) -> Vec<String> {
        self.iter().map(|name| (*name).to_owned()).collect()
    }
}

impl ImportColumns for Vec<&str> {
    fn import_columns(self) -> Vec<String> {
        self.into_iter().map(str::to_owned).collect()
    }
}

impl ImportColumns for Vec<String> {
    fn import_columns(self) -> Vec<String> {
        self
    }
}

macro_rules! import_column_tuples {
    ($($name:ident: $ty:ident),+) => {
        impl<M, $($ty),+> ImportColumns for ($(Column<M, $ty>,)+) {
            fn import_columns(self) -> Vec<String> {
                let ($($name,)+) = self;
                vec![$($name.name().to_owned()),+]
            }
        }
    };
}

import_column_tuples!(a: A, b: B);
import_column_tuples!(a: A, b: B, c: C);
import_column_tuples!(a: A, b: B, c: C, d: D);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K);
import_column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L);

const MIB: u64 = 1024 * 1024;

/// A resource's import declaration (`o.import(|i| …)` on a model resource; built with
/// [`ImportConfig::new`] and returned from `ErasedResource::import_config` on a custom one, which
/// also appends [`actions`](crate::import::actions) to its actions).
///
/// Imports write through the same kernel as a single create or update: policies, scopes, field
/// gates, rules, hooks and audit. A policy gates them only through `Op::Create` / `Op::Update` and
/// [`roles`](Self::roles); it is never asked about `Op::Action("@import")`.
#[derive(Clone)]
#[non_exhaustive]
pub struct ImportConfig {
    pub(crate) formats: ImportFormats,
    pub(crate) modes: ImportModes,
    pub(crate) match_on: Option<String>,
    pub(crate) columns: Option<Vec<String>>,
    pub(super) aliases: Vec<(String, Vec<String>)>,
    pub(super) resolvers: Vec<super::binding::Resolver>,
    pub(crate) max_rows: u64,
    pub(crate) max_size: u64,
    pub(crate) chunk: u64,
    pub(crate) max_errors: u64,
    pub(crate) max_denied: u64,
    pub(crate) approval_above: Option<(u64, Vec<String>)>,
    pub(crate) roles: Vec<String>,
    pub(crate) queue: Option<QueueSpec>,
    pub(crate) check_ttl: Duration,
    pub(crate) after_import: Option<AfterImportFn>,
    pub(crate) after_import_timeout: Duration,
    pub(crate) human_only: bool,
    /// `agents_max_rows(..)`; `None` is [`AGENTS_MAX_ROWS`](Self::AGENTS_MAX_ROWS), or `max_rows`
    /// when that is less.
    pub(crate) agents_max_rows: Option<u64>,
}

impl std::fmt::Debug for ImportConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportConfig")
            .field("formats", &self.formats)
            .field("modes", &self.modes)
            .field("match_on", &self.match_on)
            .field("columns", &self.columns)
            .field("max_rows", &self.max_rows)
            .field("max_size", &self.max_size)
            .field("chunk", &self.chunk)
            .field("max_errors", &self.max_errors)
            .field("max_denied", &self.max_denied)
            .field("approval_above", &self.approval_above)
            .field("roles", &self.roles)
            .field("queue", &self.queue)
            .field("check_ttl", &self.check_ttl)
            .field("after_import", &self.after_import.is_some())
            .field("after_import_timeout", &self.after_import_timeout)
            .field("human_only", &self.human_only)
            .field("agents_max_rows", &self.agents_max_rows)
            .finish()
    }
}

impl Default for ImportConfig {
    fn default() -> Self {
        Self {
            formats: ImportFormats::default(),
            modes: ImportModes::default(),
            match_on: None,
            columns: None,
            aliases: Vec::new(),
            resolvers: Vec::new(),
            max_rows: 10_000,
            max_size: 20 * MIB,
            chunk: 100,
            max_errors: 1_000,
            max_denied: 20,
            approval_above: None,
            roles: Vec::new(),
            queue: None,
            check_ttl: Duration::from_secs(24 * 3600),
            after_import: None,
            after_import_timeout: Duration::from_secs(300),
            human_only: false,
            agents_max_rows: None,
        }
    }
}

impl ImportConfig {
    /// Every column the import's settings name: its columns, match column, aliases and lookups.
    pub(crate) fn named_columns(&self) -> Vec<&str> {
        let mut named: Vec<&str> = self.columns.iter().flatten().map(String::as_str).collect();
        named.extend(self.match_on.as_deref());
        named.extend(self.aliases.iter().map(|(column, _)| column.as_str()));
        named.extend(self.resolvers.iter().map(|resolver| resolver.fk.as_str()));
        named
    }

    /// The most rows an agent's file may hold unless [`agents_max_rows`](Self::agents_max_rows)
    /// says otherwise.
    pub(crate) const AGENTS_MAX_ROWS: u64 = 1_000;

    /// The most rows a file may hold, ever.
    pub const MAX_ROWS: u64 = 1_000_000;
    /// The smallest and largest chunk.
    pub const CHUNKS: std::ops::RangeInclusive<u64> = 10..=1_000;
    /// The shortest and longest check TTL.
    pub const CHECK_TTLS: std::ops::RangeInclusive<Duration> =
        Duration::from_secs(300)..=Duration::from_secs(7 * 24 * 3600);
    /// The shortest and longest `after_import` bound.
    pub const AFTER_IMPORT_TIMEOUTS: std::ops::RangeInclusive<Duration> =
        Duration::from_secs(1)..=Duration::from_secs(30 * 60);
    /// A queued import's default timeout, in seconds.
    pub const DEFAULT_TIMEOUT: u64 = 3600;

    /// The defaults: CSV and JSONL, create only, matched on the key, every writable column,
    /// 10 000 rows, 20 MiB, chunks of 100, at most 1 000 row errors and 20 denied rows, no
    /// approval, anyone the policies admit (people only), a 1-hour run, and 24 hours between the
    /// check and its commit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The formats it accepts (default: CSV and JSONL).
    pub fn formats(&mut self, formats: ImportFormats) -> &mut Self {
        self.formats = formats;
        self
    }

    /// The modes it offers (default: create).
    pub fn modes(&mut self, modes: ImportModes) -> &mut Self {
        self.modes = modes;
        self
    }

    /// The field rows are matched on in update and upsert modes (default: the key). It must be
    /// the key or a filterable field with a `unique` rule.
    pub fn match_on(&mut self, column: impl ImportColumn) -> &mut Self {
        self.match_on = Some(column.import_column());
        self
    }

    /// The fields a file may write: an allow-list on top of the requester's write gates, never a
    /// grant (default: every field the requester may write).
    pub fn columns(&mut self, columns: impl ImportColumns) -> &mut Self {
        self.columns = Some(columns.import_columns());
        self
    }

    /// Additional headers for a field. Bind lookup aliases to `foreign_key.column`
    /// explicitly. An alias of the foreign key itself always names the raw id.
    pub fn alias<S: Into<String>>(
        &mut self,
        field: impl ImportColumn,
        names: impl IntoIterator<Item = S>,
    ) -> &mut Self {
        self.aliases
            .push((field.import_column(), names.into_iter().map(Into::into).collect()));
        self
    }

    /// Accept `foreign_key.column` as a lookup in the related rows eligible for this write.
    pub fn resolve<M: 'static, T>(&mut self, fk: impl ImportColumn, lookup: Column<M, T>) -> &mut Self {
        let fk = fk.import_column();
        let lookup = lookup.import_column();
        self.resolvers.push(super::binding::Resolver {
            header: format!("{fk}.{lookup}"),
            fk,
            lookup,
            model: std::any::TypeId::of::<M>(),
        });
        self
    }

    /// The most data rows a file may hold (default 10 000; at most 1 000 000).
    pub fn max_rows(&mut self, rows: u64) -> &mut Self {
        self.max_rows = rows;
        self
    }

    /// The largest file, in bytes (default 20 MiB; at most 2 GiB).
    pub fn max_size(&mut self, bytes: u64) -> &mut Self {
        self.max_size = bytes;
        self
    }

    /// Rows per committed chunk (default 100; 10 to 1 000).
    pub fn chunk(&mut self, rows: u64) -> &mut Self {
        self.chunk = rows;
        self
    }

    /// The commit stops once this many rows failed (default 1 000).
    pub fn max_errors(&mut self, rows: u64) -> &mut Self {
        self.max_errors = rows;
        self
    }

    /// The commit stops once this many rows were denied (default 20).
    pub fn max_denied(&mut self, rows: u64) -> &mut Self {
        self.max_denied = rows;
        self
    }

    /// A commit that may write more than `rows` rows waits for an approval by one of `roles`.
    /// The count is the rows the file can still write (its rows less those it refuses by
    /// itself), not the rows that were valid at check time, and the commit never writes more
    /// than was approved.
    pub fn approval_above<S: Into<String>>(&mut self, rows: u64, roles: impl IntoIterator<Item = S>) -> &mut Self {
        self.approval_above = Some((rows, roles.into_iter().map(Into::into).collect()));
        self
    }

    /// Who may import (default: anyone the resource's policies let create or update).
    pub fn roles<S: Into<String>>(&mut self, roles: impl IntoIterator<Item = S>) -> &mut Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// The queue both runs use (default: the panel's run queue, a 1-hour timeout).
    pub fn queue(&mut self, spec: QueueSpec) -> &mut Self {
        self.queue = Some(spec);
        self
    }

    /// How long after a check finished its commit may be requested (default 24 hours; 5 minutes
    /// to 7 days). An approval keeps the check's file for as long as it is pending.
    pub fn check_ttl(&mut self, ttl: Duration) -> &mut Self {
        self.check_ttl = ttl;
        self
    }

    /// Runs once after a commit's last chunk, outside any transaction, with its summary: after a
    /// commit that ended normally, stopped on a limit, or was cancelled; never after a lost
    /// worker, a timeout or a commit whose outcome is unknown. Its error doesn't change the
    /// run's status (rows have committed); the summary says `after_import: "failed"`.
    pub fn after_import<F, Fut>(&mut self, hook: F) -> &mut Self
    where
        F: Fn(AdminContext, ImportSummary) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = BackroomResult<()>> + Send + 'static,
    {
        self.after_import = Some(Arc::new(move |ctx, summary| Box::pin(hook(ctx, summary))));
        self
    }

    /// How long `after_import` may run (default 5 minutes; 1 second to 30 minutes). Past it, the
    /// hook is dropped and the summary says `after_import: "timed_out"`; the run's status stays.
    pub fn after_import_timeout(&mut self, timeout: Duration) -> &mut Self {
        self.after_import_timeout = timeout;
        self
    }

    /// Keeps the import to people: agents and services can neither check nor commit one.
    pub fn human_only(&mut self) -> &mut Self {
        self.human_only = true;
        self
    }

    /// The most rows an agent's file may hold (1 to `max_rows`; default 1 000, or `max_rows` when
    /// that is less).
    pub fn agents_max_rows(&mut self, rows: u64) -> &mut Self {
        self.agents_max_rows = Some(rows);
        self
    }

    /// The queue spec both runs use.
    pub(crate) fn queue_spec(&self) -> QueueSpec {
        self.queue
            .unwrap_or_else(|| QueueSpec::new().timeout(Self::DEFAULT_TIMEOUT))
    }

    /// The field rows are matched on, with `key` as the default.
    pub(crate) fn match_field<'a>(&'a self, key: &'a str) -> &'a str {
        self.match_on.as_deref().unwrap_or(key)
    }

    /// The most rows `ctx`'s actor's file may hold.
    pub(crate) fn rows_for(&self, ctx: &AdminContext) -> u64 {
        self.rows_for_kind(ctx.actor.kind)
    }

    /// The most rows an agent's file may hold.
    pub(crate) fn agent_rows(&self) -> u64 {
        self.agents_max_rows.unwrap_or(Self::AGENTS_MAX_ROWS).min(self.max_rows)
    }

    pub(crate) fn rows_for_kind(&self, kind: crate::context::ActorKind) -> u64 {
        if kind == crate::context::ActorKind::Human {
            self.max_rows
        } else {
            self.agent_rows()
        }
    }

    /// The configuration problems, each naming the option or the column.
    pub(crate) fn problems(&self, res: &dyn crate::resource::ErasedResource) -> Vec<String> {
        super::boot::problems(self, res)
    }
}
