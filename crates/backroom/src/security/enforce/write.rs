//! Creating and updating records: the locked write pipeline, the dry runs, and the writes on stores
//! that aren't atomic.

use super::*;
use crate::security::dry_run::Origins;

/// A created or updated record and its new version.
///
/// When the committed record fails the actor's fresh `Get`, the reply is the
/// "saved, no data" receipt ([`Written::saved_without_data`]), serialized as exactly
/// `{"saved": true, "id": null, "data": null}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// The record, projected for the actor, with its relation values.
    pub data: Value,
    /// The record's version for the actor: of the state row, never of a relation value.
    pub version: String,
    /// Relation labels for `data`, by field and key.
    pub labels: Labels,
    /// The per-viewer relation affordances, by many field, as on [`RecordResponse`].
    pub relations: std::collections::BTreeMap<String, Value>,
    /// The many fields with more than `max_items` visible keys.
    pub truncated: Vec<String>,
    /// The full link map of the written record (field links and detail record links),
    /// built from the row authorized for the reply, always serialized, `{}` when no link qualifies.
    pub links: crate::link::Links,
    /// The record's inline child rows, by inline field the actor reads (every write reply carries
    /// them, whether or not the write changed them).
    pub inline: std::collections::BTreeMap<String, crate::wire::records::InlineRows>,
    /// The write committed, but the actor may no longer read the record.
    saved_without_data: bool,
    /// A keyed create's retry answered from the ledger: nothing was written by this call.
    replayed: bool,
}

// --- The "saved, no data" receipt --------------------------------------------------

impl serde::Serialize for Written {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.saved_without_data {
            return crate::wire::records::SavedWithoutData {
                saved: true,
                id: (),
                data: (),
            }
            .serialize(serializer);
        }
        crate::wire::records::WrittenRecord {
            data: &self.data,
            version: &self.version,
            labels: &self.labels,
            relations: &self.relations,
            truncated: &self.truncated,
            links: &self.links,
            inline: &self.inline,
        }
        .serialize(serializer)
    }
}

impl Written {
    /// The "saved, no data" receipt of a committed write whose record the actor may no longer read
    /// (its final row failed a fresh `Get`): no value of the record, no version.
    #[must_use]
    pub fn saved_without_data() -> Self {
        Self {
            data: Value::Null,
            version: String::new(),
            labels: Labels::new(),
            relations: std::collections::BTreeMap::new(),
            truncated: Vec::new(),
            links: crate::link::Links::new(),
            inline: std::collections::BTreeMap::new(),
            saved_without_data: true,
            replayed: false,
        }
    }

    /// Whether this is the "saved, no data" receipt.
    #[must_use]
    pub const fn is_saved_without_data(&self) -> bool {
        self.saved_without_data
    }

    /// Whether this answers a retry of a keyed create from its receipt: the record was created
    /// by the first request with the key, and nothing ran again (HTTP answers it with
    /// `Backroom-Replayed: true`). The body is the record as the actor reads it now.
    #[must_use]
    pub const fn is_replayed(&self) -> bool {
        self.replayed
    }

    const fn into_replayed(mut self) -> Self {
        self.replayed = true;
        self
    }
}

impl Written {
    fn new(res: &dyn ErasedResource, actor: &Actor, row: Value) -> Self {
        let data = project(res, actor, row);
        let version = projected_version(res, &data);
        Self {
            data,
            version,
            labels: Labels::new(),
            relations: std::collections::BTreeMap::new(),
            truncated: Vec::new(),
            links: crate::link::Links::new(),
            inline: std::collections::BTreeMap::new(),
            saved_without_data: false,
            replayed: false,
        }
    }

    /// The reply of a committed write: the version from the projected state row, then
    /// the relation values, labels and truncation. A failure to read those after the commit leaves
    /// them out (logged): the write itself succeeded.
    async fn reply(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource, row: Value) -> Self {
        #[cfg(feature = "testing")]
        crate::testing::write_step(crate::testing::WriteStep::Reply);
        let mut visible = row.clone();
        let guard = crate::tenancy::LinkGuard::new(rt, ctx, res);
        if let Err(error) = guard.hide(ctx, std::slice::from_mut(&mut visible)).await {
            tracing::warn!(resource = res.slug(), %error, "backroom: a write reply's links couldn't be checked");
            guard.hide_all(&mut visible);
        }
        let mut written = Self::new(res, &ctx.actor, visible.clone());
        // Hash stored file keys before converting them to read values.
        if crate::files::write::has_files(res) {
            crate::files::read_values(ctx, res, std::slice::from_mut(&mut visible)).await;
            written.data = project(res, &ctx.actor, visible);
        }
        // Build links from the authorized row to avoid another read.
        written.links = crate::link::links(
            rt,
            ctx,
            res,
            std::slice::from_ref(&row),
            None,
            crate::link::LinkPlacement::Detail,
        )
        .await
        .unwrap_or_default();
        match super::inline::inline_replies(rt, ctx, res, &row, None).await {
            Ok(inline) => written.inline = inline,
            Err(error) => {
                tracing::warn!(resource = res.slug(), %error, "backroom: a write reply's inline rows couldn't be read");
            }
        }
        if let Err(error) = crate::relations::enrich_written(rt, ctx, res, row, &mut written).await {
            tracing::warn!(resource = res.slug(), %error, "backroom: a write reply's relation values couldn't be read");
        }
        written
    }
}

// --- The locked write pipeline -----------------------------------------------------

/// The caller's guard: awaited in every attempt of a locked
/// write, after authorization and the locked read, with the locked `before` (`None` on create), before
/// the version check. Any `Err` ends the write, without a retry (`Busy` included).
pub(crate) type WriteGuard = dyn for<'a> Fn(&'a AdminContext, Option<&'a Value>) -> futures::future::BoxFuture<'a, BackroomResult<()>>
    + Send
    + Sync;

/// What a typed guard answers: go on with the write, or end the attempt with nothing written and
/// `S` as its answer. The plain [`WriteGuard`] can't skip (`S` is `Infallible`), so only the
/// entries that take a typed guard ever see a skip.
pub(crate) enum Verdict<S> {
    /// Write.
    Proceed,
    /// Write nothing; the attempt answers `S`.
    Skip(S),
}

/// A guard that may skip the write (`Verdict::Skip`), with the same place in the pipeline as
/// [`WriteGuard`].
pub(crate) type Guard<'g, S> = dyn for<'a> Fn(&'a AdminContext, Option<&'a Value>) -> futures::future::BoxFuture<'a, BackroomResult<Verdict<S>>>
    + Send
    + Sync
    + 'g;

/// A plain guard, as a typed guard that never skips.
fn plain(guard: &WriteGuard) -> Box<Guard<'_, std::convert::Infallible>> {
    Box::new(move |ctx, before| {
        let checked = guard(ctx, before);
        Box::pin(async move { checked.await.map(|()| Verdict::Proceed) })
    })
}
/// Creates a record. A resource with an [`AtomicStore`](crate::resource::AtomicStore) takes the
/// locked write pipeline: in one transaction per attempt, the policy, the write gates,
/// the field and relation checks, server values, record rules (`unique`), the `validate` hook, the
/// store write, the relation deltas, the `after_create` hook, the final re-read with its scope
/// check, and the audit row. Any other store keeps the unlocked order: the refusal rule, server
/// values and the required check first, then the rest in one transaction.
///
/// # Errors
///
/// The write's refusal, a validation error, or the store's error.
pub async fn create(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, data: Row) -> BackroomResult<Written> {
    create_with_guard(rt, ctx, slug, data, None).await
}

/// [`create`] with an idempotency key (`None`: [`create`] itself). The first request with `key`
/// creates the record and claims the key in the same transaction; a retry with the same key and
/// the same `data` answers that record as the actor may read it now ([`Written::is_replayed`]),
/// writing nothing, running no hook and charging no guardrail budget. The caller is authorized
/// before the key is looked up. Only a resource with an
/// [`AtomicStore`](crate::resource::AtomicStore) takes a key.
///
/// # Errors
///
/// As [`create`]; `422` for a key that isn't 1–128 characters or a resource whose store isn't
/// atomic; `409 conflict` for a key already used with other `data` or under another tenant.
pub async fn create_keyed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    key: Option<&str>,
) -> BackroomResult<Written> {
    create_entry(rt, ctx, slug, data, None, key).await
}

/// A keyed create's ledger identity and its request's hash.
pub(super) struct CreateKey<'a> {
    ledger: crate::approvals::LedgerKey<'a>,
    request_hash: String,
}

/// What a keyed create's checks before admission found.
enum Keyed<'a> {
    /// The key's receipt answered.
    Replayed(Written),
    /// A new request for the key.
    Fresh(CreateKey<'a>),
}

/// A keyed create's checks before its admission: the caller first (the token's trip, then the
/// create policy, audited as the create's denial), then the key and the store, then the ledger.
/// A refused caller never reads the ledger.
async fn admit_keyed<'a>(
    rt: &PanelRuntime,
    ctx: &'a AdminContext,
    res: &dyn ErasedResource,
    slug: &'a str,
    data: &Row,
    key: &'a str,
) -> BackroomResult<Keyed<'a>> {
    crate::guardrails::write_authority(rt, ctx).await?;
    let denied = AuditEntry::new("resource.created", Outcome::Denied).resource(slug);
    audited(ctx, denied, authorize(res, ctx, Op::Create)).await?;
    crate::approvals::check_key(key)?;
    // Only an atomic store writes the record and its claim in one transaction.
    if res.atomic_store().is_none() {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            crate::i18n::msg!("rule.idempotency_key_store"),
        ));
    }
    // The data as the caller sent it, before anything splits or fills it in.
    let create_key = CreateKey {
        ledger: crate::approvals::LedgerKey::of(ctx, slug, crate::lifecycle::CREATE, key),
        request_hash: crate::schema::canonical::canonical_hash(&Value::Object(data.clone())),
    };
    Ok(match replay_created(rt, ctx, res, &create_key).await? {
        Some(written) => Keyed::Replayed(written),
        None => Keyed::Fresh(create_key),
    })
}

/// The answer to a keyed create whose key the ledger already holds, or `None` when it is free:
/// `409 conflict` for another tenant's or another request's key, else the created record re-read
/// on the primary as the actor may `Get` it now (live, in scope), or the "saved, no data" receipt
/// when it can't be (deleted, in trash, out of scope, unreadable). Never the record as it was.
async fn replay_created(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    key: &CreateKey<'_>,
) -> BackroomResult<Option<Written>> {
    use crate::approvals::{KEY_IN_USE, KEY_REUSED, Receipt};

    let Some(row) = crate::approvals::created_record_of(&key.ledger).await? else {
        return Ok(None);
    };
    // A key claimed under another tenant (or as platform) says nothing of its request.
    if row.tenant != key.ledger.tenant {
        return Err(BackroomError::Conflict(msg!("refusal.tenant_changed")));
    }
    if row.request_hash != key.request_hash {
        return Err(BackroomError::Conflict(KEY_REUSED.into()));
    }
    if Receipt::parse(&row.receipt) != Some(Receipt::Created) {
        return Err(BackroomError::Conflict(KEY_IN_USE.into()));
    }
    let written = match &row.created_record_id {
        Some(id) => reply_on_primary(rt, ctx, res, id).await?,
        None => Written::saved_without_data(),
    };
    Ok(Some(written.into_replayed()))
}

/// The reply for the live record `id`, read in a transaction on the default connection: the
/// primary, which a retry right after its create's commit can rely on where a replica may lag. The
/// whole reply is built there (its inline rows, relation values, files and links too): a replay
/// writes nothing, so nothing else would send its reads to the primary. On PostgreSQL one failed
/// read aborts the transaction, so the reply's later reads fail too; the reply leaves out (and logs)
/// each part it couldn't read, and the replay still answers with fewer parts.
async fn reply_on_primary(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    id: &str,
) -> BackroomResult<Written> {
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    transaction(Some(None), async || {
        Ok(match readable_stored(res, &live, id).await? {
            Some(row) => Written::reply(rt, ctx, res, row).await,
            None => Written::saved_without_data(),
        })
    })
    .await
}

/// Updates a record inside the `Op::Update` scope; the updated row must stay in scope. With
/// `expected`, the update fails with `409 record_changed` unless the record, read under the update
/// and get scopes with a row lock, still has that version for the actor. A resource with an
/// [`AtomicStore`](crate::resource::AtomicStore) takes the locked write pipeline, as
/// [`create`].
///
/// # Errors
///
/// The write's refusal, `404`, `409 record_changed`, a validation error, or the store's error.
pub async fn update(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    data: Row,
    expected: Option<&str>,
) -> BackroomResult<Written> {
    update_with_guard(rt, ctx, slug, id, data, expected, None).await
}

/// [`create`], with the caller's guard. `Some(guard)` on a resource without an
/// atomic store is `Internal`, before any read or write. No HTTP, MCP or CLI route passes a guard.
pub(crate) async fn create_with_guard(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    guard: Option<&WriteGuard>,
) -> BackroomResult<Written> {
    create_entry(rt, ctx, slug, data, guard, None).await
}

/// Every create's entry: the caller's guard, or an idempotency key (no route passes both).
async fn create_entry(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    guard: Option<&WriteGuard>,
    key: Option<&str>,
) -> BackroomResult<Written> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let keyed = match key {
        None => None,
        // A retry of a create the key already holds answers here, before admission: it charges
        // nothing, however long ago its first request's charge expired. From a hook it is refused
        // first, as the write it would replay would be.
        Some(key) => {
            refuse_nested_write()?;
            match Box::pin(admit_keyed(rt, ctx, res, slug, &data, key)).await? {
                Keyed::Replayed(written) => return Ok(written),
                Keyed::Fresh(create_key) => Some(create_key),
            }
        }
    };
    // A concurrent duplicate of a keyed create shares its charge.
    let cost = crate::guardrails::Ask {
        key: keyed.as_ref().map(|create_key| crate::guardrails::Key {
            slug,
            action: crate::lifecycle::CREATE,
            key: create_key.ledger.idempotency_key,
            request_hash: &create_key.request_hash,
        }),
        ..WRITE_COST
    };
    let charge = crate::guardrails::admit(rt, ctx, cost).await?;
    let written = charge
        .run(create_charged(rt, ctx, res, slug, data, guard, keyed.as_ref()))
        .await;
    charge.finish().await;
    written
}

/// What a create or update costs the caller's guardrails at its seam: one write and its record.
/// The locked write charges its inline rows and links from its own plan, before it writes them.
const WRITE_COST: crate::guardrails::Ask<'static> = crate::guardrails::Ask {
    mutations: 1,
    targets: 1,
    action: None,
    key: None,
    refusal: false,
    by_model: false,
    write: true,
};

/// [`create_with_guard`] past its charge, boxed by a plain function: built inside an `async fn`,
/// the whole write's state would take a slot in that function's stack frame for as long as the
/// write runs (in an unoptimized build, enough to overflow a test thread's stack).
fn create_charged<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    res: &'a dyn ErasedResource,
    slug: &'a str,
    data: Row,
    guard: Option<&'a WriteGuard>,
    key: Option<&'a CreateKey<'a>>,
) -> futures::future::BoxFuture<'a, BackroomResult<Written>> {
    Box::pin(create_charged_body(rt, ctx, res, slug, data, guard, key))
}

/// [`create_charged`]'s work.
async fn create_charged_body<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    res: &'a dyn ErasedResource,
    slug: &'a str,
    data: Row,
    guard: Option<&'a WriteGuard>,
    key: Option<&'a CreateKey<'a>>,
) -> BackroomResult<Written> {
    let guard = guard.map(plain);
    match res.atomic_store() {
        Some(store) => {
            let write = LockedWrite {
                rt,
                ctx,
                res,
                store,
                slug,
                target: None,
                guard: guard.as_deref(),
                dry: None,
                reached: None,
                child_denied: std::sync::Mutex::default(),
                event: None,
                key,
                claim: None,
            };
            refuse_nested_write()?;
            Box::pin(KERNEL_WRITE.scope((), write.run(data))).await
        }
        None if guard.is_some() => Err(unguardable(slug)),
        None => Box::pin(create_unlocked(rt, ctx, slug, data, None)).await,
    }
}

/// [`update`], with the caller's guard, as [`create_with_guard`].
pub(crate) async fn update_with_guard(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    data: Row,
    expected: Option<&str>,
    guard: Option<&WriteGuard>,
) -> BackroomResult<Written> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let charge = crate::guardrails::admit(rt, ctx, WRITE_COST).await?;
    let written = charge
        .run(update_charged(rt, ctx, res, (slug, id), data, expected, guard))
        .await;
    charge.finish().await;
    written
}

/// [`update_with_guard`] past its charge, boxed as [`create_charged`] is.
fn update_charged<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    res: &'a dyn ErasedResource,
    key: (&'a str, &'a str),
    data: Row,
    expected: Option<&'a str>,
    guard: Option<&'a WriteGuard>,
) -> futures::future::BoxFuture<'a, BackroomResult<Written>> {
    Box::pin(update_charged_body(rt, ctx, res, key, data, expected, guard))
}

/// [`update_charged`]'s work.
async fn update_charged_body(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    (slug, id): (&str, &str),
    data: Row,
    expected: Option<&str>,
    guard: Option<&WriteGuard>,
) -> BackroomResult<Written> {
    let guard = guard.map(plain);
    let store = res.atomic_store();
    #[cfg(feature = "testing")]
    let store = store.filter(|_| !crate::testing::force_non_atomic_update());
    match store {
        Some(store) => {
            let write = LockedWrite {
                rt,
                ctx,
                res,
                store,
                slug,
                target: Some((id, expected)),
                guard: guard.as_deref(),
                dry: None,
                reached: None,
                child_denied: std::sync::Mutex::default(),
                event: None,
                key: None,
                claim: None,
            };
            refuse_nested_write()?;
            Box::pin(KERNEL_WRITE.scope((), write.run(data))).await
        }
        None if guard.is_some() => Err(unguardable(slug)),
        None => Box::pin(update_unlocked(rt, ctx, slug, id, data, expected, None)).await,
    }
}

/// The error for a guard on a store that isn't atomic: the write fails closed.
fn unguardable(slug: &str) -> BackroomError {
    BackroomError::Internal(format!("a guarded write on `{slug}` needs an atomic store"))
}

tokio::task_local! {
    /// Set while a locked write runs in this task: its hooks run inside it.
    static KERNEL_WRITE: ();
}

/// Runs `work` as a kernel write: a hook inside it can't start another one.
pub(super) async fn kernel_write<F: Future>(work: F) -> F::Output {
    KERNEL_WRITE.scope((), work).await
}

/// The nested-root guard: a locked create or update started while another
/// one runs in this task (from one of its hooks) is refused. An application transaction is not
/// refused. A write inside one is a single attempt. Laravel runs every seeder
/// in one, and seeders write through the kernel.
pub(super) fn refuse_nested_write() -> BackroomResult<()> {
    if KERNEL_WRITE.try_with(|()| ()).is_ok() {
        return Err(BackroomError::Internal(
            "kernel writes don't nest: write through laravel directly from hook code".to_owned(),
        ));
    }
    Ok(())
}

/// Set the root write transaction to `READ COMMITTED`
/// before the first read.
///
/// - MySQL and MariaDB: InnoDB's default `REPEATABLE READ` would fix the snapshot at the first
///   policy query, so relation policies would miss later revocations. `SET TRANSACTION` applies to
///   the next transaction only and is refused inside one, and laravel 0.7.0 has no isolation
///   option and no hook before its `BEGIN`; so the just-begun transaction, which has run nothing,
///   is committed, and the next one is started at `READ COMMITTED` on the same connection. laravel
///   still owns it: its commit or rollback ends it.
/// - PostgreSQL: `READ COMMITTED` is already the default.
/// - SQLite: its writer lock, taken as the transaction begins, serializes the write.
fn read_committed_preamble(driver: db::Driver) -> &'static [&'static str] {
    match driver {
        db::Driver::MySql | db::Driver::MariaDb => &[
            "COMMIT",
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
            "START TRANSACTION",
        ],
        db::Driver::Postgres | db::Driver::Sqlite => &[],
    }
}

/// Makes the just-begun root transaction `tx` read committed data, unless its session already
/// does. It must be the transaction's first statement: on MySQL it begins with `COMMIT`, which
/// would commit anything run before it outside the transaction's rollback.
pub(crate) async fn read_committed(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if !read_committed_already(tx).await? {
        for statement in read_committed_preamble(tx.driver()) {
            // Unprepared: MySQL refuses `START TRANSACTION` as a prepared statement.
            tx.query(*statement).unprepared().await?;
        }
    }
    Ok(())
}

/// Whether a MySQL session already reads committed data: an app that sets
/// `SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED` on connect, and the tests, which must
/// never run the preamble's `COMMIT` inside their own transaction. Always `false` elsewhere, where
/// the preamble is empty.
async fn read_committed_already(tx: &mut Transaction<'_>) -> laravel::Result<bool> {
    if !matches!(tx.driver(), db::Driver::MySql | db::Driver::MariaDb) {
        return Ok(false);
    }
    // MySQL 8 names it `transaction_isolation`; MariaDB before 11.1 only `tx_isolation`, also when
    // reached through a `mysql://` URL. An unknown variable doesn't end a MySQL transaction.
    let level = match tx.query("SELECT @@transaction_isolation").scalar::<String>().await {
        Ok(level) => level,
        Err(error) if crate::storage::is_mysql_error(&error, 1193) => {
            tx.query("SELECT @@tx_isolation").scalar::<String>().await?
        }
        Err(error) => return Err(error),
    }
    .unwrap_or_default();
    Ok(level.eq_ignore_ascii_case("READ-COMMITTED"))
}

/// One create (`target` `None`) or update (`target` the id and the expected version) on an atomic
/// store.
pub(super) struct LockedWrite<'a, S = std::convert::Infallible> {
    pub(super) rt: &'a PanelRuntime,
    pub(super) ctx: &'a AdminContext,
    pub(super) res: &'a dyn ErasedResource,
    pub(super) store: &'a dyn crate::resource::AtomicStore,
    pub(super) slug: &'a str,
    pub(super) target: Option<(&'a str, Option<&'a str>)>,
    pub(super) guard: Option<&'a Guard<'a, S>>,
    /// A dry run's answer cell; the attempt stops before its first write.
    pub(super) dry: Option<&'a DryCell>,
    /// Set once the attempt passed the record rules and reached the `validate` hook: an import
    /// tells the hook's and the later steps' errors from the rules' by it.
    pub(super) reached: Option<&'a AtomicBool>,
    /// The denied row of an inline child op the attempt refused, written beside the write's own
    /// (outside the rolled-back attempt).
    pub(super) child_denied: std::sync::Mutex<Option<AuditEntry>>,
    /// The audit event of the write and its denied row, in place of `resource.updated` (a
    /// reorder's writes are ordinary updates that read as moves in the history).
    pub(super) event: Option<&'static str>,
    /// A keyed root create's ledger identity: each attempt claims it first in its transaction.
    pub(super) key: Option<&'a CreateKey<'a>>,
    /// This attempt's claim of `key`, settled with the record the attempt writes.
    pub(super) claim: Option<&'a str>,
}

/// What a committed attempt hands to the reply: the scoped row (`None` if unreadable).
pub(super) struct Committed {
    readable: Option<Value>,
}

/// The validated draft: the row to write, the effective row, and the carry.
pub(super) struct Prepared {
    /// The stored row this attempt may read, with foreign tenant links masked.
    pub(super) readable: Option<Value>,
    pub(super) write_data: Row,
    pub(super) effective: Row,
    /// Who wrote each column the body may not have set, for a dry run's answer.
    pub(super) origins: Origins,
    carry: WriteCarry,
}

/// The stored row and metadata needed by hooks, final checks and audit.
pub(super) struct Stored {
    canonical: String,
    pub(super) written: Value,
    links: crate::tenancy::LinkBaseline,
    typed_before: Option<Box<dyn std::any::Any + Send>>,
    secrets: Vec<String>,
}

/// The values an inline write fills in a child row, past the actor's gates: its foreign key,
/// tenant and position. A new parent's key is `pending` until the parent is written. A stored
/// row's foreign key is `held`: the row stays under its parent.
#[derive(Debug, Default)]
pub(super) struct Kernel {
    pub(super) values: Row,
    pub(super) pending: Vec<String>,
    pub(super) held: Row,
}

impl Kernel {
    /// `Internal` when the row's own `before_save` changed one of the kernel's values.
    fn check(&self, res: &dyn ErasedResource, write_data: &Row) -> BackroomResult<()> {
        let changed = self
            .values
            .iter()
            .find(|(name, value)| write_data.get(*name) != Some(*value))
            .map(|(name, _)| name)
            .or_else(|| self.pending.iter().find(|name| write_data.contains_key(*name)))
            .or_else(|| {
                self.held
                    .iter()
                    .find(|(name, value)| write_data.get(*name).is_some_and(|written| written != *value))
                    .map(|(name, _)| name)
            });
        match changed {
            Some(name) => Err(BackroomError::Internal(format!(
                "`before_save` of `{}` sets `{name}`, which its parent's inline write assigns",
                res.slug()
            ))),
            None => Ok(()),
        }
    }
}

/// How an attempt ended: written, or skipped by its guard with nothing written.
enum Attempted<S> {
    Written(Committed),
    Skipped(S),
}

/// An import row's write: written, or equal to the stored record and not written.
pub(crate) enum ImportWrite {
    /// The row was created or updated.
    Written,
    /// Every imported cell equals the stored value: nothing was written.
    Unchanged,
}

/// An import check row's dry run: its answer, or equal to the stored record.
pub(crate) enum ImportDry {
    /// What the write would do.
    Dry(DryRun),
    /// Every imported cell equals the stored value.
    Unchanged,
}

/// The import guard's skip: the row equals the stored record.
pub(crate) struct Unchanged;

/// An import row's failure: the error, and the denied audit row the import writes itself when it
/// is a refusal (inside the chunk, or again after a chunk that rolled back).
pub(crate) struct RowFailure {
    pub(crate) error: BackroomError,
    /// Boxed: the denied audit row is large, and most rows have none.
    pub(crate) denied: Option<Box<AuditEntry>>,
    /// The error came from the `validate` hook or a later step (the store write, relation
    /// deltas, an `after_*` hook, the final checks), not from the rules before them.
    pub(crate) reached_write: bool,
}

impl LockedWrite<'_, std::convert::Infallible> {
    /// Before the attempt, split the body and check static capabilities. Handle retries,
    /// record denials and build the reply outside the transaction.
    async fn run(&self, data: Row) -> BackroomResult<Written> {
        let result = self.attempts(data).await;
        // A keyed create that lost its key to a concurrent request (or failed once one had
        // committed) answers as that request's replay, before any denied row.
        if result.is_err()
            && let Some(key) = self.key
        {
            let lost =
                matches!(&result, Err(BackroomError::Conflict(message)) if message == crate::approvals::DUPLICATE_KEY);
            if let Some(replayed) = replay_created(self.rt, self.ctx, self.res, key).await? {
                return Ok(replayed);
            }
            if lost {
                return Err(BackroomError::Conflict(crate::approvals::KEY_IN_USE.into()));
            }
        }
        // A refused inline child op leaves the child's denied row too.
        if let Err(error) = &result
            && error.is_forbidden()
            && let Some(entry) = self.child_denied.lock().ok().and_then(|mut cell| cell.take())
        {
            audit::record_denied(self.ctx, entry).await;
        }
        let committed = match audited(self.ctx, self.denied(), async { result }).await? {
            Attempted::Written(committed) => committed,
            Attempted::Skipped(never) => match never {},
        };
        Ok(match committed.readable {
            Some(row) => Written::reply(self.rt, self.ctx, self.res, row).await,
            None => Written::saved_without_data(),
        })
    }

    /// One row of a reorder: the attempts, without the reply read and without writing the denied
    /// row, which the move writes after its transaction rolled back. The committed row as the
    /// actor reads it (`None`: not readable), for the moved row's new version.
    pub(super) async fn run_reorder(&self, data: Row) -> Result<Option<Value>, RowFailure> {
        match self.attempts(data).await {
            Ok(Attempted::Written(committed)) => Ok(committed.readable),
            Ok(Attempted::Skipped(never)) => match never {},
            Err(error) => Err(RowFailure {
                denied: denied_entry(self.denied(), &error).map(Box::new),
                reached_write: false,
                error,
            }),
        }
    }

    /// The dry run of this write: no denied row, no reply.
    async fn run_dry(&self, data: Row, cell: &DryCell) -> BackroomResult<DryRun> {
        crate::security::dry_run::answer(cell, self.attempts(data).await)
    }
}

impl LockedWrite<'_, Unchanged> {
    /// An import row: the attempts, without the reply read and without writing the denied row
    /// (the import writes it with its chunk).
    async fn run_import(&self, data: Row) -> Result<ImportWrite, RowFailure> {
        match self.attempts(data).await {
            Ok(Attempted::Written(_)) => Ok(ImportWrite::Written),
            Ok(Attempted::Skipped(Unchanged)) => Ok(ImportWrite::Unchanged),
            Err(error) => Err(RowFailure {
                denied: denied_entry(self.denied(), &error).map(Box::new),
                reached_write: self.reached.is_some_and(|reached| reached.load(Ordering::SeqCst)),
                error,
            }),
        }
    }

    /// An import check row's dry run (no write happened before a skip, so nothing rolls back).
    async fn run_import_dry(&self, data: Row, cell: &DryCell) -> BackroomResult<ImportDry> {
        let attempted = self.attempts(data).await;
        if let Ok(Attempted::Skipped(Unchanged)) = attempted {
            return Ok(ImportDry::Unchanged);
        }
        crate::security::dry_run::answer(cell, attempted).map(ImportDry::Dry)
    }
}

impl<S: Send> LockedWrite<'_, S> {
    const fn op(&self) -> (Op, WriteOp, &'static str) {
        let (op, write_op, default) = if self.target.is_some() {
            (Op::Update, WriteOp::Update, "resource.updated")
        } else {
            (Op::Create, WriteOp::Create, "resource.created")
        };
        match self.event {
            Some(event) => (op, write_op, event),
            None => (op, write_op, default),
        }
    }

    /// The denied row of this write (written outside the rolled-back attempt).
    fn denied(&self) -> AuditEntry {
        let (_, _, event) = self.op();
        let entry = AuditEntry::new(event, Outcome::Denied).resource(self.slug);
        match self.target {
            Some((id, _)) => entry.record(id).subject(id),
            None => entry,
        }
    }

    /// [`attempts_inner`](Self::attempts_inner), boxed: a query's future inside it is nested so
    /// deeply that the compiler gives up proving the callers' futures `Send`.
    fn attempts(&self, data: Row) -> futures::future::BoxFuture<'_, BackroomResult<Attempted<S>>> {
        Box::pin(self.attempts_inner(data))
    }

    /// Retry transient failures at the transaction boundary.
    async fn attempts_inner(&self, data: Row) -> BackroomResult<Attempted<S>> {
        let mut body = data;
        let deltas = crate::relations::split_body(self.res, &mut body);
        let inline = super::inline::split_inline(self.res, &mut body);
        let capabilities = self.res.store().capabilities();
        match self.target {
            Some(_) if !capabilities.update => return Err(BackroomError::Unsupported("update")),
            None if !capabilities.create => return Err(BackroomError::Unsupported("create")),
            _ => {}
        }
        let mut busy_left: u32 = 3;
        let mut races_left: u32 = 2;
        loop {
            let guarded = AtomicBool::new(false);
            let nested = AtomicBool::new(false);
            // Fire `Attempt` and `BeforeLock` before `db::transaction` so SQLite's `BEGIN
            // IMMEDIATE` (which acquires the write lock up front) blocks *between* `BeforeLock`
            // and `AfterLock`, matching PostgreSQL and MySQL's row locks.
            write_step!(crate::testing::WriteStep::Attempt);
            let attempt = match write_point_result!(BeforeLock) {
                Err(error) => Err(error),
                Ok(()) => db::transaction(async |tx: &mut Transaction<'_>| {
                    let inside = tx.level() > 1;
                    nested.store(inside, Ordering::SeqCst);
                    // A root attempt reads committed data so relation policies can see a
                    // revocation committed after the first check. Inside an application transaction the
                    // caller's isolation level applies.
                    if !inside {
                        read_committed(tx).await?;
                    }
                    // A keyed create claims its key first, before any hook or upload runs: a
                    // concurrent request with the key waits here, then rolls back and replays.
                    let claim = match self.key {
                        Some(key) => Some(claim_created(key).await.map_err(BackroomError::into_laravel)?),
                        None => None,
                    };
                    if let Ok(mut cell) = self.child_denied.lock() {
                        cell.take();
                    }
                    let context = self.ctx.fresh_form();
                    let write = LockedWrite {
                        ctx: &context,
                        child_denied: Default::default(),
                        claim: claim.as_deref(),
                        ..*self
                    };
                    let result =
                        Box::pin(write.attempt(&body, &deltas, &inline, &guarded, self.ctx.form_anchor.as_deref()))
                            .await;
                    if let Ok(mut cell) = self.child_denied.lock() {
                        *cell = write.child_denied.into_inner().unwrap_or_default();
                    }
                    result.map_err(BackroomError::into_laravel)
                })
                .await
                .map_err(BackroomError::from_laravel),
            };
            if attempt.is_ok() {
                may_last();
            }
            if guarded.load(Ordering::SeqCst) {
                break attempt;
            }
            // Inside an application transaction the write is a
            // single attempt. Retrying inside someone else's open transaction can't succeed (its
            // snapshot and locks stay), so `Busy`, a deadlock or a relation race is the answer.
            if nested.load(Ordering::SeqCst) {
                break match attempt {
                    Err(BackroomError::RelationRace) => Err(BackroomError::RecordChanged),
                    other => other,
                };
            }
            match attempt {
                Err(BackroomError::Busy) if busy_left > 1 => busy_left -= 1,
                Err(BackroomError::RelationRace) if races_left > 1 => races_left -= 1,
                Err(BackroomError::RelationRace) => break Err(BackroomError::RecordChanged),
                other => break other,
            }
        }
    }

    /// One attempt, inside its root transaction: every stage, from this attempt's state.
    async fn attempt(
        &self,
        body: &Row,
        raw: &crate::relations::RelationDeltas,
        inline: &[super::inline::InlineBody],
        guarded: &AtomicBool,
        anchor: Option<&str>,
    ) -> BackroomResult<Attempted<S>> {
        let (rt, ctx, res, store) = (self.rt, self.ctx, self.res, self.store);
        let (op, write_op, _) = self.op();
        // Lock before the first read, including policies. Dry runs skip the lock.
        if let Some((id, _)) = self.target
            && self.dry.is_none()
        {
            store.lock_row(ctx, id).await?;
            write_step!(crate::testing::WriteStep::Lock);
        }
        write_point!(AfterLock);
        #[cfg(feature = "testing")]
        if self.target.is_some() && !raw.is_empty() {
            crate::testing::relation_point(crate::testing::RelationPoint::AfterParentLock).await;
        }
        // Check current authority before projecting any errors.
        let scope = authorize(res, ctx, op).await?;
        if self.target.is_none()
            && !can_create_with_fields(res, &ctx.actor, &super::readable_inline(rt, ctx, res).await)
        {
            return Err(BackroomError::Forbidden(msg!("refusal.create_needs_fields")));
        }
        let gates = WriteGates::of(res, ctx).await;
        // `check_writes` answers the caller's own keys, as on main.
        let submitted = check_writes(rt, res, ctx, &gates, write_op, body.clone()).await?;
        // What other resources' policies and the locked read answer is
        // projected through this attempt's gates; the caller's own many-field keys stay.
        let project = |error| project_errors(res, ctx, &gates, error);
        let project_relations = |error| project_relation_errors(res, ctx, &gates, raw, error);
        let eligible = match self.target {
            Some(_) => crate::relations::EligibleOp::Set,
            None => crate::relations::EligibleOp::Create,
        };
        let deltas = crate::relations::check_deltas(rt, ctx, res, raw.clone(), eligible)
            .await
            .map_err(project_relations)?;
        let parent = self.target.map(|(id, _)| id);
        crate::relations::prepare(rt, ctx, res, &deltas, parent)
            .await
            .map_err(project_relations)?;
        // A condition that reads a stored value needs `Get` and the field reads,
        // decided from the body's keys before the row is read; the read then takes `Get`'s scope.
        let conditions_read = match self.target {
            Some(_) => condition_authority(res, ctx, &submitted).await?,
            None => false,
        };
        let before = match self.target {
            Some((id, expected)) => {
                let read_scope = checked_scope(
                    res,
                    ctx,
                    scope.clone(),
                    expected,
                    conditions_read || self.import_guard(),
                )
                .await
                .map_err(project)?;
                #[cfg(feature = "testing")]
                if !raw.is_empty() {
                    crate::testing::relation_step(crate::testing::RelationStep::ParentRead);
                }
                Some(
                    self.read(id, read_scope)
                        .await
                        .map_err(project)?
                        .ok_or(BackroomError::NotFound)?,
                )
            }
            None => None,
        };
        write_point!(AfterRead);
        if let Some(guard) = self.guard {
            write_step!(crate::testing::WriteStep::Guard);
            // An unchanged import still asserts its version. The guard must see only links
            // the actor can read, while hooks later need the original stored row.
            let mut visible;
            let evidence = if self.import_guard()
                && let (Some(row), Some((_, expected))) = (&before, self.target)
            {
                visible = row.clone();
                crate::tenancy::LinkGuard::new(rt, ctx, res)
                    .hide(ctx, std::slice::from_mut(&mut visible))
                    .await?;
                if expected.is_some_and(|v| version(res, &ctx.actor, &visible) != v) {
                    return Err(BackroomError::RecordChanged);
                }
                Some(&visible)
            } else {
                before.as_ref()
            };
            match guard(ctx, evidence).await {
                Err(error) => {
                    guarded.store(true, Ordering::SeqCst);
                    return Err(error);
                }
                // Nothing before the guard writes (the lock and the reads only), so the attempt
                // ends here with nothing to undo. A body with relation deltas always writes.
                Ok(Verdict::Skip(skip)) if raw.is_empty() && inline.is_empty() => {
                    guarded.store(true, Ordering::SeqCst);
                    // The claim is the attempt's only write: a skip leaves the key free.
                    if let (Some(key), Some(claim)) = (self.key, self.claim) {
                        crate::approvals::discard_created(&key.ledger, claim).await?;
                    }
                    return Ok(Attempted::Skipped(skip));
                }
                Ok(_) => {}
            }
        }
        if !self.import_guard()
            && let (Some(before), Some((_, expected))) = (&before, self.target)
        {
            check_version(rt, ctx, res, before, expected).await?;
        }
        // Prove the read once under this attempt's lock. A scoped precondition already
        // intersected the update and read scopes. Blind scalar updates remain possible.
        let needs_read = res.fields().iter().any(|f| f.dependent.is_some())
            || anchor.is_some()
            || self.dry.is_some()
            || !inline.is_empty()
            || conditions_read
            || submitted_options(res, &submitted);
        let mut readable = match (&before, self.target) {
            (Some(row), Some((_, expected))) if needs_read => {
                if conditions_read || expected.is_some() {
                    Some(row.clone())
                } else {
                    self.readable(&record_id(res, row)).await.map_err(project)?
                }
            }
            _ => None,
        };
        if let Some(row) = &mut readable
            && (anchor.is_some()
                || res.fields().iter().any(|f| f.dependent.is_some())
                || conditions_read
                || submitted_options(res, &submitted))
        {
            crate::tenancy::LinkGuard::new(rt, ctx, res)
                .hide(ctx, std::slice::from_mut(row))
                .await
                .map_err(project)?;
        }
        super::evaluate::review(
            ctx,
            anchor,
            res,
            write_op,
            &submitted,
            before.as_ref(),
            readable.as_ref(),
        )?;
        // I1–I6: the inline child rows, under the parent's lock; their errors are final.
        let inline = if inline.is_empty() {
            None
        } else {
            let planned = super::inline::InlineWrite::plan(self, inline, before.as_ref(), readable.is_some()).await?;
            // The caller's guardrails pay for every child row the plan writes, before any is.
            if self.dry.is_none() {
                crate::guardrails::meter(format!("inline:{}", self.slug), 0, planned.touched()).await?;
            }
            Some(planned)
        };
        // A dry run of a relation-only body stops here (no validator, no relation write).
        if let (Some(cell), Some(before)) = (self.dry, &before)
            && deltas.had_entries
            && submitted.is_empty()
            && inline.is_none()
        {
            let dry = crate::security::dry_run::of_write(
                rt,
                res,
                ctx,
                cell,
                "update",
                Some(before),
                readable,
                &Row::new(),
                &submitted,
                &Origins::default(),
                raw,
            )
            .await?;
            return Err(crate::security::dry_run::finish(cell, dry));
        }
        // From here on, project errors with this attempt's gates.
        match before {
            Some(before) if deltas.had_entries && submitted.is_empty() && inline.is_none() => self
                .delta_only(scope, &submitted, &deltas, before)
                .await
                .map(Attempted::Written)
                .map_err(project),
            before => self
                .mutate(scope, &submitted, &deltas, raw, before, readable, inline)
                .await
                .map(Attempted::Written)
                .map_err(project),
        }
    }

    /// A delta-only update validates the locked row, applies the deltas and builds the
    /// reply from the row after relation hooks. It writes no `resource.updated` entry.
    /// The final checks run here only for a resource with conditional or file fields, with the
    /// locked `before` as the controllers' reference row. No conditions ran, so there are no
    /// triggered dependents to check.
    async fn delta_only(
        &self,
        scope: Option<FilterExpr>,
        submitted: &Row,
        deltas: &crate::relations::CheckedDeltas,
        before: Value,
    ) -> BackroomResult<Committed> {
        let (rt, ctx, res) = (self.rt, self.ctx, self.res);
        let stored = before.as_object().cloned().unwrap_or_default();
        let rows = WriteRows::plain(WriteOp::Update, submitted, &stored, Some(&before));
        res.validate_write(ctx, &rows).await?;
        let canonical = record_id(res, &before);
        let links = crate::tenancy::LinkBaseline::take(rt, res, Some(&canonical)).await?;
        crate::relations::apply_all(rt, ctx, res, &before, deltas).await?;
        write_point!(AfterMutations);
        // Relation hooks may write the row and its other links; they stay put.
        let expected = crate::tenancy::tenant_of_row(res, &before);
        crate::tenancy::verify_written(rt, ctx, res, &canonical, expected.as_deref(), Some(&before), None).await?;
        links.verify(rt, ctx, res, expected.as_deref(), &canonical).await?;
        // A relation hook can change a file. Read the final row after hooks, then
        // check write scope and authorize the reply before updating the file ledger.
        let conditional = res.fields().iter().any(FieldDef::is_conditional);
        let files = crate::files::write::has_files(res);
        // A relation hook may move a declared key or its controller.
        let declared = res.fields().iter().any(crate::relations::writable::declared);
        if conditional || files || declared || res.fields().iter().any(|f| f.dependent.is_some()) {
            let final_row = self.reread(&canonical).await?;
            if conditional {
                w10_controllers(res, &stored, &final_row)?;
            }
            if let Some(scope) = scope
                && read_locked(self.store, ctx, &canonical, Some(scope)).await?.is_none()
            {
                return Err(BackroomError::Forbidden(msg!("refusal.leaves_scope")));
            }
            let readable = self.readable(&canonical).await?;
            // A relation hook leaves the read-only dependents as stored.
            let mut carry = WriteCarry {
                readonly_held: readonly_held(ctx, res, &stored),
                ..WriteCarry::default()
            };
            w10_dependents(res, ctx, &final_row, readable.is_some(), &carry, Some(&before))?;
            if let Some(row) = final_row.as_object() {
                dependent_values(
                    rt,
                    ctx,
                    res,
                    row,
                    Some(&stored),
                    readable.as_ref(),
                    submitted,
                    &Row::new(),
                    true,
                )
                .await?;
            }
            w10_relations(rt, ctx, res, Some(&before), &final_row, readable.is_some()).await?;
            if files {
                w11_files(rt, ctx, res, Some(&before), &final_row, &canonical, &mut carry).await?;
            }
            write_point!(BeforeCommit);
            return Ok(Committed { readable });
        }
        let readable = self.readable(&canonical).await?;
        write_point!(BeforeCommit);
        Ok(Committed { readable })
    }

    /// A create or column update, with inline child rows drafted before the
    /// `before_save` hook and their writes between the parent's store write and its after-hook.
    #[expect(
        clippy::too_many_arguments,
        reason = "the locked attempt and its scoped before image"
    )]
    async fn mutate(
        &self,
        scope: Option<FilterExpr>,
        submitted: &Row,
        deltas: &crate::relations::CheckedDeltas,
        raw: &crate::relations::RelationDeltas,
        before: Option<Value>,
        readable: Option<Value>,
        mut inline: Option<super::inline::InlineWrite<'_>>,
    ) -> BackroomResult<Committed> {
        let prepared = self
            .prepare(
                submitted,
                before.as_ref(),
                readable,
                &Kernel::default(),
                inline.as_mut(),
            )
            .await?;
        let children = inline.as_ref().and_then(super::inline::InlineWrite::drafts);
        let mut stored = self
            .store(
                &prepared,
                submitted,
                before.as_ref(),
                raw,
                children.as_deref(),
                inline.as_ref(),
            )
            .await?;
        // The key names the record as soon as it has an id, in the same transaction: a replay
        // finds it even when the actor can't read it afterwards.
        if self.target.is_none()
            && let (Some(key), Some(claim)) = (self.key, self.claim)
        {
            crate::approvals::settle_created(&key.ledger, claim, &stored.canonical).await?;
        }
        if let Some(inline) = &mut inline {
            inline.commit(self, &stored.written).await?;
            // A child's hook may have written the parent.
            stored.written = self.reread(&stored.canonical).await?;
        }
        self.finish(scope, submitted, deltas, before.as_ref(), prepared, stored, true)
            .await
    }

    /// Prepare server values and the tenant stamp, `kernel`'s values (an inline child row's
    /// foreign key, tenant and position, which bypass actor gates), uploads, conditions,
    /// belongs-to keys and child drafts. Run `before_save` before validation.
    pub(super) async fn prepare(
        &self,
        submitted: &Row,
        before: Option<&Value>,
        readable: Option<Value>,
        kernel: &Kernel,
        inline: Option<&mut super::inline::InlineWrite<'_>>,
    ) -> BackroomResult<Prepared> {
        let (rt, ctx, res) = (self.rt, self.ctx, self.res);
        let (_, write_op, _) = self.op();
        let mut carry = WriteCarry::default();
        // Rebuild the effective row from fresh input on every attempt.
        write_step!(crate::testing::WriteStep::Effective(
            before.cloned().unwrap_or(Value::Null)
        ));
        let (mut write_data, mut generated) = generate_server_values(res, ctx, write_op, submitted)?;
        let mut origins = Origins::default();
        for name in &generated {
            origins.server(name);
        }
        // Every create stamps the tenant, hand-written resources included (a model
        // resource's server value gave the same).
        if before.is_none()
            && let Some(column) = res.declared_tenancy().column()
            && let Some(settled) = res.tenancy_cell().and_then(std::sync::OnceLock::get)
            && let Some(stamp) = settled.stamp(&ctx.actor)
        {
            write_data.insert(column.to_owned(), stamp);
            origins.server(column);
        }
        for (name, value) in &kernel.values {
            write_data.insert(name.clone(), value.clone());
            origins.server(name);
        }
        // A value the kernel fills only once the parent is written counts as filled.
        generated.extend(kernel.pending.iter().cloned());
        let mut effective = before.and_then(Value::as_object).cloned().unwrap_or_default();
        effective.extend(write_data.clone());
        w6_tokens(
            rt,
            ctx,
            res,
            write_op,
            &mut write_data,
            &mut effective,
            &mut carry,
            self.dry.is_some(),
        )
        .await?;
        // A file's stored name and size, from the upload it attaches (a dry run's too).
        for name in carry.files.take_meta() {
            origins.server(&name);
            generated.push(name);
        }
        w7_conditions(
            ctx,
            res,
            write_op,
            submitted,
            before.and_then(Value::as_object),
            readable.as_ref(),
            &mut write_data,
            &mut effective,
            &mut carry,
        )
        .await?;
        // A file the write clears, sent as `null` or cleared while hidden, takes its stored name
        // and size with it.
        for name in crate::files::meta::cleared(res, &mut write_data, &mut effective) {
            origins.server(&name);
            if !generated.contains(&name) {
                generated.push(name);
            }
        }
        // Declared belongs-to keys against the effective controller.
        relation_writes(rt, ctx, res, submitted, before.and_then(Value::as_object), &effective).await?;
        // The inline child rows, checked up to their own `before_save`, for this one's.
        let children = match inline {
            Some(inline) => {
                inline.draft(self, &effective).await?;
                inline.drafts()
            }
            None => None,
        };
        // Validate derived columns like server values.
        let derived = before_save(
            rt,
            ctx,
            res,
            write_op,
            submitted,
            before.and_then(Value::as_object),
            &mut write_data,
            &mut effective,
            &mut generated,
            self.dry.is_some(),
            children,
        )
        .await?;
        for name in &derived {
            origins.derived(name);
        }
        kernel.check(res, &write_data)?;
        // A reorderable list's new row is appended to its partition, after `before_save` so a
        // hook that sets the partition column is counted; a position given by the body, the
        // hook or an inline parent stays.
        if before.is_none()
            && let Some(reorder) = res.reorder()
            && !submitted.contains_key(&reorder.column)
            && !write_data.contains_key(&reorder.column)
        {
            let position = super::reorder::appended(rt, ctx, res, reorder, &effective).await?;
            write_data.insert(reorder.column.clone(), position.clone());
            effective.insert(reorder.column.clone(), position);
            generated.push(reorder.column.clone());
            origins.server(&reorder.column);
        }
        // Validate the effective row: a missing field first, then the server values (an
        // empty server value answers its own message there, as on main).
        if before.is_none() {
            match missing_required(res, &effective) {
                Err(BackroomError::Validation { message, mut fields }) => {
                    fields.retain(|name, _| !generated.contains(name));
                    if !fields.is_empty() {
                        return Err(BackroomError::Validation { message, fields });
                    }
                }
                checked => checked?,
            }
        }
        check_server_values(res, write_op, &write_data, &generated)?;
        Ok(Prepared {
            readable,
            write_data,
            effective,
            origins,
            carry,
        })
    }

    /// The record rules, a dry run's stop (with `inline`'s changes), the `validate` hook and the
    /// store write (W9a), then the written row read back.
    pub(super) async fn store(
        &self,
        prepared: &Prepared,
        submitted: &Row,
        before: Option<&Value>,
        raw: &crate::relations::RelationDeltas,
        children: Option<&crate::model_resource::InlineDrafts>,
        inline: Option<&super::inline::InlineWrite<'_>>,
    ) -> BackroomResult<Stored> {
        let (rt, ctx, res, store) = (self.rt, self.ctx, self.res, self.store);
        let (_, write_op, _) = self.op();
        let Prepared {
            write_data,
            effective,
            origins,
            ..
        } = prepared;
        let id = self.target.map(|(id, _)| id);
        let rows = WriteRows {
            children,
            ..WriteRows::plain(write_op, submitted, effective, before)
        };
        dependent_values(
            rt,
            ctx,
            res,
            effective,
            before.and_then(Value::as_object),
            prepared.readable.as_ref(),
            submitted,
            write_data,
            false,
        )
        .await?;
        record_rules(res, ctx, &rows, id, prepared.readable.as_ref()).await?;
        // A dry run stops before the validator and the first write.
        if let Some(cell) = self.dry {
            let readable = prepared.readable.clone();
            let op = if before.is_some() { "update" } else { "create" };
            let mut dry = crate::security::dry_run::of_write(
                rt, res, ctx, cell, op, before, readable, write_data, submitted, origins, raw,
            )
            .await?;
            if let Some(inline) = inline {
                inline.dry_answer(rt, cell, &mut dry).await?;
            }
            return Err(crate::security::dry_run::finish(cell, dry));
        }
        if let Some(reached) = self.reached {
            reached.store(true, Ordering::SeqCst);
        }
        res.validate_write(ctx, &rows).await?;
        let secrets = write_only_keys(res, write_data);
        // W9a: the store write, unchecked (no post-write scope check, no reload).
        let typed_before = match id {
            Some(id) if res.hooks().after_update => res.load_typed(ctx, id).await?,
            _ => None,
        };
        write_step!(crate::testing::WriteStep::Unchecked);
        // The row's links before the write, so the check after the last hook sees
        // every far end a relation, column or record hook added.
        let links =
            crate::tenancy::LinkBaseline::take(rt, res, before.map(|before| record_id(res, before)).as_deref()).await?;
        let canonical = match before {
            // An update that changes only its inline rows, on a resource that stamps nothing on
            // save, has no column to write.
            Some(before) if write_data.is_empty() => record_id(res, before),
            Some(before) => {
                let canonical = record_id(res, before);
                let write_data = write_data.clone();
                #[cfg(feature = "testing")]
                let write_data = crate::testing::inject_store_update(write_data, false);
                crate::transitions::check_update(res, &write_data)?;
                store
                    .update_unchecked(ctx, &canonical, write_data)
                    .await
                    .map_err(|error| unique_violation(res, error))?;
                canonical
            }
            None => store
                .create_unchecked(ctx, write_data.clone())
                .await
                .map_err(|error| unique_violation(res, error))?,
        };
        // The written row, for 9b's parent and 9c's `after` (main's store reload gave them).
        let written = self.reread(&canonical).await?;
        Ok(Stored {
            canonical,
            written,
            links,
            typed_before,
            secrets,
        })
    }

    /// Apply relation deltas, run the after-hook, check tenancy and the final row,
    /// authorize any reply, update the file ledger and write the audit entry.
    #[expect(
        clippy::too_many_arguments,
        reason = "the write's parts, as `mutate` and the inline stage hold them"
    )]
    pub(super) async fn finish(
        &self,
        scope: Option<FilterExpr>,
        submitted: &Row,
        deltas: &crate::relations::CheckedDeltas,
        before: Option<&Value>,
        prepared: Prepared,
        stored: Stored,
        reply: bool,
    ) -> BackroomResult<Committed> {
        let (rt, ctx, res, store) = (self.rt, self.ctx, self.res, self.store);
        let (_, _, event) = self.op();
        let Prepared {
            effective, mut carry, ..
        } = prepared;
        let Stored {
            canonical,
            mut written,
            links,
            typed_before,
            secrets,
        } = stored;
        crate::relations::apply_all(rt, ctx, res, &written, deltas).await?;
        if !deltas.is_empty() {
            // A relation hook may have deleted the row or moved it out of
            // the base clause. Classify that before the after-hook's typed load would answer
            // `404`. The hook gets the row after the relation hooks.
            written = self.reread(&canonical).await?;
        }
        let hook = match before {
            Some(before) => WriteEvent::Updated {
                before,
                after: &written,
            },
            None => WriteEvent::Created { after: &written },
        };
        res.after_write(ctx, hook, typed_before).await?;
        write_point!(AfterMutations);
        // The tenant is the stamped one (or the row's own), and new links stay in it;
        // check the physical row before reading it back through the resource.
        let expected = match before {
            Some(before) => crate::tenancy::tenant_of_row(res, before),
            None => crate::tenancy::tenant_of_row(res, &Value::Object(effective.clone())),
        };
        // A tenant-bound create always knows its tenant: one it can't name never commits.
        if before.is_none()
            && expected.is_none()
            && res.declared_tenancy().column().is_some()
            && res.tenancy_cell().and_then(std::sync::OnceLock::get).is_some()
        {
            return Err(BackroomError::Conflict(crate::i18n::msg!("refusal.tenant_moved")));
        }
        crate::tenancy::verify_written(rt, ctx, res, &canonical, expected.as_deref(), before, Some(submitted)).await?;
        links.verify(rt, ctx, res, expected.as_deref(), &canonical).await?;
        let final_row = self.reread(&canonical).await?;
        w10_controllers(res, &effective, &final_row)?;
        if let Some(scope) = scope
            && read_locked(store, ctx, &canonical, Some(scope)).await?.is_none()
        {
            return Err(BackroomError::Forbidden(msg!("refusal.leaves_scope")));
        }
        // An inline child row is read back once, by its parent's reply.
        let readable = if reply { self.readable(&canonical).await? } else { None };
        let named = readable.is_some() || !reply;
        w10_dependents(res, ctx, &final_row, named, &carry, before)?;
        if let Some(row) = final_row.as_object() {
            dependent_values(
                rt,
                ctx,
                res,
                row,
                Some(&effective),
                readable.as_ref(),
                &Row::new(),
                &Row::new(),
                true,
            )
            .await?;
        }
        w10_relations(rt, ctx, res, before, &final_row, named).await?;
        w11_files(rt, ctx, res, before, &final_row, &canonical, &mut carry).await?;
        let mut entry = AuditEntry::new(event, Outcome::Ok)
            .resource(self.slug)
            .record(canonical.clone())
            .subject(canonical)
            .title(audit::safe_title(rt, res, &final_row));
        // Audit file projections, never storage keys.
        if let Some(before) = before {
            entry = entry.before(carry.files.audit_before(audit::redact(res.fields(), before)));
        }
        let after = carry.files.audit_after(audit::redact(res.fields(), &final_row));
        let entry = entry.after(mark_changed(after, &secrets));
        audit::record(ctx, entry).await?;
        write_point!(BeforeCommit);
        Ok(Committed { readable })
    }

    /// The row `id` its own write just wrote, read back unscoped under the lock; a row it can't
    /// read back is [`gone`].
    async fn reread(&self, id: &str) -> BackroomResult<Value> {
        match read_locked(self.store, self.ctx, id, None).await? {
            Some(row) => Ok(row),
            None => Err(gone(self.store, self.ctx, self.res, id).await),
        }
    }

    // Only the two import updates pair a guard with a dry run or a write progress marker.
    fn import_guard(&self) -> bool {
        self.guard.is_some() && (self.dry.is_some() || self.reached.is_some())
    }

    /// Reply authorization: a fresh `Op::Get` and the row under its scope. A
    /// `Forbidden` or `NotFound` from either (a `None` read included) is "not readable", with no
    /// denied row: the write itself is allowed and commits.
    async fn readable(&self, id: &str) -> BackroomResult<Option<Value>> {
        let unreadable = |error: &BackroomError| error.is_forbidden() || matches!(error, BackroomError::NotFound);
        let scope = match authorize(self.res, self.ctx, Op::Get).await {
            Ok(scope) => scope,
            Err(error) if unreadable(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        match self.read(id, scope).await {
            Err(error) if unreadable(&error) => Ok(None),
            read => read,
        }
    }

    /// The row under `scope`: locked, or a plain read for a dry run.
    async fn read(&self, id: &str, scope: Option<FilterExpr>) -> BackroomResult<Option<Value>> {
        match self.dry {
            Some(_) => self.res.store().get(self.ctx, id.to_owned(), scope).await,
            None => read_locked(self.store, self.ctx, id, scope).await,
        }
    }
}

fn submitted_options(res: &dyn ErasedResource, submitted: &Row) -> bool {
    res.fields()
        .iter()
        .any(|field| field.options_with.is_some() && submitted.contains_key(&field.name))
}

/// The stored row `id` when the actor may `Get` it now (scope included), as the store
/// returns it; `None` for a blind write. The dry run projects its own copy for the answer.
async fn readable_stored(res: &dyn ErasedResource, ctx: &AdminContext, id: &str) -> BackroomResult<Option<Value>> {
    let scope = match authorize(res, ctx, Op::Get).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };
    match res.store().get(ctx, id.to_owned(), scope).await {
        Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => Ok(None),
        result => result,
    }
}

/// Claims a keyed create's key inside its transaction (it commits or rolls back with the record):
/// the claim's id, or `DUPLICATE_KEY` when another request holds the key, which rolls the attempt
/// back for [`LockedWrite::run`] to answer that request's replay.
async fn claim_created(key: &CreateKey<'_>) -> BackroomResult<String> {
    use crate::approvals::Receipt;

    crate::approvals::ledger_claim(&key.ledger, &key.request_hash, &Receipt::Created, None)
        .await?
        .ok_or_else(|| BackroomError::Conflict(crate::approvals::DUPLICATE_KEY.to_owned().into()))
}

/// A keyed create whose guard skips it, for the crate's own test: no route pairs a key with a
/// guard that can skip. Whether the attempt skipped (its claim must not outlive the skip).
#[cfg(test)]
pub(crate) async fn create_keyed_skipping(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    key: &str,
) -> BackroomResult<bool> {
    let res = resource(rt, slug)?.as_ref();
    let store = res.atomic_store().ok_or_else(|| unguardable(slug))?;
    let create_key = CreateKey {
        ledger: crate::approvals::LedgerKey::of(ctx, slug, crate::lifecycle::CREATE, key),
        request_hash: crate::schema::canonical::canonical_hash(&Value::Object(data.clone())),
    };
    let guard: Box<Guard<'_, Unchanged>> = Box::new(|_, _| Box::pin(async { Ok(Verdict::Skip(Unchanged)) }));
    let write = LockedWrite {
        rt,
        ctx,
        res,
        store,
        slug,
        target: None,
        guard: Some(&*guard),
        dry: None,
        reached: None,
        child_denied: std::sync::Mutex::default(),
        event: None,
        key: Some(&create_key),
        claim: None,
    };
    refuse_nested_write()?;
    let attempted = Box::pin(KERNEL_WRITE.scope((), write.attempts(data))).await?;
    Ok(matches!(attempted, Attempted::Skipped(Unchanged)))
}

/// [`audited`], except for a dry run, which leaves no audit row.
async fn audited_unless<T>(
    dry: bool,
    ctx: &AdminContext,
    denied: AuditEntry,
    work: impl Future<Output = BackroomResult<T>>,
) -> BackroomResult<T> {
    if dry {
        work.await
    } else {
        audited(ctx, denied, work).await
    }
}

/// The dry run of [`create`]: the create's own checks, in its order, and nothing written.
///
/// # Errors
///
/// The error the real create would give at that step.
pub async fn create_dry_run(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, data: Row) -> BackroomResult<DryRun> {
    create_dry_run_into(rt, ctx, slug, data, DryCell::default()).await
}

/// [`create_dry_run`] for an import check's row: `shown` when it becomes one of the report's
/// samples, otherwise only counted, with nothing projected.
pub(crate) async fn create_dry_run_checked(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    shown: bool,
) -> BackroomResult<DryRun> {
    let cell = if shown { DryCell::default() } else { DryCell::quiet() };
    create_dry_run_into(rt, ctx, slug, data, cell).await
}

/// [`create_dry_run`] with the relation titles of what the answer shows (the HTTP route's).
pub(crate) async fn create_dry_run_labelled(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
) -> BackroomResult<DryRun> {
    create_dry_run_into(rt, ctx, slug, data, DryCell::labelled()).await
}

async fn create_dry_run_into(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    cell: DryCell,
) -> BackroomResult<DryRun> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let outcome = match res.atomic_store() {
        Some(store) => {
            let write = LockedWrite {
                rt,
                ctx,
                res,
                store,
                slug,
                target: None,
                guard: None,
                dry: Some(&cell),
                reached: None,
                child_denied: std::sync::Mutex::default(),
                event: None,
                key: None,
                claim: None,
            };
            refuse_nested_write()?;
            return Box::pin(KERNEL_WRITE.scope((), write.run_dry(data, &cell))).await;
        }
        None => Box::pin(create_unlocked(rt, ctx, slug, data, Some(&cell))).await,
    };
    crate::security::dry_run::answer(&cell, outcome)
}

/// The dry run of [`update`], as [`create_dry_run`].
///
/// # Errors
///
/// The error the real update would give at that step.
pub async fn update_dry_run(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    data: Row,
    expected: Option<&str>,
) -> BackroomResult<DryRun> {
    update_dry_run_into(rt, ctx, (slug, id), data, expected, DryCell::default()).await
}

/// [`update_dry_run`] with the relation titles of what the answer shows (the HTTP route's).
pub(crate) async fn update_dry_run_labelled(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    data: Row,
    expected: Option<&str>,
) -> BackroomResult<DryRun> {
    update_dry_run_into(rt, ctx, (slug, id), data, expected, DryCell::labelled()).await
}

async fn update_dry_run_into(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    (slug, id): (&str, &str),
    data: Row,
    expected: Option<&str>,
    cell: DryCell,
) -> BackroomResult<DryRun> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let outcome = match res.atomic_store() {
        Some(store) => {
            let write = LockedWrite {
                rt,
                ctx,
                res,
                store,
                slug,
                target: Some((id, expected)),
                guard: None,
                dry: Some(&cell),
                reached: None,
                child_denied: std::sync::Mutex::default(),
                event: None,
                key: None,
                claim: None,
            };
            refuse_nested_write()?;
            return Box::pin(KERNEL_WRITE.scope((), write.run_dry(data, &cell))).await;
        }
        None => Box::pin(update_unlocked(rt, ctx, slug, id, data, expected, Some(&cell))).await,
    };
    crate::security::dry_run::answer(&cell, outcome)
}

/// One import row's create: [`create_with_guard`]'s locked pipeline, without the reply read and
/// without writing a refusal's denied row (the import writes it with its chunk). Inside the
/// chunk's transaction the attempt is a savepoint, so a row error rolls back that row only.
pub(crate) async fn create_for_import(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
) -> Result<ImportWrite, RowFailure> {
    let write = import_write(rt, ctx, slug)?;
    let reached = AtomicBool::new(false);
    let write = LockedWrite::<Unchanged> {
        reached: Some(&reached),
        ..write
    };
    Box::pin(KERNEL_WRITE.scope((), write.run_import(data))).await
}

/// One import row's update, as [`create_for_import`], with the import guard: a row equal to the
/// stored record is [`ImportWrite::Unchanged`] and writes nothing.
pub(crate) async fn update_for_import(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    target: (&str, Option<&str>),
    data: Row,
    guard: &Guard<'_, Unchanged>,
) -> Result<ImportWrite, RowFailure> {
    let write = import_write(rt, ctx, slug)?;
    let reached = AtomicBool::new(false);
    let write = LockedWrite {
        target: Some(target),
        guard: Some(guard),
        reached: Some(&reached),
        ..write
    };
    Box::pin(KERNEL_WRITE.scope((), write.run_import(data))).await
}

/// The locked write of one import row, before its target: the gates every kernel write passes
/// first. Imports declare an atomic store (boot refuses one without), so its absence is a bug.
fn import_write<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    slug: &'a str,
) -> Result<LockedWrite<'a, Unchanged>, RowFailure> {
    let fail = |error| RowFailure {
        error,
        denied: None,
        reached_write: false,
    };
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write).map_err(fail)?;
    let res = resource(rt, slug).map_err(fail)?.as_ref();
    let store = res.atomic_store().ok_or_else(|| fail(unguardable(slug)))?;
    refuse_nested_write().map_err(fail)?;
    Ok(LockedWrite {
        rt,
        ctx,
        res,
        store,
        slug,
        target: None,
        guard: None,
        dry: None,
        reached: None,
        child_denied: std::sync::Mutex::default(),
        event: None,
        key: None,
        claim: None,
    })
}

/// The dry run of one import check row's update, with the import guard: the update's own checks,
/// or [`ImportDry::Unchanged`] for a row equal to the stored record. `shown` as
/// [`create_dry_run_checked`].
pub(crate) async fn update_dry_run_with_guard(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    target: (&str, Option<&str>),
    data: Row,
    (guard, shown): (&Guard<'_, Unchanged>, bool),
) -> BackroomResult<ImportDry> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let store = res.atomic_store().ok_or_else(|| unguardable(slug))?;
    let cell = if shown { DryCell::default() } else { DryCell::quiet() };
    let write = LockedWrite {
        rt,
        ctx,
        res,
        store,
        slug,
        target: Some(target),
        guard: Some(guard),
        dry: Some(&cell),
        reached: None,
        child_denied: std::sync::Mutex::default(),
        event: None,
        key: None,
        claim: None,
    };
    refuse_nested_write()?;
    Box::pin(KERNEL_WRITE.scope((), write.run_import_dry(data, &cell))).await
}

/// The dry run of [`delete`]: authorization, the scoped read, the version, and whether
/// the delete would move the record to trash or wait for the owner's confirmation.
///
/// # Errors
///
/// The error the real delete would give at that step.
pub async fn delete_dry_run(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    expected: Option<&str>,
) -> BackroomResult<DryRun> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let scope = authorize(res, ctx, Op::Delete).await?;
    if !res.store().capabilities().delete {
        return Err(BackroomError::Unsupported("delete"));
    }
    let read_scope = checked_scope(res, ctx, scope, expected, false).await?;
    let hard = res.store().soft_delete_column().is_none();
    let confirmer = crate::approvals::delete_confirmer(res, &ctx.actor);
    if let Some(owner) = confirmer {
        if !crate::approvals::takes_confirmations(rt) {
            return Err(crate::approvals::confirmation_unavailable(rt, owner).await);
        }
        if !crate::approvals::holds_delete_request(res) {
            return Err(BackroomError::Forbidden(msg!("refusal.confirmation_unsupported")));
        }
    }
    let before = res
        .store()
        .get(ctx, id.to_owned(), read_scope)
        .await?
        .ok_or(BackroomError::NotFound)?;
    check_version(rt, ctx, res, &before, expected).await?;
    // The request runs later as the agent's live token, so one without it is refused.
    if confirmer.is_some() {
        crate::approvals::live_requester(rt, ctx).await?;
    }
    let mut dry = DryRun::new("delete");
    dry.trashes = Some(!hard);
    dry.confirmation = confirmer.is_some();
    Ok(dry)
}

/// Errors from the initial relation checks, projected: one that names only the
/// caller's own many-field keys (an unknown field, a refused or malformed delta) answers as on
/// main; one that names anything else (another resource's policy failing with its own field) is
/// projected through `gates`.
fn project_relation_errors(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    gates: &WriteGates,
    raw: &crate::relations::RelationDeltas,
    error: BackroomError,
) -> BackroomError {
    let sent = error
        .fields()
        .is_none_or(|fields| fields.keys().all(|name| raw.names().any(|sent| sent == name)));
    if sent {
        error
    } else {
        project_errors(res, ctx, gates, error)
    }
}

/// `AtomicStore::read_locked`, recorded.
async fn read_locked(
    store: &dyn crate::resource::AtomicStore,
    ctx: &AdminContext,
    id: &str,
    scope: Option<FilterExpr>,
) -> BackroomResult<Option<Value>> {
    write_step!(crate::testing::WriteStep::ReadLocked);
    store.read_locked(ctx, id, scope).await
}

/// A row its own write can't read back: a hook deleted it (`Internal`, rolled back), or, on a
/// resource with a static base clause, the write or a hook moved it out of that clause (main's
/// `403`, as `ModelStore`'s post-write check answered). The store tells the two apart
/// ([`row_exists`](crate::resource::AtomicStore::row_exists)). A store that
/// can't is classified by the base clause alone.
async fn gone(
    store: &dyn crate::resource::AtomicStore,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    id: &str,
) -> BackroomError {
    let deleted = || {
        BackroomError::Internal(format!(
            "a `{}` record is gone after its own write (a hook deleted it)",
            res.slug()
        ))
    };
    if res.base_query().is_none() {
        return deleted();
    }
    match store.row_exists(ctx, id).await {
        Ok(Some(false)) => deleted(),
        Ok(_) => BackroomError::Forbidden(msg!("refusal.leaves_scope")),
        Err(error) => error,
    }
}

/// Creates a record on a store that isn't atomic (main's order): the refusal rule, server values,
/// and the required check run first; then, in one transaction, record rules (`unique`), the
/// `validate` hook, the store write, the `after_create` hook, and the audit row.
async fn create_unlocked(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    data: Row,
    dry: Option<&DryCell>,
) -> BackroomResult<Written> {
    let res = resource(rt, slug)?.as_ref();
    // Many-field deltas leave the body before `check_writes`.
    let mut data = data;
    let deltas = crate::relations::split_body(res, &mut data);
    let raw = deltas.clone();
    let denied = || AuditEntry::new("resource.created", Outcome::Denied).resource(slug);
    let scope = audited_unless(dry.is_some(), ctx, denied(), authorize(res, ctx, Op::Create)).await?;
    if !res.store().capabilities().create {
        return Err(BackroomError::Unsupported("create"));
    }
    if !can_create_with_fields(res, &ctx.actor, &super::readable_inline(rt, ctx, res).await) {
        return audited_unless(dry.is_some(), ctx, denied(), async {
            Err(BackroomError::Forbidden(msg!("refusal.create_needs_fields")))
        })
        .await;
    }
    let gates = WriteGates::of(res, ctx).await;
    let submitted = audited_unless(
        dry.is_some(),
        ctx,
        denied(),
        check_writes(rt, res, ctx, &gates, WriteOp::Create, data),
    )
    .await?;
    // The field deltas, checked; then their pivots' readiness and plans.
    let create = crate::relations::EligibleOp::Create;
    let deltas = audited_unless(
        dry.is_some(),
        ctx,
        denied(),
        crate::relations::check_deltas(rt, ctx, res, deltas, create),
    )
    .await?;
    crate::relations::prepare(rt, ctx, res, &deltas, None).await?;
    let project = |error| project_errors(res, ctx, &gates, error);
    let (data, filled) = server_values(res, ctx, WriteOp::Create, &submitted).map_err(project)?;
    // The `before_save` hook and the checks after it; a dry run takes the record rules too, all
    // in a transaction it always rolls back. Answers who wrote each column.
    let completed = async |data: &mut Row, dry: bool| -> BackroomResult<Origins> {
        // Declared belongs-to keys against the effective controller, before the hook runs on
        // them (the hook's own keys are checked where it sets them).
        relation_writes(rt, ctx, res, &submitted, None, data).await?;
        let mut effective = data.clone();
        let mut generated = Vec::new();
        let derived = before_save(
            rt,
            ctx,
            res,
            WriteOp::Create,
            &submitted,
            None,
            data,
            &mut effective,
            &mut generated,
            dry,
            None,
        )
        .await?;
        check_server_values(res, WriteOp::Create, data, &generated)?;
        missing_required(res, data)?;
        let mut origins = Origins::default();
        for name in &filled {
            origins.server(name);
        }
        for name in &derived {
            origins.derived(name);
        }
        Ok(origins)
    };
    // A dry run takes the record rules and stops before the validator and the write.
    if let Some(cell) = dry {
        let connection = Some(res.store().db_connection().flatten());
        let stopped = transaction(connection, async || {
            let mut data = data.clone();
            let origins = completed(&mut data, true).await?;
            let rows = WriteRows::plain(WriteOp::Create, &submitted, &data, None);
            record_rules(res, ctx, &rows, None, None).await?;
            let dry = crate::security::dry_run::of_write(
                rt, res, ctx, cell, "create", None, None, &data, &submitted, &origins, &raw,
            )
            .await?;
            Err::<(), _>(crate::security::dry_run::finish(cell, dry))
        })
        .await;
        return Err(stopped.err().map_or_else(crate::security::dry_run::stop, project));
    }
    let mut data = data;
    completed(&mut data, false).await.map_err(project)?;
    let secrets = write_only_keys(res, &data);
    // With field deltas, `retry_root!` may run the root transaction again.
    let result = retry_root!(
        None::<&str>,
        !deltas.is_empty(),
        transaction(res.store().db_connection(), async || {
            let rows = WriteRows::plain(WriteOp::Create, &submitted, &data, None);
            record_rules(res, ctx, &rows, None, None).await?;
            res.validate_write(ctx, &rows).await?;
            let row = res
                .store()
                .create(ctx, data.clone(), scope.clone())
                .await
                .map_err(|error| unique_violation(res, error))?;
            // The relation deltas, after the store write and before the after-hooks.
            crate::relations::apply_all(rt, ctx, res, &row, &deltas).await?;
            res.after_write(ctx, WriteEvent::Created { after: &row }, None).await?;
            let id = record_id(res, &row);
            // A hook may move a declared key out of eligibility.
            w10_relations_unlocked(rt, ctx, res, None, &id).await?;
            let entry = AuditEntry::new("resource.created", Outcome::Ok)
                .resource(slug)
                .record(id.clone())
                .subject(id)
                .title(audit::safe_title(rt, res, &row))
                .after(mark_changed(audit::redact(res.fields(), &row), &secrets));
            audit::record(ctx, entry).await?;
            Ok(row)
        })
        .await
    )
    .map_err(project);
    let row = audited_unless(dry.is_some(), ctx, denied(), async { result }).await?;
    Ok(Written::reply(rt, ctx, res, row).await)
}

/// The scope `before` is read in for a write with a precondition: the operation's scope and the
/// actor's `Op::Get` scope, so a version is only compared against a row the actor may read
/// (`404` otherwise, also when `Op::Get` is denied).
pub(super) async fn checked_scope(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    scope: Option<FilterExpr>,
    expected: Option<&str>,
    conditions_read: bool,
) -> BackroomResult<Option<FilterExpr>> {
    checked_scope_traced(res, ctx, scope, expected, conditions_read, &mut crate::explain::NoTrace).await
}

/// [`checked_scope`], recording `Get`'s authorization into `trace`.
async fn checked_scope_traced<T: crate::explain::Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    scope: Option<FilterExpr>,
    expected: Option<&str>,
    conditions_read: bool,
    trace: &mut T,
) -> BackroomResult<Option<FilterExpr>> {
    use crate::wire::explain::{CheckKind, Verdict};
    if expected.is_none() && !conditions_read {
        return Ok(scope);
    }
    let mut get = T::default();
    let read = authorize_traced(res, ctx, Op::Get, false, &mut get).await;
    trace.absorb(&get, read.is_err());
    match read {
        Ok(read) => Ok(FilterExpr::and_opt(scope, read)),
        Err(error) if error.is_forbidden() => {
            trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                "the actor has no `Get`: a write with a version answers 404".to_owned()
            });
            Err(BackroomError::NotFound)
        }
        Err(error) => Err(error),
    }
}

/// Whether a write of `op` that sends record `id`'s version reaches the record: `op`'s scope and
/// `Get`'s, as [`checked_scope`] reads the record a versioned update or delete changes. For
/// `inspect --explain`, recording each step into `trace`.
pub(crate) async fn versioned_write_reaches<T: crate::explain::Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: Op,
    id: &str,
    trace: &mut T,
) -> BackroomResult<bool> {
    use crate::wire::explain::{CheckKind, Verdict};
    let name = crate::explain::op_name(&op);
    let scope = match authorize_traced(res, ctx, op, false, trace).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Ok(false),
        Err(error) => return Err(error),
    };
    // Any version: the explanation checks where the write reaches, not whether it is stale.
    let read_scope = match checked_scope_traced(res, ctx, scope, Some(""), false, trace).await {
        Ok(read_scope) => read_scope,
        Err(BackroomError::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    };
    let unresolved = read_scope.as_ref().map(super::symbolic_rules_text).unwrap_or_default();
    let found = res
        .store()
        .get(ctx, id.to_owned(), read_scope)
        .await
        .map_err(|error| super::store_failed(trace, id, error))?
        .is_some();
    if found {
        trace.check(CheckKind::RowScope, Verdict::Allowed, || {
            format!("record `{id}` is in the `{name}` and `Get` scopes")
        });
    } else if !unresolved.is_empty() {
        trace.decides(CheckKind::RowScope, Verdict::Conditional, || {
            format!("record `{id}` depends on {unresolved} (needs a concrete actor)")
        });
    } else {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            format!("record `{id}` isn't in the `{name}` and `Get` scopes (or doesn't exist): a write with a version answers 404")
        });
    }
    Ok(found)
}

/// Fails with `409 record_changed` when `before` no longer has the `expected` version.
pub(super) async fn check_version(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    before: &Value,
    expected: Option<&str>,
) -> BackroomResult<()> {
    match expected {
        Some(expected) if visible_version(rt, ctx, res, before).await? != expected => Err(BackroomError::RecordChanged),
        _ => Ok(()),
    }
}
/// Updates a record on a store that isn't atomic (main's order), inside the `Op::Update` scope;
/// the updated row must stay in scope.
///
/// With `expected`, the update fails with `409 record_changed` unless the record, read under the
/// update and get scopes with a row lock, still has that version for the actor.
async fn update_unlocked(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    data: Row,
    expected: Option<&str>,
    dry: Option<&DryCell>,
) -> BackroomResult<Written> {
    let res = resource(rt, slug)?.as_ref();
    // Many-field deltas leave the body before `check_writes`.
    let mut data = data;
    let deltas = crate::relations::split_body(res, &mut data);
    let raw = deltas.clone();
    let denied = || {
        AuditEntry::new("resource.updated", Outcome::Denied)
            .resource(slug)
            .record(id)
            .subject(id)
    };
    let scope = audited_unless(dry.is_some(), ctx, denied(), authorize(res, ctx, Op::Update)).await?;
    if !res.store().capabilities().update {
        return Err(BackroomError::Unsupported("update"));
    }
    let gates = WriteGates::of(res, ctx).await;
    let submitted = audited_unless(
        dry.is_some(),
        ctx,
        denied(),
        check_writes(rt, res, ctx, &gates, WriteOp::Update, data),
    )
    .await?;
    // The field deltas, checked; then their pivots' readiness and plans.
    let set = crate::relations::EligibleOp::Set;
    let deltas = audited_unless(
        dry.is_some(),
        ctx,
        denied(),
        crate::relations::check_deltas(rt, ctx, res, deltas, set),
    )
    .await?;
    crate::relations::prepare(rt, ctx, res, &deltas, Some(id)).await?;
    let project = |error| project_errors(res, ctx, &gates, error);
    // A body of only relation deltas (empty ones included) writes no column,
    // so it runs no server value (`set_on_save`); its branch below still runs the validator.
    let (data, filled) = if deltas.had_entries && submitted.is_empty() {
        (submitted.clone(), Vec::new())
    } else {
        server_values(res, ctx, WriteOp::Update, &submitted).map_err(project)?
    };
    // A retained declared key needs the reads (no conditional field reaches here).
    let retained = condition_authority(res, ctx, &submitted).await?;
    let read_scope = checked_scope(res, ctx, scope.clone(), expected, retained).await?;
    // A dry run reads the row without a lock, checks the version and the record rules, and
    // stops before the validator and the write.
    if let Some(cell) = dry {
        let before = res
            .store()
            .get(ctx, id.to_owned(), read_scope.clone())
            .await
            .map_err(project)?
            .ok_or(BackroomError::NotFound)?;
        check_version(rt, ctx, res, &before, expected).await.map_err(project)?;
        let mut readable = readable_stored(res, ctx, id).await.map_err(project)?;
        if let Some(row) = &mut readable
            && submitted_options(res, &submitted)
        {
            crate::tenancy::LinkGuard::new(rt, ctx, res)
                .hide(ctx, std::slice::from_mut(row))
                .await
                .map_err(project)?;
        }
        // From the hook on, in a transaction it always rolls back.
        let connection = Some(res.store().db_connection().flatten());
        let stopped = transaction(connection, async || {
            let mut origins = Origins::default();
            let written = if deltas.had_entries && submitted.is_empty() {
                Row::new()
            } else {
                let mut data = data.clone();
                let mut effective = before.as_object().cloned().unwrap_or_default();
                effective.extend(data.clone());
                // Declared belongs-to keys, as the update checks them.
                relation_writes(rt, ctx, res, &submitted, before.as_object(), &effective).await?;
                let mut generated = Vec::new();
                let derived = before_save(
                    rt,
                    ctx,
                    res,
                    WriteOp::Update,
                    &submitted,
                    before.as_object(),
                    &mut data,
                    &mut effective,
                    &mut generated,
                    true,
                    None,
                )
                .await?;
                check_server_values(res, WriteOp::Update, &data, &generated)?;
                let rows = WriteRows::plain(WriteOp::Update, &submitted, &effective, Some(&before));
                record_rules(res, ctx, &rows, Some(id), readable.as_ref()).await?;
                for name in &filled {
                    origins.server(name);
                }
                for name in &derived {
                    origins.derived(name);
                }
                data
            };
            let dry = crate::security::dry_run::of_write(
                rt,
                res,
                ctx,
                cell,
                "update",
                Some(&before),
                readable.clone(),
                &written,
                &submitted,
                &origins,
                &raw,
            )
            .await?;
            Err::<(), _>(crate::security::dry_run::finish(cell, dry))
        })
        .await;
        return Err(stopped.err().map_or_else(crate::security::dry_run::stop, project));
    }
    let hooks = res.hooks();
    let result = retry_root!(
        expected,
        !deltas.is_empty(),
        transaction(res.store().db_connection(), async || {
            // With field deltas, the parent lock before the first read and the
            // policy, on every dialect.
            crate::relations::lock_parent(rt, res, &deltas, id).await?;
            #[cfg(feature = "testing")]
            if !deltas.is_empty() {
                crate::testing::relation_point(crate::testing::RelationPoint::AfterParentLock).await;
            }
            // With field deltas, the actor's `Update` scope as it is
            // now, in this attempt, under the parent lock (a deny is `403`, a parent outside it `404`).
            let (scope, read_scope) = if deltas.is_empty() {
                (scope.clone(), read_scope.clone())
            } else {
                let scope = authorize(res, ctx, Op::Update).await?;
                let read_scope = checked_scope(res, ctx, scope.clone(), expected, retained).await?;
                (scope, read_scope)
            };
            #[cfg(feature = "testing")]
            if !deltas.is_empty() {
                crate::testing::relation_step(crate::testing::RelationStep::ParentRead);
            }
            let before = res
                .store()
                .get_for_update(ctx, id.to_owned(), read_scope.clone())
                .await?
                .ok_or(BackroomError::NotFound)?;
            check_version(rt, ctx, res, &before, expected).await?;
            let readable = if submitted_options(res, &submitted) {
                let mut readable = if retained || expected.is_some() {
                    Some(before.clone())
                } else {
                    // The transaction projects all read and write errors together.
                    readable_stored(res, ctx, id).await?
                };
                if let Some(row) = &mut readable {
                    crate::tenancy::LinkGuard::new(rt, ctx, res)
                        .hide(ctx, std::slice::from_mut(row))
                        .await?;
                }
                readable
            } else {
                None
            };
            // Only field deltas (even empty ones): no column
            // write, `set_on_save`, `after_update` or `resource.updated` row. The resource's
            // write validator still runs, with the stored parent as the effective row.
            if deltas.had_entries && submitted.is_empty() {
                let stored = before.as_object().cloned().unwrap_or_default();
                let rows = WriteRows::plain(WriteOp::Update, &submitted, &stored, Some(&before));
                res.validate_write(ctx, &rows).await?;
                crate::relations::apply_all(rt, ctx, res, &before, &deltas).await?;
                return Ok(before);
            }
            let mut data = data.clone();
            let mut effective = before.as_object().cloned().unwrap_or_default();
            effective.extend(data.clone());
            // Declared belongs-to keys against the effective controller, after the locked read.
            relation_writes(rt, ctx, res, &submitted, before.as_object(), &effective).await?;
            // The `before_save` hook, then its values' checks.
            let mut generated = Vec::new();
            before_save(
                rt,
                ctx,
                res,
                WriteOp::Update,
                &submitted,
                before.as_object(),
                &mut data,
                &mut effective,
                &mut generated,
                false,
                None,
            )
            .await?;
            check_server_values(res, WriteOp::Update, &data, &generated)?;
            let secrets = write_only_keys(res, &data);
            let rows = WriteRows::plain(WriteOp::Update, &submitted, &effective, Some(&before));
            record_rules(res, ctx, &rows, Some(id), readable.as_ref()).await?;
            res.validate_write(ctx, &rows).await?;
            let typed_before = if hooks.after_update {
                res.load_typed(ctx, id).await?
            } else {
                None
            };
            #[cfg(feature = "testing")]
            let data = crate::testing::inject_store_update(data, true);
            crate::transitions::check_update(res, &data)?;
            let row = res
                .store()
                .update(ctx, id.to_owned(), data.clone(), scope.clone())
                .await
                .map_err(|error| unique_violation(res, error))?;
            // The relation deltas, after the store write and before the after-hooks.
            crate::relations::apply_all(rt, ctx, res, &row, &deltas).await?;
            let event = WriteEvent::Updated {
                before: &before,
                after: &row,
            };
            res.after_write(ctx, event, typed_before).await?;
            // A hook may move a declared key or its controller out of eligibility.
            w10_relations_unlocked(rt, ctx, res, Some(&before), id).await?;
            let entry = AuditEntry::new("resource.updated", Outcome::Ok)
                .resource(slug)
                .record(id)
                .subject(id)
                .title(audit::safe_title(rt, res, &row))
                .before(audit::redact(res.fields(), &before))
                .after(mark_changed(audit::redact(res.fields(), &row), &secrets));
            audit::record(ctx, entry).await?;
            Ok(row)
        })
        .await
    )
    .map_err(project);
    let row = audited_unless(dry.is_some(), ctx, denied(), async { result }).await?;
    Ok(Written::reply(rt, ctx, res, row).await)
}

/// The write-only fields a write sets.
fn write_only_keys(res: &dyn ErasedResource, data: &Row) -> Vec<String> {
    data.keys()
        .filter(|name| res.field(name).is_some_and(FieldDef::is_write_only))
        .cloned()
        .collect()
}

/// Marks write-only fields as `"[changed]"` in an audit snapshot (never a value, plain or hashed).
fn mark_changed(mut after: Value, secrets: &[String]) -> Value {
    if let Some(object) = after.as_object_mut() {
        for name in secrets {
            object.insert(name.clone(), Value::String("[changed]".to_owned()));
        }
    }
    after
}

/// Runs `step`; on `403`, records `entry` as denied (outside any rolling-back transaction). A
/// `403` that names fields records them (`after: {"fields": [..]}`).
pub(crate) async fn audited<T>(
    ctx: &AdminContext,
    entry: AuditEntry,
    step: impl Future<Output = BackroomResult<T>>,
) -> BackroomResult<T> {
    let result = step.await;
    if let Err(error) = &result
        && let Some(entry) = denied_entry(entry, error)
    {
        audit::record_denied(ctx, entry).await;
    }
    result
}

/// The denied row `error` gets, when it is a refusal: `entry`, naming the refused fields.
pub(crate) fn denied_entry(entry: AuditEntry, error: &BackroomError) -> Option<AuditEntry> {
    if !error.is_forbidden() {
        return None;
    }
    Some(match error {
        BackroomError::ForbiddenFields { fields, .. } => {
            entry.after(serde_json::json!({ "fields": fields.keys().collect::<Vec<_>>() }))
        }
        _ => entry,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On MySQL and MariaDB a root kernel write's transaction is ended,
    /// given `READ COMMITTED`, and started again before anything runs in it; PostgreSQL's default
    /// already is, and SQLite's writer lock serializes the write.
    #[test]
    fn the_root_transaction_reads_committed() {
        for driver in [db::Driver::MySql, db::Driver::MariaDb] {
            assert_eq!(
                read_committed_preamble(driver),
                [
                    "COMMIT",
                    "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
                    "START TRANSACTION"
                ],
                "{driver:?}"
            );
        }
        for driver in [db::Driver::Postgres, db::Driver::Sqlite] {
            assert!(read_committed_preamble(driver).is_empty(), "{driver:?}");
        }
    }
}
