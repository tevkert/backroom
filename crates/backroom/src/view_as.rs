//! Cross-panel view-as.
//!
//! An impersonator of panel S views panel T as one of T's people, read-only. The row lives on T
//! (`panel` = T, `live_key` = `"{T}:{session hash}"`) and names S in `source_panel`. The admin is
//! checked on S, the person on T, and every lifecycle event is audited on both.

use laravel::db::{self, col, values};
use laravel::http::Request;
use laravel::model::create;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult, Surface};
use crate::impersonation::{
    self, Impersonating, ImpersonationRecord, Login, Refusal, TABLE, UserModel, app_allows, privileged_roles,
};
use crate::panels::PanelRegistry;
use crate::resource::ErasedResource;
use crate::security::enforce;

/// Whether the edge S → T is declared on both sides.
pub(crate) fn edge(source: &PanelRuntime, target: &PanelRuntime) -> bool {
    source
        .impersonation()
        .is_some_and(|config| config.targets().iter().any(|id| id == target.id()))
        && target
            .view_as_from()
            .is_some_and(|from| from.sources.iter().any(|id| id == source.id()))
}

/// T's verifier, from `view_as_from` or its own impersonation (they agree, boot checks).
pub(crate) fn verifier(target: &PanelRuntime) -> Option<UserModel> {
    target
        .view_as_from()
        .map(|from| from.user)
        .or_else(|| target.impersonation().map(impersonation::Config::user))
}

/// Whether requests on `rt` look for cross rows (sources, or its own impersonation).
pub(crate) fn watches(rt: &PanelRuntime) -> bool {
    rt.view_as_from().is_some() || rt.impersonation().is_some()
}

/// The boot checks, over every panel: every problem, in panel order.
pub(crate) fn check_edges(registry: &PanelRegistry) -> Vec<String> {
    let mut problems = Vec::new();
    for panel in registry.iter() {
        let id = panel.id();
        // A list `check_list` refuses names a panel that may not exist, so its edges aren't read.
        if let Some(config) = panel.impersonation() {
            match check_list(id, "target_panels", config.targets(), registry) {
                Err(problem) => problems.push(problem),
                Ok(()) => {
                    for target_id in config.targets() {
                        let target = registry.get(target_id).expect("checked above");
                        // Named first: the target can't accept a view it has no browser session for.
                        if target.web_path().is_none() {
                            problems.push(format!(
                                "panel `{id}`: view-as can't open panel `{target_id}`, which has no web path; drop it from target_panels(..)"
                            ));
                            continue;
                        }
                        let accepts = target
                            .view_as_from()
                            .is_some_and(|from| from.sources.iter().any(|source| source == id));
                        if !accepts {
                            problems.push(format!(
                                "impersonation: `{id}` lists `{target_id}` in `target_panels`, but `{target_id}` doesn't list `{id}` in `view_as_from`"
                            ));
                            continue;
                        }
                        if let Some(side) = [(id, panel), (target_id.as_str(), target)]
                            .into_iter()
                            .find_map(|(side, rt)| rt.declares_tenancy().then_some(side))
                        {
                            problems.push(format!(
                                "impersonation: cross-panel view-as doesn't support tenancy yet (`{side}` declares it)"
                            ));
                        }
                    }
                }
            }
        }
        if let Some(from) = panel.view_as_from() {
            if panel.web_path().is_none() {
                problems.push(format!(
                    "panel `{id}`: .view_as_from(..) needs a web path (the view opens in this panel's browser session)"
                ));
                continue;
            }
            let listed = check_list(id, "view_as_from", &from.sources, registry);
            if let Err(problem) = &listed {
                problems.push(problem.clone());
            }
            if let Some(own) = panel.impersonation()
                && own.user().model != from.user.model
            {
                problems.push(format!(
                    "impersonation: `{id}` impersonates `{}` but accepts view-as of `{}`; the session holds one user model",
                    own.user().model_name,
                    from.user.model_name
                ));
            }
            if listed.is_err() {
                continue;
            }
            for source_id in &from.sources {
                let source = registry.get(source_id).expect("checked above");
                let Some(config) = source
                    .impersonation()
                    .filter(|config| config.targets().iter().any(|t| t == id))
                else {
                    problems.push(format!(
                        "impersonation: `{id}` lists `{source_id}` in `view_as_from`, but `{source_id}` doesn't list `{id}` in `target_panels`"
                    ));
                    continue;
                };
                if config.user().model != from.user.model {
                    problems.push(format!(
                        "impersonation: `{id}` accepts view-as of `{}`, `{source_id}` impersonates `{}`",
                        from.user.model_name,
                        config.user().model_name
                    ));
                }
            }
        }
    }
    problems
}

fn check_list(id: &str, what: &str, list: &[String], registry: &PanelRegistry) -> Result<(), String> {
    for (index, other) in list.iter().enumerate() {
        if registry.get(other).is_none() {
            return Err(format!(
                "impersonation: `{what}` of `{id}` names `{other}`, which isn't a registered panel"
            ));
        }
        if other == id || list[..index].contains(other) {
            return Err(format!(
                "impersonation: `{what}` of `{id}` lists `{other}` more than once, or the panel itself"
            ));
        }
    }
    Ok(())
}

// --- The policy --------------------------------------------------------------------------------

/// The person with S's user record `key`, as T resolves them, and the record's key
/// as S's store spells it. `admin` is the admin's context on S.
pub(crate) async fn cross_target(
    source: &PanelRuntime,
    target: &PanelRuntime,
    admin: &AdminContext,
    key: &str,
) -> Result<(Actor, String), Refusal> {
    let config = source.impersonation().ok_or(Refusal::NotAllowed)?;
    let (user_id, canonical) = impersonation::user_of(source, config, admin, key).await?;
    let person = match target.resolve_human(user_id.clone()).await {
        Ok(person) => person,
        Err(BackroomError::Unauthenticated) => return Err(Refusal::Unavailable),
        Err(error) => return Err(Refusal::Failed(error)),
    };
    if person.id == admin.actor.id {
        return Err(Refusal::Unavailable);
    }
    // Never someone privileged on either panel; only "unauthenticated" means not S's.
    if person.has_any_role(&privileged_roles(target)) {
        return Err(Refusal::TargetNotAllowed);
    }
    match source.resolve_human(user_id).await {
        Ok(on_source) if on_source.has_any_role(&privileged_roles(source)) => return Err(Refusal::TargetNotAllowed),
        Ok(_) | Err(BackroomError::Unauthenticated) => {}
        Err(error) => return Err(Refusal::Failed(error)),
    }
    // The app's check narrows, never widens.
    if !app_allows(config, &admin.actor, &person).await? {
        return Err(Refusal::TargetNotAllowed);
    }
    Ok((person, canonical))
}

/// `RecordResponse.view_as_in` for record `key` of `res` on S: omitted unless S has targets,
/// `res` is its user resource and the admin may impersonate.
pub(crate) async fn view_as_in(
    source: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    key: &str,
) -> Option<Vec<Value>> {
    let config = source.impersonation()?;
    if config.targets().is_empty()
        || config.resource(source)?.slug() != res.slug()
        || !impersonation::can_impersonate(source, ctx)
    {
        return None;
    }
    let registry = crate::panels::registry().await.ok()?;
    let mut entries = Vec::new();
    for id in config.targets() {
        let Some(target) = registry.get(id).filter(|target| edge(source, target)) else {
            continue;
        };
        // Boot refuses an edge to a panel without a web path; one is skipped all the same.
        let Some(url) = target.web_path() else {
            continue;
        };
        if cross_target(source, target, ctx, key).await.is_ok() {
            let entry = crate::wire::records::ViewAsPanel {
                panel: target.id().to_owned(),
                name: target.brand().to_owned(),
                url: url.to_owned(),
                minutes: config.ttl().as_secs() / 60,
            };
            entries.push(serde_json::to_value(entry).unwrap_or_default());
        }
    }
    Some(entries)
}

// --- Audit -------------------------------------------------------------------------------------

/// The event name and its `reason` for an end with `reason`.
fn end_event(reason: &str) -> (&'static str, Option<&str>) {
    if reason == "stopped" {
        ("impersonation.stopped", None)
    } else {
        ("impersonation.ended", Some(reason))
    }
}

fn after_of(row: &ImpersonationRecord, event: &str, reason: Option<&str>, now: Timestamp) -> Value {
    let mut after = json!({ "target": row.target_id, "impersonation": row.id });
    if event != "impersonation.started" {
        after["minutes"] = json!(now.duration_since(row.started_at).as_secs() / 60);
    }
    if let Some(reason) = reason {
        after["reason"] = json!(reason);
    }
    after
}

/// The event on S: S's user resource and the person's record, naming T.
fn source_event(
    source: &PanelRuntime,
    target: (&str, &str),
    row: &ImpersonationRecord,
    event: &str,
    reason: Option<&str>,
    now: Timestamp,
) -> AuditEntry {
    let mut after = after_of(row, event, reason, now);
    after["panel"] = json!(target.0);
    after["panel_name"] = json!(target.1);
    let mut entry = AuditEntry::new(event, Outcome::Ok)
        .record(row.target_key.clone())
        .subject(row.target_key.clone());
    if let Some(res) = source.impersonation().and_then(|config| config.resource(source)) {
        entry = entry.resource(res.slug().to_owned());
    }
    entry.after = Some(after);
    entry
}

/// The event on T: no resource or record (S's key means nothing on T), naming S.
fn target_event(
    source: (&str, &str),
    row: &ImpersonationRecord,
    event: &str,
    reason: Option<&str>,
    now: Timestamp,
) -> AuditEntry {
    let mut after = after_of(row, event, reason, now);
    after["from_panel"] = json!(source.0);
    after["from_panel_name"] = json!(source.1);
    let mut entry = AuditEntry::new(event, Outcome::Ok);
    entry.after = Some(after);
    entry
}

/// Writes `event` on T, and on S (the row's `source_panel`) when S is registered.
async fn record_both(
    target: &PanelRuntime,
    source: Option<&PanelRuntime>,
    row: &ImpersonationRecord,
    event: &str,
    reason: Option<&str>,
    now: Timestamp,
    trace_id: &str,
) -> BackroomResult<()> {
    let source_id = row.source_panel.as_deref().unwrap_or_default();
    let source_name = source.map_or(source_id, PanelRuntime::brand);
    audit::record(
        &impersonation::row_admin(target, row, trace_id),
        target_event((source_id, source_name), row, event, reason, now),
    )
    .await
    .map_err(audit_failed)?;
    if let Some(source) = source {
        audit::record(
            &impersonation::row_admin(source, row, trace_id),
            source_event(source, (target.id(), target.brand()), row, event, reason, now),
        )
        .await
        .map_err(audit_failed)?;
    }
    Ok(())
}

/// A lifecycle event that couldn't be written rolls its row's change back: `503`, try again
fn audit_failed(error: BackroomError) -> BackroomError {
    tracing::warn!(error = %error, "backroom: a view-as audit event couldn't be written");
    BackroomError::Busy
}

/// Ends cross row `row` (on T = `target`) with `reason`, if it is still live, with an
/// event on both panels in the same transaction. `true` when this call ended it.
pub(crate) async fn end(
    target: &PanelRuntime,
    row: &ImpersonationRecord,
    source_id: &str,
    reason: &str,
    trace_id: &str,
) -> BackroomResult<bool> {
    let source = crate::panels::registry()
        .await
        .ok()
        .and_then(|registry| registry.get(source_id).cloned());
    enforce::transaction(Some(None), async || {
        let now = crate::clock::timestamp();
        // Time running out comes first, whatever noticed the row.
        let reason = if row.expires_at <= now { "ttl" } else { reason };
        let changed = db::table(TABLE)
            .filter(col("id").eq(row.id.clone()) & col("live_key").is_not_null())
            .update(values! { ended_at: now, end_reason: reason, live_key: Option::<String>::None })
            .await?;
        if changed == 1 {
            let (event, reason) = end_event(reason);
            record_both(target, source.as_ref(), row, event, reason, now, trace_id).await?;
        }
        Ok(changed == 1)
    })
    .await
}

// --- Start -----------------------------------------------------------------------------------

/// Starts viewing T as `person` (S's record `key`) in the request's session.
pub(crate) async fn start(
    source: &PanelRuntime,
    target: &PanelRuntime,
    request: &Request,
    admin: &AdminContext,
    login: &Value,
    key: &str,
    person: &Actor,
) -> BackroomResult<ImpersonationRecord> {
    let config = source.impersonation().ok_or(BackroomError::NotFound)?;
    let (live_key, session_hash) = impersonation::live_key(target.id(), request)
        .ok_or_else(|| BackroomError::Forbidden(crate::i18n::msg!("impersonation.no_session")))?;
    // An expired row never blocks a new view.
    if let Some(old) = impersonation::live_row(target.id(), request).await?
        && old.expires_at <= crate::clock::timestamp()
    {
        impersonation::end(
            target,
            &old,
            "ttl",
            &impersonation::row_admin(target, &old, &admin.trace_id),
        )
        .await?;
    }
    let now = crate::clock::timestamp();
    let id = laravel::str::uuid7().to_string();
    let expires_at = now.checked_add(config.ttl()).unwrap_or(Timestamp::MAX);
    let inserted = enforce::transaction(Some(None), async || {
        let row = create!(ImpersonationRecord {
            id: id.clone(),
            panel: target.id(),
            session_hash: session_hash.clone(),
            live_key: Some(live_key.clone()),
            login_id: crate::human_actor_id(login),
            impersonator_id: admin.actor.id.clone(),
            target_id: person.id.clone(),
            target_key: key,
            writes: false,
            started_at: now,
            expires_at: expires_at,
            tenant: Option::<String>::None,
            target_tenant: Option::<String>::None,
            source_panel: Some(source.id().to_owned()),
        })
        .await
        .map_err(|error| {
            if db::is_unique_violation(&error) {
                Refusal::Already.error()
            } else {
                BackroomError::from_laravel(error)
            }
        })?;
        record_both(
            target,
            Some(source),
            &row,
            "impersonation.started",
            None,
            now,
            &admin.trace_id,
        )
        .await?;
        Ok(row)
    })
    .await;
    match inserted {
        Err(BackroomError::UniqueConflict { .. }) => Err(Refusal::Already.error()),
        other => other,
    }
}

// --- Requests on T ---------------------------------------------------------------------------

/// What a request on T finds.
pub(crate) enum Cross {
    /// No cross row for this request: today's flow runs.
    None,
    /// The request runs as the person.
    Live(Box<AdminContext>),
    /// The row just ended: `identity` is its view-as identity, and `back` S's web path when the
    /// admin returns there. An API request gets `back` only when it sent `identity`.
    Ended { identity: String, back: Option<String> },
}

/// S's web path when S is registered.
async fn back_to(source_id: &str) -> Option<String> {
    crate::panels::registry().await.ok().and_then(|registry| {
        registry
            .get(source_id)
            .and_then(|source| source.web_path().map(str::to_owned))
    })
}

/// The request's live cross row on T, re-checked.
pub(crate) async fn context(target: &PanelRuntime, request: &Request, trace_id: &str) -> BackroomResult<Cross> {
    if !watches(target) {
        return Ok(Cross::None);
    }
    let Some(user) = verifier(target) else {
        return Ok(Cross::None);
    };
    // Reading the row changes nothing; the login is classified before anything does.
    let Some(row) = impersonation::live_row(target.id(), request).await? else {
        return Ok(Cross::None);
    };
    let Some(source_id) = row.source_panel.clone() else {
        return Ok(Cross::None);
    };
    let Login::Session(login) = impersonation::session_login(user, request).await? else {
        return Ok(Cross::None);
    };
    let identity = impersonation::identity(target.id(), &row.target_id, Some(&row.id));
    let ended = async |reason: &str| -> BackroomResult<Cross> {
        end(target, &row, &source_id, reason, trace_id).await?;
        Ok(Cross::Ended {
            identity: identity.clone(),
            back: back_to(&source_id).await,
        })
    };
    let expired = row.expires_at <= crate::clock::timestamp();
    let registry = crate::panels::registry().await?;
    let source = registry.get(&source_id).filter(|source| edge(source, target)).cloned();
    // A different person signed in to this session: the row ends (time running out first, then a
    // removed edge, keep their reasons), and the request runs as them, never sent back to S.
    if crate::human_actor_id(&login) != row.login_id {
        let reason = if expired {
            "ttl"
        } else if source.is_none() {
            "admin_lost_access"
        } else {
            "login_changed"
        };
        end(target, &row, &source_id, reason, trace_id).await?;
        return Ok(Cross::None);
    }
    if expired {
        return ended("ttl").await;
    }
    let Some(source) = source else {
        return ended("admin_lost_access").await;
    };
    let (actor, resolved_locale) = match source.resolve_session(login.clone()).await {
        Ok(resolved) => resolved,
        Err(BackroomError::Unauthenticated) => return ended("admin_lost_access").await,
        Err(error) => return Err(error),
    };
    let admin = source
        .context(actor.clone(), Surface::Web, trace_id)
        .with_verified_session();
    if !impersonation::admin_may(&source, &admin) {
        return ended("admin_lost_access").await;
    }
    // The locale (T's explicit cookie, then the admin's own on S, then the browser's). The app's
    // code that judges the viewed person runs in it already.
    let own = match resolved_locale {
        Some(locale) => Some(locale),
        None => source.user_locale(&login).await,
    };
    let locale = target.web_locale(request, &login, own).await;
    let languages = target.languages();
    let admin = match source.languages().known(&locale) {
        Some(known) => admin.with_locale(known),
        None => admin,
    };
    let judged = cross_target(&source, target, &admin, &row.target_key);
    let person = match crate::i18n::in_language(languages.spelling(Some(&locale)), judged).await {
        Ok((person, _)) if person.id == row.target_id => person,
        Ok(_) => return ended("target_unavailable").await,
        Err(Refusal::Failed(error)) => return Err(error),
        Err(refusal) => return ended(refusal.reason()).await,
    };
    // The row again, after everything that may take time.
    let fresh = ImpersonationRecord::query()
        .use_write_connection()
        .filter(ImpersonationRecord::id.eq(row.id.clone()))
        .first()
        .await?;
    let Some(fresh) = fresh.filter(|fresh| fresh.live_key.is_some()) else {
        return Ok(Cross::Ended {
            identity,
            back: back_to(&source_id).await,
        });
    };
    if fresh.expires_at <= crate::clock::timestamp() {
        return ended("ttl").await;
    }
    let live = Impersonating {
        impersonator: actor.clone(),
        id: row.id.clone(),
        writes: false,
        expires_at: row.expires_at,
        source_panel: Some(source_id.clone()),
    };
    let ctx = target
        .context(actor, Surface::Web, trace_id)
        .with_locale(&locale)
        .with_verified_session()
        .impersonate(person, live);
    Ok(Cross::Live(Box::new(ctx)))
}

// --- The way back ----------------------------------------------------------------------------

/// The session login as each user model that verifies this session's cross rows on T sees it: T's
/// verifier, else (an edge removed by a redeploy) the row's source panel's.
struct SessionLogins<'a> {
    target: &'a PanelRuntime,
    request: &'a Request,
    registry: Option<PanelRegistry>,
    seen: Vec<(std::any::TypeId, Option<Value>)>,
}

impl<'a> SessionLogins<'a> {
    async fn new(target: &'a PanelRuntime, request: &'a Request) -> Self {
        Self {
            target,
            request,
            registry: crate::panels::registry().await.ok(),
            seen: Vec::new(),
        }
    }

    async fn of_user(&mut self, user: UserModel) -> BackroomResult<Option<Value>> {
        if let Some((_, login)) = self.seen.iter().find(|(model, _)| *model == user.model) {
            return Ok(login.clone());
        }
        let login = match impersonation::session_login(user, self.request).await? {
            Login::Session(login) => Some(login),
            Login::Guarded | Login::Missing => None,
        };
        self.seen.push((user.model, login.clone()));
        Ok(login)
    }

    /// The login that verifies rows that came from `source_id`.
    async fn of_source(&mut self, source_id: &str) -> BackroomResult<Option<Value>> {
        let user = verifier(self.target).or_else(|| {
            self.registry
                .as_ref()?
                .get(source_id)?
                .impersonation()
                .map(impersonation::Config::user)
        });
        match user {
            Some(user) => self.of_user(user).await,
            None => Ok(None),
        }
    }

    /// Every login id a row of this session may be verified against.
    async fn ids(&mut self) -> BackroomResult<Vec<String>> {
        let users: Vec<UserModel> = match verifier(self.target) {
            Some(user) => vec![user],
            None => self
                .registry
                .iter()
                .flat_map(PanelRegistry::iter)
                .filter_map(|panel| panel.impersonation().map(impersonation::Config::user))
                .collect(),
        };
        let mut ids = Vec::new();
        for user in users {
            if let Some(login) = self.of_user(user).await? {
                let id = crate::human_actor_id(&login);
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }
}

/// Rows read per page while looking for one.
const PAGE: u64 = 100;

/// The newest of this session's cross rows on T that `wanted` accepts, with the login that
/// verifies it: only rows of that login count. Every row is looked at, a page at a time, since an
/// old screen's view may sit behind any number of newer ones.
async fn find_row(
    target: &PanelRuntime,
    request: &Request,
    wanted: impl Fn(&ImpersonationRecord) -> bool,
) -> BackroomResult<Option<(ImpersonationRecord, Value)>> {
    let Some((_, hash)) = impersonation::live_key(target.id(), request) else {
        return Ok(None);
    };
    let mut logins = SessionLogins::new(target, request).await;
    let ids = logins.ids().await?;
    if ids.is_empty() {
        return Ok(None);
    }
    let mut offset = 0;
    loop {
        let rows = ImpersonationRecord::query()
            .use_write_connection()
            .filter(
                ImpersonationRecord::session_hash.eq(hash.clone())
                    & ImpersonationRecord::panel.eq(target.id())
                    & ImpersonationRecord::source_panel.is_not_null()
                    & ImpersonationRecord::login_id.is_in(ids.clone()),
            )
            .order_by(ImpersonationRecord::started_at.desc())
            // Ids are UUIDv7: a tie in the second (MySQL `TIMESTAMP`) still picks the newest.
            .order_by(ImpersonationRecord::id.desc())
            .offset(offset)
            .limit(PAGE)
            .get()
            .await?;
        let read = rows.len() as u64;
        for row in rows {
            let Some(source) = row.source_panel.clone().filter(|_| wanted(&row)) else {
                continue;
            };
            if let Some(login) = logins.of_source(&source).await?
                && crate::human_actor_id(&login) == row.login_id
            {
                return Ok(Some((row, login)));
            }
        }
        if read < PAGE {
            return Ok(None);
        }
        offset += PAGE;
    }
}

/// API requests: when `sent` is the view-as identity of an ended cross row of this session
/// and login on T, `Some(S's web path, or None when S is gone)`.
pub(crate) async fn way_back(
    target: &PanelRuntime,
    request: &Request,
    sent: &str,
) -> BackroomResult<Option<Option<String>>> {
    let found = find_row(target, request, |row| {
        row.live_key.is_none() && impersonation::identity(target.id(), &row.target_id, Some(&row.id)) == sent
    })
    .await?;
    match found.and_then(|(row, _)| row.source_panel) {
        Some(source) => Ok(Some(back_to(&source).await)),
        None => Ok(None),
    }
}

/// The shell: S's web path when this session's latest cross row on T for the login ended
/// within S's TTL, S is registered, and S admits the login.
pub(crate) async fn shell_way_back(target: &PanelRuntime, request: &Request, trace_id: &str) -> Option<String> {
    let (row, login) = find_row(target, request, |_| true).await.ok()??;
    let ended_at = row.ended_at?;
    let source = crate::panels::registry()
        .await
        .ok()?
        .get(row.source_panel.as_deref()?)?
        .clone();
    let ttl = source.impersonation()?.ttl();
    if ended_at
        .checked_add(ttl)
        .is_ok_and(|until| until <= crate::clock::timestamp())
    {
        return None;
    }
    let (actor, _) = source.resolve_session(login).await.ok()?;
    let admin = source.context(actor, Surface::Web, trace_id);
    let back = source.web_path()?.to_owned();
    impersonation::admin_may(&source, &admin).then_some(back)
}

// --- Stop on T, and stop-all -----------------------------------------------------------------

/// What `DELETE /impersonation` on T did with a cross row.
pub(crate) enum Stop {
    /// No live or matching ended cross row: the panel's own Stop runs.
    NotCross,
    /// The row ended (or had ended): the reply.
    Ended {
        identity: Option<String>,
        back: Option<String>,
    },
    /// `409`.
    Mismatch,
}

/// The login a Stop on T acts for, found before the Stop's body is read: `None` when T has no
/// cross views to stop, and `Err` with `401`/`403`/`503` for a missing, request-guard or failed
/// login, so a request nobody signed in to is answered without reading what it sent.
pub(crate) async fn stop_login(target: &PanelRuntime, request: &Request) -> BackroomResult<Option<Value>> {
    let Some(user) = verifier(target) else {
        return Ok(None);
    };
    match impersonation::session_login(user, request).await? {
        Login::Session(login) => Ok(Some(login)),
        Login::Guarded => Err(BackroomError::Forbidden(crate::i18n::msg!("impersonation.no_session"))),
        Login::Missing => Err(BackroomError::Unauthenticated),
    }
}

/// Stop on T for `login` (from [`stop_login`]), before T resolves anyone. With `all`
/// (signing out from the view), the view ends without the identity check, and so does every view
/// of the session on T, T's targets and the panels views of T came from.
pub(crate) async fn stop(
    target: &PanelRuntime,
    request: &Request,
    login: &Value,
    sent: Option<&str>,
    all: bool,
    trace_id: &str,
) -> BackroomResult<Stop> {
    let live = impersonation::live_row(target.id(), request)
        .await?
        .filter(|row| row.source_panel.is_some());
    if let Some(row) = live {
        let source_id = row.source_panel.clone().unwrap_or_default();
        if row.login_id != crate::human_actor_id(login) {
            end(target, &row, &source_id, "login_changed", trace_id).await?;
            return Ok(Stop::Mismatch);
        }
        if !all && sent != Some(impersonation::identity(target.id(), &row.target_id, Some(&row.id)).as_str()) {
            // An older screen, while a newer view is live: it goes back, and the newer view stays.
            if let Some(sent) = sent
                && let Some(back) = way_back(target, request, sent).await?
            {
                return Ok(Stop::Ended { identity: None, back });
            }
            return Ok(Stop::Mismatch);
        }
        end(target, &row, &source_id, "stopped", trace_id).await?;
        if all {
            stop_all(target, request, login, trace_id).await?;
            stop_sources(target, request, trace_id).await?;
        }
        return Ok(Stop::Ended {
            identity: own_identity(target, login, trace_id).await,
            back: back_to(&source_id).await,
        });
    }
    if all {
        // No live view here: the panels earlier views of this session came from still sign out,
        // and so does this panel with its own targets.
        if stop_sources(target, request, trace_id).await? > 0 {
            stop_all(target, request, login, trace_id).await?;
            return Ok(Stop::Ended {
                identity: own_identity(target, login, trace_id).await,
                back: None,
            });
        }
        return Ok(Stop::NotCross);
    }
    if let Some(sent) = sent
        && let Some(back) = way_back(target, request, sent).await?
    {
        return Ok(Stop::Ended {
            identity: own_identity(target, login, trace_id).await,
            back,
        });
    }
    Ok(Stop::NotCross)
}

/// Stop-all on each registered panel this session's cross views of T came from (each with the
/// login that verifies its rows): the number of those panels. Every source is asked, never only
/// the recent rows'.
async fn stop_sources(target: &PanelRuntime, request: &Request, trace_id: &str) -> BackroomResult<u64> {
    let Some((_, hash)) = impersonation::live_key(target.id(), request) else {
        return Ok(0);
    };
    let registry = crate::panels::registry().await?;
    let mut logins = SessionLogins::new(target, request).await;
    let mut count = 0;
    for source in registry.iter().filter(|source| source.id() != target.id()) {
        let Some(login) = logins.of_source(source.id()).await? else {
            continue;
        };
        let viewed = ImpersonationRecord::query()
            .use_write_connection()
            .filter(
                ImpersonationRecord::session_hash.eq(hash.clone())
                    & ImpersonationRecord::panel.eq(target.id())
                    & ImpersonationRecord::source_panel.eq(source.id())
                    & ImpersonationRecord::login_id.eq(crate::human_actor_id(&login)),
            )
            .first()
            .await?;
        if viewed.is_some() {
            stop_all(source, request, &login, trace_id).await?;
            count += 1;
        }
    }
    Ok(count)
}

/// The login's own identity on `rt`, when `rt` admits them.
async fn own_identity(rt: &PanelRuntime, login: &Value, trace_id: &str) -> Option<String> {
    let (actor, _) = rt.resolve_session(login.clone()).await.ok()?;
    Some(impersonation::own_identity(
        rt,
        &rt.context(actor, Surface::Web, trace_id),
    ))
}

/// Stop-all on S: ends the session's live rows of `login` on S and on each of S's targets.
pub(crate) async fn stop_all(
    source: &PanelRuntime,
    request: &Request,
    login: &Value,
    trace_id: &str,
) -> BackroomResult<u64> {
    let mut panels = vec![source.clone()];
    if let (Some(config), Ok(registry)) = (source.impersonation(), crate::panels::registry().await) {
        panels.extend(config.targets().iter().filter_map(|id| registry.get(id).cloned()));
    }
    let mut ended = 0;
    for rt in &panels {
        let Some(row) = impersonation::live_row(rt.id(), request).await? else {
            continue;
        };
        if row.login_id != crate::human_actor_id(login) {
            continue;
        }
        let reason = if row.expires_at <= crate::clock::timestamp() {
            "ttl"
        } else {
            "stopped"
        };
        if impersonation::end(rt, &row, reason, &impersonation::row_admin(rt, &row, trace_id)).await? {
            ended += 1;
        }
    }
    Ok(ended)
}

// --- Sweep -----------------------------------------------------------------------------------

/// Ends `rt`'s live cross rows whose edge is gone, with `admin_lost_access`.
pub(crate) async fn sweep_orphans(rt: &PanelRuntime, limit: u64) -> BackroomResult<u64> {
    let registry = crate::panels::registry().await?;
    // Only rows whose source no longer has the edge count toward the batch, so live views never
    // crowd orphans out of it.
    let sources: Vec<String> = registry
        .iter()
        .filter(|source| edge(source, rt))
        .map(|source| source.id().to_owned())
        .collect();
    let mut orphans = ImpersonationRecord::live_key.is_not_null()
        & ImpersonationRecord::panel.eq(rt.id())
        & ImpersonationRecord::source_panel.is_not_null();
    if !sources.is_empty() {
        orphans &= ImpersonationRecord::source_panel.is_not_in(sources);
    }
    let rows = ImpersonationRecord::query()
        .use_write_connection()
        .filter(orphans)
        .limit(limit)
        .get()
        .await?;
    let mut ended = 0;
    for row in rows {
        let Some(source_id) = row.source_panel.clone() else {
            continue;
        };
        let orphan = registry.get(&source_id).is_none_or(|source| !edge(source, rt));
        if orphan
            && end(
                rt,
                &row,
                &source_id,
                "admin_lost_access",
                &laravel::str::uuid7().to_string(),
            )
            .await?
        {
            ended += 1;
        }
    }
    Ok(ended)
}
