//! Managed artifacts: files an action body stages, published by the kernel after the
//! action's transaction and downloaded by the requester under the stored-output rule.
//!
//! A body stages a file into an anonymous temporary file ([`AdminContext::stage_artifact`]); no
//! database or storage write happens inside the action's transaction. The kernel publishes it
//! after the work committed (a queued run: before it finishes), as a ledger row with
//! `purpose = 'artifact'`, bound to `artifact:<id>`, `approval:<id>` or `run:<id>`, and the sweeper
//! deletes it once its deadline passes.

use bytes::Bytes;
use futures::{Stream, StreamExt};
use laravel::db::schema::Blueprint;
use laravel::db::{self, col, values};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use super::ledger::{self, purpose, status};
use super::serve::{Binding, Located};
use super::{is_canonical, key_parent, object_hash, parent_of};
use crate::PanelRuntime;
use crate::action::{ErasedAction, SideEffect};
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::msg;
use crate::resource::ErasedResource;

/// The entitlement facts of immediate artifacts.
pub(crate) const TABLE: &str = "backroom_artifacts";

/// The table's columns; the migration adds its index.
pub(crate) fn define(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    table.string("panel").length(128);
    table.string("requested_by_kind").length(16);
    table.string("requested_by_id").length(128);
    table.string("impersonation_id").length(64).nullable();
    table.string("tenant").length(64).nullable();
    table.string("resource_slug").length(128);
    table.string("action_name").length(128);
    table.string("side_effect").length(16);
    table.text("target_ids_json");
    table.timestamp("created_at");
    table.timestamp("expires_at");
}

/// A file an action body staged, handed back with
/// [`ActionResponse::artifact`](crate::ActionResponse::artifact). Its temporary file is removed
/// when it is dropped (an error, a rollback, a refused response).
pub struct StagedArtifact {
    id: String,
    name: String,
    content_type: String,
    size: u64,
    file: std::fs::File,
}

impl std::fmt::Debug for StagedArtifact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedArtifact")
            .field("name", &self.name)
            .field("content_type", &self.content_type)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl StagedArtifact {
    /// Its id (the ledger row's, pre-allocated).
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// The file name it will be downloaded as.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type it was staged with (it is always served as `application/octet-stream`).
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// Bytes.
    pub const fn size(&self) -> u64 {
        self.size
    }
}

/// Whether `content_type` is one `type/subtype` token of at most 127 characters.
fn valid_content_type(content_type: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    content_type.len() <= 127
        && content_type
            .split_once('/')
            .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
}

fn temp_error(error: std::io::Error) -> BackroomError {
    super::ingest::no_temp_file(error)
}

impl AdminContext {
    /// Stages `bytes` as an artifact named `name` of type `content_type`, for the
    /// action's response ([`ActionResponse::artifact`](crate::ActionResponse::artifact)). Only
    /// inside an action's body; written to a temporary file only (the kernel stores it after the
    /// action's work committed).
    ///
    /// # Errors
    ///
    /// `Invalid` outside an action's body; `422` for a bad content type or a file over the panel's
    /// `max_artifact_size`; `503` when no temporary file can be made.
    pub async fn stage_artifact(
        &self,
        name: &str,
        content_type: &str,
        bytes: impl Into<Bytes>,
    ) -> BackroomResult<StagedArtifact> {
        let bytes: Bytes = bytes.into();
        self.stage_artifact_stream(name, content_type, futures::stream::iter([Ok(bytes)]))
            .await
    }

    /// [`stage_artifact`](Self::stage_artifact) from a stream of chunks.
    ///
    /// # Errors
    ///
    /// As [`stage_artifact`](Self::stage_artifact), and the stream's own errors.
    pub async fn stage_artifact_stream<S>(
        &self,
        name: &str,
        content_type: &str,
        stream: S,
    ) -> BackroomResult<StagedArtifact>
    where
        S: Stream<Item = BackroomResult<Bytes>> + Send,
    {
        if self.upload_binding().is_none() {
            return Err(BackroomError::invalid(msg!("error.upload_outside_action")));
        }
        if !valid_content_type(content_type) {
            return Err(BackroomError::invalid(msg!("error.artifact_type")));
        }
        let rt = self.runtime().await?;
        // A destination that can't hold artifacts fails the body now, so its work rolls back.
        destination(&rt)?;
        let limit = rt.files().uploads.max_artifact_size;
        let file = tokio::task::spawn_blocking(tempfile::tempfile)
            .await
            .map_err(|error| BackroomError::Internal(error.to_string()))?
            .map_err(temp_error)?;
        // Review nit: the writes go through tokio's file (its blocking pool), not this task.
        let mut file = tokio::fs::File::from_std(file);
        let mut size: u64 = 0;
        let mut stream = std::pin::pin!(stream);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            size = size.saturating_add(chunk.len() as u64);
            if size > limit {
                return Err(BackroomError::invalid(msg!(
                    "error.artifact_too_large",
                    size = super::ingest::human_size(limit)
                )));
            }
            file.write_all(&chunk).await.map_err(temp_error)?;
        }
        file.flush().await.map_err(temp_error)?;
        file.seek(std::io::SeekFrom::Start(0)).await.map_err(temp_error)?;
        let file = file.into_std().await;
        // An artifact is charged to the hourly upload quota when it is stored; a
        // body that would exceed it fails now, before its work commits.
        if size > super::ingest::headroom(&rt, self).await? {
            return Err(BackroomError::RateLimited);
        }
        Ok(StagedArtifact {
            id: laravel::str::uuid7().to_string(),
            name: super::ingest::clean_name(name),
            content_type: content_type.to_owned(),
            size,
            file,
        })
    }
}

/// What a stored result names: the artifact's id, which route serves it, and its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StoredArtifact {
    /// The artifact's id.
    pub id: String,
    /// `run`, `approval` or `artifact`: the route that serves it.
    pub kind: String,
    /// The file name.
    pub name: String,
}

/// Who an artifact is published for.
pub(crate) struct Owner {
    pub(crate) kind: ActorKind,
    pub(crate) id: String,
    pub(crate) impersonation_id: Option<String>,
    pub(crate) tenant: Option<String>,
}

impl Owner {
    /// `ctx`'s actor, impersonation and tenant.
    pub(crate) fn of(rt: &PanelRuntime, ctx: &AdminContext) -> Self {
        Self {
            kind: ctx.actor.kind,
            id: ctx.actor.id.clone(),
            impersonation_id: ctx.impersonating().map(|live| live.id.clone()),
            tenant: rt.tenant_of(ctx).record_tenant(),
        }
    }
}

/// An immediate artifact's entitlement facts.
pub(crate) struct Facts<'a> {
    pub(crate) side_effect: SideEffect,
    pub(crate) target_ids: &'a [String],
}

fn later(now: Timestamp, by: std::time::Duration) -> Timestamp {
    now.checked_add(by).unwrap_or(Timestamp::MAX)
}

fn unavailable(error: impl std::fmt::Display) -> BackroomError {
    tracing::error!(error = %error, "backroom: storing an artifact failed");
    BackroomError::Unavailable(msg!("error.artifact_unavailable"))
}

/// The disk and destination artifacts are written to.
fn destination(rt: &PanelRuntime) -> BackroomResult<(String, String, String)> {
    let files = rt.files();
    let def = files.uploads.artifact_def();
    // Review (N, A m-1): boot checks the artifact disk only when the panel has file fields, upload
    // inputs or an explicit artifact disk, so every staging and publication checks it again.
    if let Some(problem) = super::dest::artifact_problem(files, &def) {
        tracing::error!(problem = %problem, "backroom: artifacts can't be stored on this disk");
        return Err(BackroomError::Config(format!("artifacts: {problem}")));
    }
    let disk = files.disk_of(&def).to_owned();
    let destination = files
        .fingerprint_of(&disk)
        .ok_or_else(|| unavailable(format!("disk `{disk}` has no destination")))?
        .to_owned();
    let parent = parent_of(&files.uploads.namespace, &def.directory);
    Ok((disk, destination, parent))
}

/// Stores `staged` for `owner` as an `attached` ledger row bound to `record_key`, and,
/// for an immediate artifact (`facts`), its `backroom_artifacts` row in the same transaction.
/// Outside any transaction (after the action's work committed).
///
/// # Errors
///
/// `500` for a destination that can't hold artifacts privately (logged); `503` for a storage
/// error or a write past its bound.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn publish(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    owner: &Owner,
    staged: StagedArtifact,
    record_key: &str,
    facts: Option<Facts<'_>>,
) -> BackroomResult<StoredArtifact> {
    super::dest::ready(rt).await?;
    // Before the admission and the quota: a destination that can't hold it charges nothing.
    let (disk_name, destination, parent) = destination(rt)?;
    // An ingress slot for the write, and the hourly quota, as an upload takes them
    // (charged to the requester `ctx` acts for).
    let _admission = super::admit(rt, &ctx.actor)?;
    let target = super::action_upload::artifact_target(action.name());
    super::ingest::charge(rt, ctx, res.slug(), &target, staged.size).await?;
    let ext = staged
        .name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| super::config::valid_extension(ext))
        .unwrap_or_else(|| "bin".to_owned());
    let key = format!("{parent}/{}.{ext}", laravel::str::random(40));
    let size = i64::try_from(staged.size).unwrap_or(i64::MAX);
    let now = crate::clock::timestamp();
    let bound = super::ingest::write_bound(rt);
    let id = staged.id.clone();
    let row = values! {
        id: id.clone(),
        panel: rt.id().to_owned(),
        // No token exists: a random value keeps the column unique.
        token_hash: super::token_hash(&laravel::str::random(64)),
        actor_kind: owner.kind.as_str(),
        actor_id: owner.id.clone(),
        resource: res.slug().to_owned(),
        target: target.clone(),
        disk: disk_name.clone(),
        destination: destination.clone(),
        object_key: key.clone(),
        parent: parent.clone(),
        object_hash: object_hash(&disk_name, &destination, &key),
        client_name: staged.name.clone(),
        content_type: staged.content_type.clone(),
        size: size,
        status: status::WRITING,
        tombstone: false,
        claim: 0_i64,
        created_at: now,
        deadline: later(now, bound),
        impersonation_id: owner.impersonation_id.clone(),
        tenant: owner.tenant.clone(),
        purpose: purpose::ARTIFACT,
    };
    crate::security::enforce::transaction(Some(None), async || {
        db::table(ledger::TABLE).insert(row).await?;
        Ok(())
    })
    .await?;
    super::hooks::point(super::hooks::Point::AfterReserve).await;
    let disk = laravel::storage::disk(&disk_name).map_err(unavailable)?;
    let file = tokio::fs::File::from_std(staged.file);
    let hold = super::hooks::work(super::hooks::Point::DuringWrite);
    let written = tokio::time::timeout(bound, disk.write_stream(&key, super::ingest::chunks(file, hold))).await;
    match written {
        Ok(Ok(())) => {}
        // The row stays `writing`: the sweeper claims it as a tombstone.
        Ok(Err(error)) => return Err(unavailable(error)),
        Err(_) => return Err(unavailable("the storage write timed out")),
    }
    super::hooks::point(super::hooks::Point::BeforePublish).await;
    let ttl = rt.files().uploads.artifact_ttl;
    let stored = StoredArtifact {
        id: id.clone(),
        kind: record_key.split(':').next().unwrap_or("artifact").to_owned(),
        name: staged.name.clone(),
    };
    let won = crate::security::enforce::transaction(Some(None), async || {
        crate::relations::sql::lock_key(
            ledger::TABLE,
            "id",
            None,
            Some(laravel::db::IntoExpr::into_expr(id.clone())),
        )
        .await?;
        let now = crate::clock::timestamp();
        let expires_at = later(now, ttl);
        let won = db::table(ledger::TABLE)
            .filter(
                col("id").eq(id.clone())
                    & col("panel").eq(rt.id().to_owned())
                    & col("status").eq(status::WRITING)
                    & col("claim").eq(0_i64)
                    & col("deadline").gt(now),
            )
            .update(values! { status: status::ATTACHED, deadline: expires_at, record_key: record_key.to_owned(), attached_at: now })
            .await?;
        if won == 0 {
            return Ok(false);
        }
        if let Some(facts) = &facts {
            db::table(TABLE)
                .insert(values! {
                    id: id.clone(),
                    panel: rt.id().to_owned(),
                    requested_by_kind: owner.kind.as_str(),
                    requested_by_id: owner.id.clone(),
                    impersonation_id: owner.impersonation_id.clone(),
                    tenant: owner.tenant.clone(),
                    resource_slug: res.slug().to_owned(),
                    action_name: action.name().to_owned(),
                    side_effect: facts.side_effect.as_str(),
                    target_ids_json: serde_json::to_string(facts.target_ids).unwrap_or_else(|_| "[]".to_owned()),
                    created_at: now,
                    expires_at: expires_at,
                })
                .await?;
        }
        Ok(true)
    })
    .await?;
    if !won {
        if let Err(error) = disk.delete(&key).await {
            tracing::warn!(error = %error, "backroom: deleting an unpublished artifact failed; the sweeper retries");
        }
        return Err(BackroomError::Unavailable(msg!("error.artifact_unavailable")));
    }
    Ok(stored)
}

/// The temporary file as a stream of chunks for the storage write.
/// [`publish`] for after-commit work: a failure is logged and leaves no artifact.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn publish_logged(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    owner: &Owner,
    staged: StagedArtifact,
    record_key: &str,
    facts: Option<Facts<'_>>,
) -> Option<StoredArtifact> {
    match publish(rt, ctx, res, action, owner, staged, record_key, facts).await {
        Ok(stored) => Some(stored),
        Err(error) => {
            tracing::warn!(error = %error, action = action.name(), "backroom: an action's artifact couldn't be stored; its work stands");
            None
        }
    }
}

#[derive(Clone, Debug, laravel::db::FromRow)]
struct Row {
    disk: String,
    destination: String,
    object_key: String,
    parent: String,
    client_name: String,
    content_type: String,
    size: i64,
    impersonation_id: Option<String>,
}

/// The ledger row of artifact `id` bound to `record_key`, when it is live and on the current
/// destination.
async fn row(rt: &PanelRuntime, id: &str, record_key: &str) -> BackroomResult<Option<Row>> {
    let now = crate::clock::timestamp();
    let row: Option<Row> = db::table(ledger::TABLE)
        .select([
            col("disk"),
            col("destination"),
            col("object_key"),
            col("parent"),
            col("client_name"),
            col("content_type"),
            col("size"),
            col("impersonation_id"),
        ])
        .filter(
            col("id").eq(id.to_owned())
                & col("panel").eq(rt.id().to_owned())
                & col("purpose").eq(purpose::ARTIFACT)
                & col("status").eq(status::ATTACHED)
                & col("record_key").eq(record_key.to_owned())
                & col("deadline").gt(now),
        )
        .first()
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let files = rt.files();
    let def = files.uploads.artifact_def();
    let parent = parent_of(&files.uploads.namespace, &def.directory);
    let active = files
        .active_pairs()
        .iter()
        .any(|(disk, print)| *disk == row.disk && *print == row.destination);
    let current = active
        && row.parent == parent
        && is_canonical(&row.object_key)
        && key_parent(&row.object_key) == Some(parent.as_str());
    Ok(current.then_some(row))
}

/// Which route an artifact is served by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `/runs/{id}/artifact`.
    Run,
    /// `/approvals/{id}/artifact`.
    Approval,
    /// `/artifacts/{id}`.
    Immediate,
}

impl Kind {
    pub(crate) fn parse(kind: &str) -> Option<Self> {
        match kind {
            "run" => Some(Self::Run),
            "approval" => Some(Self::Approval),
            "artifact" => Some(Self::Immediate),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Approval => "approval",
            Self::Immediate => "artifact",
        }
    }
}

/// The facts the stored-output rule reads, for one artifact holder.
struct Holder {
    requested_by_kind: ActorKind,
    requested_by_id: String,
    tenant: Option<String>,
    side_effect: SideEffect,
    resource_slug: String,
    action_name: String,
    target_ids: Vec<String>,
    /// The artifact the stored result names, with the record key it is bound to.
    artifact: Option<(String, String)>,
}

fn stored_artifact(result: Option<&Value>) -> Option<StoredArtifact> {
    result
        .and_then(|result| result.get("artifact"))
        .and_then(|artifact| serde_json::from_value(artifact.clone()).ok())
}

#[derive(laravel::db::FromRow)]
struct ImmediateRow {
    requested_by_kind: ActorKind,
    requested_by_id: String,
    tenant: Option<String>,
    resource_slug: String,
    action_name: String,
    side_effect: SideEffect,
    target_ids_json: String,
}

async fn holder(rt: &PanelRuntime, kind: Kind, id: &str) -> BackroomResult<Option<Holder>> {
    Ok(match kind {
        Kind::Run => {
            let Some(run) = crate::runs::find_on(rt.id(), id).await? else {
                return Ok(None);
            };
            if run.panel != rt.id() {
                return Ok(None);
            }
            let result: Option<Value> = run
                .result_json
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok());
            let artifact = stored_artifact(result.as_ref())
                .filter(|stored| stored.kind == "run")
                .map(|stored| (stored.id, super::action_upload::run_key(&run.id)));
            Some(Holder {
                requested_by_kind: run.requested_by_kind,
                requested_by_id: run.requested_by_id.clone(),
                tenant: run.tenant.clone(),
                side_effect: run.side_effect,
                resource_slug: run.resource_slug.clone(),
                action_name: run.action_name.clone(),
                target_ids: run.target_ids(),
                artifact,
            })
        }
        Kind::Approval => {
            let Some(approval) = crate::approvals::find_on(rt.id(), id).await? else {
                return Ok(None);
            };
            if approval.panel != rt.id() {
                return Ok(None);
            }
            let artifact = stored_artifact(approval.result.as_ref())
                .filter(|stored| stored.kind == "approval")
                .map(|stored| (stored.id, super::action_upload::approval_key(&approval.id)));
            Some(Holder {
                requested_by_kind: approval.requested_by_kind,
                requested_by_id: approval.requested_by_id.clone(),
                tenant: approval.tenant.clone(),
                side_effect: approval.side_effect,
                resource_slug: approval.resource_slug.clone(),
                action_name: approval.action_name.clone(),
                target_ids: approval.target_ids.0.clone(),
                artifact,
            })
        }
        Kind::Immediate => {
            let row: Option<ImmediateRow> = db::table(TABLE)
                .select([
                    col("requested_by_kind"),
                    col("requested_by_id"),
                    col("tenant"),
                    col("resource_slug"),
                    col("action_name"),
                    col("side_effect"),
                    col("target_ids_json"),
                ])
                .filter(col("id").eq(id.to_owned()) & col("panel").eq(rt.id().to_owned()))
                .first()
                .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            Some(Holder {
                requested_by_kind: row.requested_by_kind,
                requested_by_id: row.requested_by_id,
                tenant: row.tenant,
                side_effect: row.side_effect,
                resource_slug: row.resource_slug,
                action_name: row.action_name,
                target_ids: serde_json::from_str(&row.target_ids_json).unwrap_or_default(),
                artifact: Some((id.to_owned(), format!("artifact:{id}"))),
            })
        }
    })
}

/// Whether `ctx`'s actor gets `holder`'s output.
async fn entitled(rt: &PanelRuntime, ctx: &AdminContext, holder: &Holder) -> bool {
    if ctx.actor.kind != holder.requested_by_kind || ctx.actor.id != holder.requested_by_id {
        return false;
    }
    let Some(res) = rt.resource(&holder.resource_slug) else {
        return false;
    };
    let Some(action) = res.action(&holder.action_name) else {
        return false;
    };
    crate::runs::entitled_to_output(
        ctx,
        holder.tenant.as_deref(),
        holder.side_effect,
        res.as_ref(),
        action.as_ref(),
        &holder.target_ids,
    )
    .await
}

fn same_impersonation(ctx: &AdminContext, row: &Row) -> bool {
    ctx.impersonating().map(|live| live.id.as_str()) == row.impersonation_id.as_deref()
}

/// The artifact `kind` / `id` serves to `ctx`'s actor. Every refusal is `404`.
///
/// # Errors
///
/// `404` for every refusal; the database's error; `503` before the stale check.
pub(crate) async fn locate(rt: &PanelRuntime, ctx: &AdminContext, kind: Kind, id: &str) -> BackroomResult<Located> {
    super::dest::ready(rt).await?;
    let holder = holder(rt, kind, id).await?.ok_or(BackroomError::NotFound)?;
    let (artifact, record_key) = holder.artifact.clone().ok_or(BackroomError::NotFound)?;
    if !entitled(rt, ctx, &holder).await {
        return Err(BackroomError::NotFound);
    }
    let row = row(rt, &artifact, &record_key).await?.ok_or(BackroomError::NotFound)?;
    if !same_impersonation(ctx, &row) {
        return Err(BackroomError::NotFound);
    }
    Ok(Located {
        disk: row.disk,
        key: row.object_key,
        binding: Binding::Managed {
            name: row.client_name,
            content_type: super::serve::OCTET_STREAM.to_owned(),
        },
    })
}

/// The path of an artifact's route under `base` (an API mount).
fn route(base: &str, kind: Kind, holder_id: &str) -> String {
    let base = base.trim_end_matches('/');
    match kind {
        Kind::Run => format!("{base}/runs/{holder_id}/artifact"),
        Kind::Approval => format!("{base}/approvals/{holder_id}/artifact"),
        Kind::Immediate => format!("{base}/artifacts/{holder_id}"),
    }
}

/// The URL `ctx`'s surface fetches an artifact from, if it has one.
async fn url_for(rt: &PanelRuntime, ctx: &AdminContext, kind: Kind, holder_id: &str, single: bool) -> Option<String> {
    match ctx.surface {
        Surface::Web => rt.session_api().map(|api| route(&api, kind, holder_id)),
        // A grant is minted on a single-object read only, never per list row.
        Surface::Mcp => {
            if single && let Some(url) = crate::oauth::grants::attach_artifact(rt, ctx, kind.as_str(), holder_id).await
            {
                return Some(url);
            }
            // The Bearer path only for a token the API accepts (no OAuth resource
            // binding to the MCP mount); otherwise metadata alone.
            let token = ctx.actor.token_id.as_deref()?;
            let record = crate::security::tokens::find_on(rt.id(), token).await.ok().flatten()?;
            if record.oauth_resource.is_some() {
                return None;
            }
            rt.api_path().map(|api| route(&api, kind, holder_id))
        }
        _ => rt.api_path().map(|api| route(&api, kind, holder_id)),
    }
}

/// The `artifact` member of a stored result `object` held by `kind` / `holder_id`, as
/// `ctx`'s entitled actor sees it: `artifact: { name, type, size }` and, where the surface has a
/// URL, `download: { name, url }`. The stored member is removed when the artifact is gone (or the
/// viewer isn't in its impersonation). `single` is a single-object read (MCP grants are minted only
/// there).
pub(crate) async fn project(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    object: &mut serde_json::Map<String, Value>,
    holder_id: &str,
    single: bool,
) {
    let Some(stored) = object
        .remove("artifact")
        .and_then(|artifact| serde_json::from_value::<StoredArtifact>(artifact).ok())
    else {
        return;
    };
    let Some(kind) = Kind::parse(&stored.kind) else {
        return;
    };
    let holder_id = if kind == Kind::Immediate {
        stored.id.as_str()
    } else {
        holder_id
    };
    let record_key = match kind {
        Kind::Run => super::action_upload::run_key(holder_id),
        Kind::Approval => super::action_upload::approval_key(holder_id),
        Kind::Immediate => format!("artifact:{holder_id}"),
    };
    let Ok(Some(row)) = row(rt, &stored.id, &record_key).await else {
        return;
    };
    if !same_impersonation(ctx, &row) {
        return;
    }
    object.insert(
        "artifact".to_owned(),
        json!({ "name": row.client_name, "type": row.content_type, "size": row.size }),
    );
    if let Some(url) = url_for(rt, ctx, kind, holder_id, single).await {
        object.insert("download".to_owned(), json!({ "name": row.client_name, "url": url }));
    }
}

/// The reply of an execution that published `stored`, held by `holder_id`: `artifact`
/// metadata and, where `ctx`'s surface can fetch it, the kernel's `download`.
pub(crate) async fn into_reply(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    response: &mut crate::ActionResponse,
    stored: &StoredArtifact,
    holder_id: &str,
) {
    let mut object = serde_json::Map::new();
    object.insert(
        "artifact".to_owned(),
        serde_json::to_value(stored).unwrap_or(Value::Null),
    );
    project(rt, ctx, &mut object, holder_id, true).await;
    response.wire_artifact = object.remove("artifact");
    response.download = object
        .remove("download")
        .and_then(|download| serde_json::from_value(download).ok());
}

/// `backroom:prune`'s step: deletes immediate artifacts' entitlement rows past
/// `expires_at`, every panel's. The ledger rows age out by their own deadline.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn prune(now: Timestamp) -> BackroomResult<u64> {
    Ok(db::table(TABLE).filter(col("expires_at").lt(now)).delete().await?)
}
