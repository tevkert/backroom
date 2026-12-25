//! Running an action now: its transaction and key claim, the checks of its response, and revealing
//! a secret.

use super::*;

/// The connection an action's transaction runs on: the target model's (the default connection for
/// stores without one).
pub(crate) fn action_connection(res: &dyn ErasedResource) -> Option<Option<&'static str>> {
    Some(res.store().db_connection().unwrap_or(None))
}

/// Fails, as the action's own failure, when a response offers an unsafe download, links an
/// unknown resource, or opens a link that doesn't resolve (a programming error, logged). Returns
/// the response's checked `open` link, to store and to filter per viewer.
pub(crate) fn check_response(
    rt: &PanelRuntime,
    action: &dyn ErasedAction,
    response: &ActionResponse,
) -> BackroomResult<Option<crate::link::ResolvedOpen>> {
    let problem = if response
        .download
        .as_ref()
        .is_some_and(|download| !safe_download_url(&download.url))
    {
        Some("an unsafe download URL")
    } else if response
        .visit
        .as_ref()
        .is_some_and(|visit| rt.resource(&visit.resource).is_none())
    {
        Some("a link to an unknown resource")
    } else if response.reveal.is_some() && !action.reveals() {
        Some("a secret, but the action doesn't declare `reveals`")
    } else if response.artifact.is_some() && response.download.is_some() {
        // One file to fetch.
        Some("both a download and an artifact")
    } else if response.artifact.is_some() && action.reveals() {
        Some("an artifact, but the action reveals a secret")
    } else {
        None
    };
    if let Some(problem) = problem {
        tracing::error!(action = action.name(), "backroom: the action's response has {problem}");
        return Err(BackroomError::Internal(format!("the action's response has {problem}")));
    }
    let problem = response
        .view
        .as_ref()
        .and_then(|view| {
            crate::view::problem(rt, view).map(|problem| format!("the action's view is invalid: {problem}"))
        })
        .or_else(|| {
            response
                .reveal
                .as_ref()
                .and_then(crate::action::Secret::problem)
                .map(|problem| format!("the action's secret is invalid: {problem}"))
        });
    if let Some(problem) = problem {
        tracing::error!(action = action.name(), problem = %problem, "backroom: the action's response is invalid");
        return Err(BackroomError::Internal(problem));
    }
    response
        .open
        .as_ref()
        .map(|link| link.resolve_stored(rt, crate::link::Allowed::Https))
        .transpose()
        .inspect_err(|error| {
            tracing::error!(action = action.name(), error = %error, "backroom: the action's `open` link doesn't resolve");
        })
}

/// `visit`, kept only when `ctx`'s actor may open that record: its scoped `Op::Get` finds it and the
/// actor reads its key.
pub(crate) async fn visible_visit(rt: &PanelRuntime, ctx: &AdminContext, visit: Option<Visit>) -> Option<Visit> {
    let visit = visit?;
    let res = rt.resource(&visit.resource)?;
    if !res
        .field(res.id_field())
        .is_some_and(|field| can_read_field(&ctx.actor, field))
    {
        return None;
    }
    let scope = authorize(res.as_ref(), ctx, Op::Get).await.ok()?;
    res.store()
        .get(ctx, visit.id.clone(), scope)
        .await
        .ok()
        .flatten()
        .map(|_| visit)
}

/// A response as an approval stores it: `{ result, message, tone, visit, download, open, view? }`,
/// with the checked `open` link in full (each viewer gets it filtered) and the view in its stored
/// form.
pub(super) fn stored(response: &ActionResponse, open: Option<&crate::link::ResolvedOpen>) -> Value {
    let mut stored = json!({
        "result": response.data,
        "message": response.message,
        "tone": response.tone,
        "visit": response.visit,
        "download": response.download,
        "open": open,
    });
    if let Some(view) = &response.view {
        stored["view"] = crate::view::StoredView::encode(view).as_value().clone();
    }
    if let Some(outcomes) = &response.outcomes {
        stored["outcomes"] = json!(outcomes);
    }
    stored
}

/// How long a keyed direct action that got `BUSY` before its body keeps retrying its pre-body
/// phase (SQLite's default busy timeout): the winner of its key commits within it unless its body
/// runs longer, in which case the loser re-reads the ledger and, finding nothing, answers `503`.
const CLAIM_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);
/// The first pause between those retries; each doubles it, up to [`CLAIM_RETRY_MAX`].
const CLAIM_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(5);
/// The longest pause between those retries.
const CLAIM_RETRY_MAX: std::time::Duration = std::time::Duration::from_millis(100);

/// A direct run: the targets are verified inside the action's transaction, on the target model's
/// connection, with row locks, so a target that left the scope or the base clause since the
/// request never reaches the body. A failure while verifying is audited as a denied request; one
/// after it as a failed run.
///
/// A keyed run claims its key in the ledger (`done:<audit id>`): on the default connection inside
/// the action's transaction, just before the body (a rollback releases it); on a named
/// connection as a `reserved` row committed first and settled after, released only when nothing
/// committed (a COMMIT whose outcome is unknown keeps it `reserved`).
pub(super) async fn run_now(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
) -> BackroomResult<ActionOutcome> {
    if checks.action.reveals() && checks.builtin.is_none() {
        // Boxed: the reveal path is a large future of its own.
        return Box::pin(run_reveal(rt, ctx, checks)).await;
    }
    let (res, action, builtin) = (checks.res, checks.action, checks.builtin);
    let slug = res.slug();
    let action_name = action.name();
    let skips = action.on_refusal() == OnRefusal::SkipAndReport;
    let connection = action_connection(res);
    let ledger = checks.ledger_key();
    // The ledger lives on the default connection: a named one can't share the claim's transaction.
    let reserved = ledger.is_some() && connection != Some(None);
    #[cfg(feature = "testing")]
    if ledger.is_some() {
        crate::testing::claim_point().await;
    }
    // The reservation's claim, on a named connection.
    let mut reservation = None;
    if let Some(key) = ledger.as_ref().filter(|_| reserved) {
        let claimed = transaction(Some(None), async || {
            ledger_claim(key, &checks.request_hash, &Receipt::Done(None), Some(RESERVED)).await
        })
        .await?;
        let Some(claim_id) = claimed else {
            return lost_claim(ctx, key, &checks.request_hash).await;
        };
        reservation = Some((key, claim_id));
    }
    // The execution that holds this run's input files (`exec:<uuid7>`). On the default
    // connection they are consumed inside the action's transaction, after the key's claim: a
    // rollback leaves them `ready`. Elsewhere (a named connection, or no transaction) they are
    // consumed in a commit of their own first, and given back unless the work committed.
    let exec = crate::files::action_upload::exec_key();
    let inputs_in_tx = connection == Some(None);
    let mut sealed = checks.request.input.clone();
    if builtin.is_none() && !inputs_in_tx {
        let consumed = transaction(Some(None), async || {
            crate::files::action_upload::consume(
                rt,
                ctx,
                res,
                action,
                &mut sealed,
                &exec,
                Some(crate::files::action_upload::exec_purge_after()),
            )
            .await
        })
        .await;
        if let Err(error) = consumed {
            if let Some((key, claim_id)) = &reservation {
                release_logged(key, claim_id, "a key-ledger reservation").await;
            }
            return Err(error);
        }
    }
    let sealed = sealed;
    // Whether the work itself failed (laravel then never sent `COMMIT`).
    let work_failed = AtomicBool::new(false);
    let verified = AtomicBool::new(false);
    let title: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    // The keys the last attempt ran on and the targets it rejected: an action that skips what it
    // can't run runs on what its own attempt selected, never on the request's list.
    let selected: std::sync::Mutex<(Vec<String>, Vec<SkippedTarget>)> = std::sync::Mutex::new((Vec::new(), Vec::new()));
    // A claim inside the action's transaction: on SQLite, two requests with one key that both read
    // their targets first can't both upgrade to a write, and the loser gets `BUSY` before its body.
    let claims_in_tx = ledger.is_some() && !reserved;
    let mut attempts = 0;
    let started = std::time::Instant::now();
    let mut pause = CLAIM_RETRY_FIRST;
    // A built-in that lost a race on SQLite (`BUSY`) retries and answers `404` like the other
    // databases do; a keyed action that got `BUSY` before its body retries its pre-body phase
    // (its targets and claim) with backoff for up to [`CLAIM_PATIENCE`]: a winner holding the
    // write lock through its body commits its claim in that time, and the next attempt answers
    // its receipt. Author code never runs twice.
    let (result, ended) = loop {
        attempts += 1;
        // Boxed: the action's whole body lives in this future, and `run_now`'s own frame stays
        // small enough for a test thread's 2 MiB stack in debug builds.
        let (result, ended) = Box::pin(transaction_ended(connection, async || {
            // Each attempt starts unverified: a retry that loses at `load_targets` is a denied or
            // missing request, not a failed run.
            verified.store(false, Ordering::Relaxed);
            // Boxed, like the built-in's work below: each keeps this closure's frame small.
            let checks::Selection {
                rows,
                mut keys,
                mut rejected,
            } = Box::pin(checks.select()).await?;
            let target_ids = &keys;
            let mut targets = json!({ "target_ids": target_ids });
            if skips {
                targets["skipped"] = json!(rejected.len());
            }
            if let Ok(mut slot) = selected.lock() {
                *slot = (keys.clone(), rejected.clone());
            }
            #[cfg(feature = "testing")]
            if ledger.is_some() && !reserved {
                crate::testing::target_read_point().await;
            }
            // The claim inside the action's transaction, settled in it too.
            let claim = match ledger.as_ref().filter(|_| !reserved) {
                Some(key) => match ledger_claim(key, &checks.request_hash, &Receipt::Done(None), None).await? {
                    Some(claim_id) => Some((key, claim_id)),
                    None => return Err(BackroomError::Conflict(DUPLICATE_KEY.into())),
                },
                None => None,
            };
            if let Some(builtin) = builtin {
                verified.store(true, Ordering::Relaxed);
                let scope = target_scope(res, &checks.target_ctx, checks.action_scope.clone()).await?;
                let (response, audit_id) = Box::pin(crate::lifecycle::apply(
                    rt,
                    &checks.target_ctx,
                    res,
                    builtin,
                    crate::lifecycle::Checked {
                        target_ids,
                        rows: &rows,
                        scope,
                    },
                    None,
                ))
                .await?;
                settle_in(claim.as_ref(), audit_id.clone()).await?;
                return Ok((response, None, audit_id));
            }
            // The input files, consumed in this transaction after the claim.
            let mut input = sealed.clone();
            if inputs_in_tx {
                crate::files::action_upload::consume(
                    rt,
                    ctx,
                    res,
                    action,
                    &mut input,
                    &exec,
                    Some(crate::files::action_upload::exec_purge_after()),
                )
                .await?;
            }
            // An unkeyed call is its own reservation: its `CallKey` is fresh.
            let call = call_key(
                rt,
                ctx,
                slug,
                action_name,
                &checks.key.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            );
            let mut run_ctx = checked_context(res, ctx, target_ids, checks.action_scope.clone(), true, None)
                .await?
                .with_call_key(call)
                .with_upload_binding(crate::files::action_upload::UploadBinding::new(
                    res,
                    action,
                    exec.clone(),
                ));
            let row_title = match rows.as_slice() {
                [only] => audit::safe_title(rt, res, only),
                _ => None,
            };
            if let Ok(mut slot) = title.lock() {
                slot.clone_from(&row_title);
            }
            verified.store(true, Ordering::Relaxed);
            let snapshot = crate::tenancy::Snapshot::take(rt, &checks.target_ctx, res, target_ids).await?;
            let worked = async {
                let miss = Box::pin(crate::transitions::prepare(
                    rt,
                    res,
                    action,
                    &mut run_ctx,
                    &mut keys,
                    &mut rejected,
                ))
                .await?;
                if skips {
                    targets = json!({"target_ids": keys, "skipped": rejected.len()});
                    if let Ok(mut slot) = selected.lock() {
                        *slot = (keys.clone(), rejected);
                    }
                }
                let result = match miss {
                    Some(response) => response,
                    None => {
                        action
                            .run_json(&run_ctx.in_action(action.name()), keys.clone(), input)
                            .await?
                    }
                };
                snapshot.verify(rt, &checks.target_ctx, res).await?;
                let open = check_response(rt, action, &result)?;
                Ok::<_, BackroomError>((result, open))
            }
            .await;
            let (result, open) = match worked {
                Ok(worked) => worked,
                Err(error) => {
                    work_failed.store(true, Ordering::Relaxed);
                    return Err(error);
                }
            };
            #[cfg(feature = "testing")]
            if crate::testing::after_body_fails() {
                return Err(BackroomError::Busy);
            }
            let entry = AuditEntry::new("action.executed", Outcome::Ok)
                .resource(slug)
                .action(action_name)
                .single_target(&keys)
                .title(row_title)
                .before(targets.clone());
            let audit_id = Some(audit::record_returning_id(ctx, entry).await?);
            settle_in(claim.as_ref(), audit_id.clone()).await?;
            Ok((result, open, audit_id))
        }))
        .await;
        if !matches!(result, Err(BackroomError::Busy)) {
            break (result, ended);
        }
        if claims_in_tx && !verified.load(Ordering::Relaxed) {
            if started.elapsed() >= CLAIM_PATIENCE {
                break (result, ended);
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(CLAIM_RETRY_MAX);
            // The winner may have committed meanwhile: its receipt answers before this request
            // reads its targets again (which the winner's body may have changed).
            if let Some(key) = &ledger
                && ledger_find(key).await?.is_some()
            {
                return lost_claim(ctx, key, &checks.request_hash).await;
            }
        } else if builtin.is_none() || attempts >= 3 {
            break (result, ended);
        }
    };
    // The input files follow the work. Released once it committed, or when the body
    // succeeded and what came after it (the audit row, the claim's settle, the COMMIT) ended with
    // an outcome laravel can't confirm. Given back when the work failed or never started (only
    // the separately consumed ones need it: on the default connection the rollback already gave
    // them back, and an unconfirmed one leaves them for the sweeper after `purge_after`).
    if builtin.is_none() {
        let worked = !work_failed.load(Ordering::Relaxed) && verified.load(Ordering::Relaxed);
        let release = match ended {
            Ended::Committed => true,
            Ended::Unknown => worked,
            Ended::RolledBack => false,
        };
        if release {
            crate::files::action_upload::release_logged(rt.id(), &exec).await;
        } else if !inputs_in_tx {
            crate::files::action_upload::restore_logged(rt.id(), &exec).await;
        }
    }
    // Any error before the body: a winner's receipt, once it is there, answers instead (the
    // winner may have committed between the last look and this attempt's target checks), and no
    // `denied` row is written for a request that replays.
    let result = match result {
        Err(error) if claims_in_tx && !verified.load(Ordering::Relaxed) => {
            if let Some(key) = &ledger
                && ledger_find(key).await?.is_some()
            {
                return lost_claim(ctx, key, &checks.request_hash).await;
            }
            Err(error)
        }
        result => result,
    };
    // A reservation on a named connection follows what its transaction did: settled `done` once
    // the work committed (even when after-commit work then failed); released when the body never
    // started (the begin failed, or the targets were refused: that connection only read); and
    // otherwise kept `reserved` so a repeat is `outcome_unknown` and never runs a started body
    // twice.
    if let Some((key, claim_id)) = &reservation {
        match ended {
            Ended::Committed => {
                let audit_id = result.as_ref().ok().and_then(|(_, _, audit_id)| audit_id.clone());
                let settled = transaction(Some(None), async || {
                    ledger_settle(key, claim_id, &Receipt::Done(audit_id.clone()), Some(DONE)).await
                })
                .await;
                if let Err(error) = settled {
                    // The work committed; the reservation still holds the key (`outcome_unknown`).
                    tracing::error!(error = %error, "backroom: failed to settle a key-ledger reservation");
                }
            }
            Ended::RolledBack => release_logged(key, claim_id, "a key-ledger reservation").await,
            // The body never started: this connection only read its targets.
            Ended::Unknown if !verified.load(Ordering::Relaxed) => {
                release_logged(key, claim_id, "a key-ledger reservation").await;
            }
            Ended::Unknown => {
                tracing::error!(
                    "backroom: a keyed action's body failed or its commit did; its key stays reserved (outcome unknown)"
                );
            }
        }
    }
    let result = match result {
        Ok((response, open, _)) => Ok((response, open)),
        // A concurrent request with this key won the claim: answer as its replay.
        Err(BackroomError::Conflict(message)) if message == DUPLICATE_KEY => {
            return match &ledger {
                Some(key) => lost_claim(ctx, key, &checks.request_hash).await,
                None => Err(BackroomError::Conflict(message)),
            };
        }
        Err(error) => Err(error),
    };
    let title = title.into_inner().unwrap_or_default();
    let (keys, rejected) = selected.into_inner().unwrap_or_default();
    let target_ids = &keys;
    match result {
        Ok((mut response, open)) => {
            // Only the kernel says what happened to each target.
            response.outcomes = skips.then(|| TargetOutcomes::new(keys.len() as u64, rejected));
            // Only the kernel describes a stored artifact.
            response.wire_artifact = None;
            // An immediate artifact, stored now that the work committed; a failure
            // leaves the work standing and the reply without a download.
            if let Some(staged) = response.artifact.take() {
                let id = staged.id().to_owned();
                let owner = crate::files::artifacts::Owner::of(rt, ctx);
                let facts = crate::files::artifacts::Facts {
                    side_effect: action.side_effect(),
                    target_ids,
                };
                let record_key = format!("artifact:{id}");
                if let Some(stored) = crate::files::artifacts::publish_logged(
                    rt,
                    ctx,
                    res,
                    action,
                    &owner,
                    staged,
                    &record_key,
                    Some(facts),
                )
                .await
                {
                    crate::files::artifacts::into_reply(rt, ctx, &mut response, &stored, &id).await;
                }
            }
            Ok(completed(rt, ctx, response, open).await)
        }
        Err(error) => {
            // A run that skips what it can't run failed on the targets it selected, as its
            // success would have been audited.
            let ran = Ran {
                target_ids: &keys,
                skipped: skips.then_some(rejected.len()),
            };
            Err(failed(ctx, checks, verified.load(Ordering::Relaxed), title, Some(ran), error).await)
        }
    }
}

/// A direct run's reply: the record link only if the caller may open it, the `open` link and
/// the view as the caller may see them.
async fn completed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    mut response: ActionResponse,
    open: Option<crate::link::ResolvedOpen>,
) -> ActionOutcome {
    response.visit = visible_visit(rt, ctx, response.visit.take()).await;
    response.open = None;
    response.wire_open = match open {
        Some(open) => open.for_viewer(rt, ctx, true).await,
        None => None,
    };
    response.wire_view = match &response.view {
        Some(view) => Some(crate::view::project(rt, ctx, view.clone()).await),
        None => None,
    };
    ActionOutcome::Completed { response }
}

/// The targets a verified attempt ran on, and how many it skipped (only for an action that skips
/// what it can't run).
struct Ran<'a> {
    target_ids: &'a [String],
    skipped: Option<usize>,
}

/// A direct run's failure, audited: a refusal before the targets were verified as the request's
/// `denied` row, anything after as the run's `denied` or `error` row, on the targets the attempt
/// ran on (`ran`, else the request's).
async fn failed(
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
    verified: bool,
    title: Option<String>,
    ran: Option<Ran<'_>>,
    error: BackroomError,
) -> BackroomError {
    if !verified {
        if error.is_forbidden() {
            audit::record_denied(ctx, checks.denied()).await;
        }
        return error;
    }
    let outcome = if error.is_forbidden() {
        Outcome::Denied
    } else {
        Outcome::Error
    };
    let entry = AuditEntry::new(
        checks.builtin.map_or("action.executed", |builtin| builtin.event),
        outcome,
    )
    .resource(checks.res.slug())
    .action(checks.action.name())
    .title(title);
    let entry = match ran {
        Some(Ran { target_ids, skipped }) => {
            let mut before = json!({ "target_ids": target_ids });
            if let Some(skipped) = skipped {
                before["skipped"] = json!(skipped);
            }
            entry.single_target(target_ids).before(before)
        }
        None => entry
            .single_target(&checks.request.target_ids)
            .before(json!({ "target_ids": checks.request.target_ids })),
    };
    audit::record_denied(ctx, entry).await;
    error
}

/// Refused before a reveal's body when the default connection is inside a transaction.
const REVEAL_NESTED: &str = "Actions that reveal a secret can't run inside a database transaction.";

/// `409` when this task's queries on the default connection already run inside a transaction: a
/// reveal's reservation must commit for real, not as a savepoint an outer rollback could undo.
pub(crate) async fn refuse_inside_transaction() -> BackroomResult<()> {
    let nested = db::transaction(async |tx: &mut db::Transaction<'_>| Ok(tx.level() > 1))
        .await
        .map_err(BackroomError::from_laravel)?;
    if nested {
        return Err(BackroomError::Conflict(REVEAL_NESTED.into()));
    }
    Ok(())
}

/// A direct run of a `reveals` action: a committed reservation, not a retry.
///
/// It refuses inside a caller's transaction (the reservation must be a root commit), checks the
/// targets and `can_run` before reserving (a refusal reserves nothing), then commits the key's
/// `reveal` row as `reserved` in its own transaction. The body runs in its own transaction, which
/// marks the row `done` with the secret's label as it commits (after it, on a named connection).
/// A failure before the body releases the key (its transaction only read); a failure in or after
/// the body, whose side effects can't be undone or confirmed rolled back, or a COMMIT whose outcome is unknown,
/// keeps it `reserved`, so a repeat is `outcome_unknown`, never a second run.
async fn run_reveal(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    checks: &RequestChecks<'_>,
) -> BackroomResult<ActionOutcome> {
    let (res, action) = (checks.res, checks.action);
    let (slug, action_name) = (res.slug(), action.name());
    let target_ids = &checks.request.target_ids;
    let key = checks
        .ledger_key()
        .ok_or_else(|| BackroomError::Internal("a reveal without an idempotency key".to_owned()))?;
    refuse_inside_transaction().await?;
    // The selection first (`RequestChecks`'s step 4): a missing target or a `can_run` refusal
    // reserves nothing.
    let checked = async {
        let rows = checks.load(false).await?;
        checks.check_marker(&rows).await
    }
    .await;
    if let Err(error) = checked {
        return Err(failed(ctx, checks, false, None, None, error).await);
    }
    #[cfg(feature = "testing")]
    crate::testing::claim_point().await;
    let claimed = transaction(Some(None), async || {
        ledger_claim(&key, &checks.request_hash, &Receipt::Reveal, Some(RESERVED)).await
    })
    .await?;
    let Some(claim_id) = claimed else {
        return lost_claim(ctx, &key, &checks.request_hash).await;
    };
    let connection = action_connection(res);
    // The ledger lives on the default connection: there the row settles with the body's commit.
    let with_body = connection == Some(None);
    let call = call_key(rt, ctx, slug, action_name, key.idempotency_key);
    let verified = AtomicBool::new(false);
    let title: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let (result, ended) = transaction_ended(connection, async || {
        let rows = checks.select().await?.rows;
        let run_ctx = checked_context(res, ctx, target_ids, checks.action_scope.clone(), true, None)
            .await?
            .with_call_key(call.clone());
        let row_title = match rows.as_slice() {
            [only] => audit::safe_title(rt, res, only),
            _ => None,
        };
        if let Ok(mut slot) = title.lock() {
            slot.clone_from(&row_title);
        }
        verified.store(true, Ordering::Relaxed);
        let snapshot = crate::tenancy::Snapshot::take(rt, &checks.target_ctx, res, target_ids).await?;
        let response = action
            .run_json(
                &run_ctx.in_action(action.name()),
                target_ids.clone(),
                checks.request.input.clone(),
            )
            .await?;
        snapshot.verify(rt, &checks.target_ctx, res).await?;
        let open = check_response(rt, action, &response)?;
        let label = response.reveal.as_ref().map(|secret| secret.label().to_owned());
        let mut entry = AuditEntry::new("action.executed", Outcome::Ok)
            .resource(slug)
            .action(action_name)
            .single_target(target_ids)
            .title(row_title)
            .before(json!({ "target_ids": target_ids }));
        if let Some(label) = &label {
            entry = entry.after(json!({ "revealed": { "label": label } }));
        }
        let audit_id = audit::record_returning_id(ctx, entry).await?;
        if with_body {
            settle_reveal(&key, &claim_id, label.as_deref(), &audit_id).await?;
        }
        Ok((response, open, label, audit_id))
    })
    .await;
    let title = title.into_inner().unwrap_or_default();
    match result {
        Ok((mut response, open, label, audit_id)) => {
            // Only the kernel describes a stored artifact.
            response.wire_artifact = None;
            if !with_body {
                let settled = transaction(Some(None), async || {
                    settle_reveal(&key, &claim_id, label.as_deref(), &audit_id).await
                })
                .await;
                if let Err(error) = settled {
                    // The work committed; the reservation still holds the key (`outcome_unknown`).
                    tracing::error!(error = %error, "backroom: failed to settle a reveal's reservation");
                }
            }
            Ok(completed(rt, ctx, response, open).await)
        }
        Err(error) => {
            let verified = verified.load(Ordering::Relaxed);
            if !verified && ended != Ended::Committed {
                // The body never ran (its transaction only read): the key is free again.
                release_logged(&key, &claim_id, "a reveal's reservation").await;
            }
            Err(failed(ctx, checks, verified, title, None, error).await)
        }
    }
}

/// Marks claim `claim_id`'s reveal reservation `done`: with the secret's label (a repeat answers
/// `already_ran` with it withheld), or, when the body showed none, as a plain run's receipt.
pub(crate) async fn settle_reveal(
    key: &LedgerKey<'_>,
    claim_id: &str,
    label: Option<&str>,
    audit_id: &str,
) -> BackroomResult<()> {
    match label {
        Some(label) => {
            laravel::db::table(KEYS_TABLE)
                .filter(key.claimed(claim_id))
                .update(laravel::db::values! {
                    state: DONE,
                    reveal_label: label.to_owned(),
                    finished_at: crate::clock::timestamp(),
                })
                .await?;
        }
        None => {
            ledger_settle(key, claim_id, &Receipt::Done(Some(audit_id.to_owned())), Some(DONE)).await?;
        }
    }
    Ok(())
}

/// Inside a direct run's transaction on the default connection: records which run took the key
/// (`done:<audit id>`), so the claim commits with its receipt.
async fn settle_in(claim: Option<&(&LedgerKey<'_>, String)>, audit_id: Option<String>) -> BackroomResult<()> {
    if let Some((key, claim_id)) = claim {
        ledger_settle(key, claim_id, &Receipt::Done(audit_id), None).await?;
    }
    Ok(())
}

/// The answer to a request whose ledger claim a concurrent request won: the winner's receipt as
/// a replay, `409 conflict` for a different request, or `409` when the winner's row is gone.
pub(crate) async fn lost_claim(
    ctx: &AdminContext,
    key: &LedgerKey<'_>,
    request_hash: &str,
) -> BackroomResult<ActionOutcome> {
    replay(
        ctx,
        key.resource_slug,
        key.action_name,
        key.idempotency_key,
        request_hash,
    )
    .await?
    .ok_or_else(|| BackroomError::Conflict(KEY_IN_USE.into()))
}
