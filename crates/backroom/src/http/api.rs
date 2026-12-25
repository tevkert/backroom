//! JSON API handlers, shared by the session mount (`/admin/api/v2`) and the Bearer mount
//! (`/api/admin/v2`).

use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use super::context;
use crate::action::ApprovalPolicy;
use crate::approvals::{self, ActionOutcome, ActionRequest, ApprovalStatus};
use crate::audit::{self, AuditQuery};
use crate::context::{ActorKind, AdminContext, BackroomError, TracedError};
use crate::resource::Row;
use crate::runs::{self, RunView};
use crate::schema::canonical::canonical_hash;
use crate::security::Op;
use crate::security::enforce::{self, ExportFormat, ListRequest};
use crate::security::tokens::{self, MintRequest};
use crate::wire;
use crate::{PanelRuntime, widget};

type ApiResult = Result<Response, TracedError>;

pub(crate) fn traced(ctx: &AdminContext) -> impl Fn(BackroomError) -> TracedError + '_ {
    move |error| TracedError {
        error,
        trace_id: ctx.trace_id.clone(),
    }
}

/// One action's manifest entry for `ctx`'s actor (its name, label, canonical input schema and
/// how it runs), or `None` when the action isn't available to them. Shared with the page header
/// actions.
pub(crate) async fn action_entry(
    res: &dyn crate::resource::ErasedResource,
    action: &dyn crate::action::ErasedAction,
    ctx: &AdminContext,
) -> Option<wire::manifest::ActionEntry> {
    if !approvals::action_available(res, action, ctx).await {
        return None;
    }
    let schema = action.input_schema().ok()?;
    let policy = crate::approvals::approval_for(action, ctx);
    // Running it waits for the person the actor acts for (a hint: the kernel decides).
    let confirmation = crate::approvals::confirmation_owner(&policy, &ctx.actor, action.side_effect()).is_some();
    let approval = match policy {
        ApprovalPolicy::None => None,
        ApprovalPolicy::Required {
            approver_roles,
            ttl_seconds,
        } => Some(wire::manifest::ActionApproval {
            by: approver_roles,
            ttl_seconds,
        }),
    };
    Some(wire::manifest::ActionEntry {
        import_options: None,
        name: action.name(),
        label: action.label(),
        description: action.description(),
        side_effect: action.side_effect(),
        input_schema: crate::action_when::project(action, schema, ctx),
        target: action.target(),
        placement: action.placement(),
        views: None,
        confirm_text: action.confirm_text(),
        confirm_button: action.confirm_button(),
        primary: action.primary(),
        instant: action.instant(),
        sheet: action.sheet(),
        hide_when_refused: action.hide_when_refused(),
        icon: action.icon(),
        builtin: action.builtin().is_some(),
        approval,
        confirmation,
        queued: action.queue().map(|spec| wire::manifest::ActionQueue {
            timeout_seconds: spec.timeout_seconds,
        }),
        // It previews its changes, on columns the caller may read.
        preview: !action.preview_columns().is_empty()
            && action.preview_columns().iter().all(|column| {
                res.field(column)
                    .is_some_and(|field| crate::security::can_read_field(&ctx.actor, field))
            }),
        // Above 100 it runs on all matching records (`target_query`).
        max_targets: action.max_targets(),
        // It shows a secret once: needs an `idempotency_key`.
        reveals: action.reveals(),
        prefill: action.has_prefill(),
        freshness: action.freshness(),
        on_refusal: action.on_refusal(),
    })
}

/// The actor's role-filtered manifest: resources (readable fields as JSON Schema with `x-admin`
/// hints, permitted actions with their canonical input schemas), widgets, and panel abilities.
pub async fn manifest(runtime: &PanelRuntime, ctx: &AdminContext) -> wire::manifest::Manifest {
    let ctx = &ctx.fresh_form();
    let mut resources = Vec::new();
    for res in runtime.resources() {
        if enforce::authorize(res.as_ref(), ctx, Op::List).await.is_err() {
            continue;
        }
        resources.push(resource_entry(runtime, ctx, res.as_ref()).await);
    }
    let mut widgets = Vec::new();
    for item in runtime.widgets() {
        if widget::visible(runtime, ctx, item.as_ref()).await {
            widgets.push(wire::manifest::WidgetEntry {
                id: item.id().to_owned(),
                title: item.title().to_owned(),
            });
        }
    }
    let dashboard = widget::dashboard_manifest(runtime, ctx).await;
    let mut nav = Vec::new();
    for (index, link) in runtime.nav().iter().enumerate() {
        if let Some(item) = link.for_viewer(runtime, ctx, index).await {
            nav.push(item);
        }
    }
    // The pages and blocks this actor may see.
    let pages = crate::pages::manifest(runtime, ctx).await;
    let (own_token, limits) = crate::acting::manifest_keys(ctx).await;
    let mut named = vec![(ctx.actor.kind, ctx.actor.id.clone())];
    if let Some(admin) = ctx.impersonator() {
        named.push((admin.kind, admin.id.clone()));
    }
    let names = crate::actors::names(runtime, &named).await;
    let display_name = names.name_of(ctx.actor.kind, &ctx.actor.id);
    // Whether the person holds an app connection (OAuth on or not).
    let has_oauth_tokens = ctx.actor.kind == ActorKind::Human
        && ctx.impersonating().is_none()
        && tokens::has_oauth(ctx.panel(), &ctx.actor.id).await.unwrap_or(false);
    let impersonated_by = ctx.impersonator().map(|admin| wire::manifest::Impersonator {
        id: admin.id.clone(),
        name: names.name_of(admin.kind, &admin.id),
    });
    // Where a cross-panel view came from.
    let from = match ctx.impersonating().and_then(|live| live.source_panel.clone()) {
        Some(source) => crate::panels::registry().await.ok().and_then(|registry| {
            registry
                .get(&source)
                .filter(|source| source.web_path().is_some())
                .map(|source| {
                    serde_json::to_value(wire::manifest::ImpersonationSource {
                        panel: source.id().into(),
                        name: source.brand().into(),
                        url: source.web_path().unwrap().into(),
                    })
                    .unwrap()
                })
        }),
        None => None,
    };
    // The keys of the groups shown.
    let group_keys = crate::navigation::manifest_keys(
        resources
            .iter()
            .filter_map(|resource| resource.group.as_deref())
            .chain(pages.iter().filter_map(|entry| entry.group.as_deref()))
            .chain(nav.iter().filter_map(|entry| entry.group.as_deref())),
    );
    // The shell elements this viewer mounts, in order (absent when none). Presentation
    // only: the module and its tag are public; everything the element reads is authorized.
    let shell_elements = crate::extension::shell_tags(runtime.extensions())
        .filter(|(_, roles)| {
            crate::page_actions::Admission {
                roles: roles.map(<[String]>::to_vec),
                human_only: true,
            }
            .admits(ctx)
        })
        .map(|(tag, _)| tag.to_owned())
        .collect();
    // No tokens while impersonating.
    let can_manage_tokens =
        ctx.impersonating().is_none() && tokens::can_manage_tokens(&ctx.actor, runtime.admin_roles());
    wire::manifest::Manifest {
        today: ctx.form_day.get().map(ToString::to_string),
        panel: wire::manifest::Panel {
            id: runtime.id().to_owned(),
            name: runtime.name().to_owned(),
            brand: runtime.brand().to_owned(),
            allow_self_approval: runtime.allows_self_approval(),
            limits,
            timezone: runtime.timezone_name().to_owned(),
            menu_order: runtime.menu_order().to_vec(),
            // Configuration only, so the ETag never moves with data.
            has_approvals: runtime.may_have_approvals(),
            has_banner: runtime.banner().is_some(),
            // Absent for the sidebar.
            navigation: runtime.navigation().wire(),
            group_keys,
            shell_elements,
        },
        actor: wire::manifest::Actor {
            id: ctx.actor.id.clone(),
            display_name,
            kind: ctx.actor.kind,
            roles: sorted_roles(&ctx.actor.roles),
            read_only: ctx.actor.is_read_only(),
            access_mode: ctx.actor.access_mode,
            on_behalf_of: ctx.actor.on_behalf_of.clone(),
            is_admin: runtime.is_admin(&ctx.actor),
            // Who reads the audit log (an exempt admin, under tenancy).
            can_read_audit: crate::audit::ensure_can_read(runtime, &ctx.actor).is_ok(),
            can_manage_tokens,
            bot_roles: if can_manage_tokens {
                let mut roles = sorted_roles(&ctx.actor.roles);
                roles.retain(|role| !runtime.admin_roles().contains(role));
                roles
            } else {
                Vec::new()
            },
            // What the person may mint for their own agents, when they may.
            personal_tokens: tokens::personal_policy(runtime, ctx).map(|policy| policy.manifest(&ctx.actor)),
            // Whether the person may connect apps (the limit aside).
            oauth: crate::oauth::authorize::allowed(runtime, ctx),
            has_oauth_tokens,
            token: own_token,
            can_impersonate: crate::impersonation::can_impersonate(runtime, ctx),
            impersonated_by,
            impersonation: ctx
                .impersonating()
                .map(|live| crate::impersonation::ManifestImpersonation {
                    read_only: !live.writes,
                    expires_at: live.expires_at,
                    from: from.clone(),
                }),
        },
        // The identity this manifest was built for (the ETag varies with it).
        identity: crate::impersonation::identity_of(runtime, ctx),
        // Where the actor stands (`null` without tenancy).
        tenancy: runtime.tenant_of(ctx).manifest(),
        assistant: crate::assistant::manifest(runtime, ctx),
        resources,
        widgets,
        dashboard,
        nav,
        pages,
        endpoints: None,
        conventions: None,
    }
}

/// One resource's manifest entry for `ctx`'s actor, who may list it.
pub(crate) async fn resource_entry(
    runtime: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
) -> wire::manifest::ResourceSchema {
    // Relation-derived fields the actor can use, with their relation keys.
    let availability = crate::relations::availability_or_none(runtime, ctx, res)
        .await
        .with_inline(crate::security::enforce::readable_inline(runtime, ctx, res).await);
    let visible = enforce::visible_fields_with(res, ctx, &availability).await;
    let layout = res.layout();
    // The one projection, shared with page sections (and the descriptions and tabs).
    let fields = crate::schema::record_fields(runtime, ctx, res, &availability).await;
    let lists = crate::filters::manifest_keys(ctx, res, &availability).await;
    let mut actions = Vec::new();
    for action in res.actions() {
        if let Some(mut entry) = action_entry(res, action.as_ref(), ctx).await {
            if !action.placement_views().is_empty() {
                let views: Vec<_> = action
                    .placement_views()
                    .iter()
                    .copied()
                    .filter(|name| lists.views.iter().any(|view| view.name == *name))
                    .collect();
                if views.is_empty() {
                    continue;
                }
                entry.views = Some(views);
            }
            if action.import_stage() == Some(crate::import::ImportStage::Check) {
                entry.import_options = crate::import::template::options(runtime, ctx, res).await;
            }
            actions.push(entry);
        }
    }
    let readable = |name: &str| enforce::readable_fields(res, &ctx.actor).any(|field| field.name == name);
    let related = enforce::related_lists(runtime, ctx, res).await;
    // The slugs whose rows this resource's views display.
    let mut depends_on = crate::relations::depends_on(runtime, res, &visible, &related);
    // The `reads` resources of the discoverable record widgets.
    for slug in crate::record_widget::depends_on(runtime, ctx, res).await {
        if !depends_on.contains(&slug) {
            depends_on.push(slug);
        }
    }
    let record_widgets = crate::record_widget::manifest(runtime, ctx, res).await;
    // The list widgets above the list.
    let list_widgets = crate::list_widget::manifest(runtime, ctx, res).await;
    // The record links whose columns the actor reads.
    let record_links = crate::link::record_links_manifest(ctx, res);
    // The list's query parameters beyond the common ones (`conventions.list`): the trash
    // modes, only where the actor may read the trash, so a client needn't guess them.
    let list_query = enforce::has_trash_access(res, ctx)
        .await
        .then(|| wire::manifest::ListQuery {
            trashed: Some(wire::manifest::TrashedQuery {
                values: vec![wire::manifest::TrashedMode::With, wire::manifest::TrashedMode::Only],
            }),
        });
    // The list's columns (readable ones only), totals, and this actor's export limit.
    let list_columns = res.list_columns().map(|columns| {
        columns
            .iter()
            .filter(|name| {
                enforce::readable_fields_with(res, &ctx.actor, &availability).any(|field| &field.name == *name)
            })
            .cloned()
            .collect::<Vec<_>>()
    });
    let export_limit = if ctx.actor.is_human() {
        None
    } else {
        res.agent_export_limit()
    };
    // The user resource offers "View as" (its rows and records say for whom).
    let view_as = (crate::impersonation::user_slug(runtime) == Some(res.slug())
        && crate::impersonation::can_impersonate(runtime, ctx))
    .then(|| wire::manifest::ViewAs {
        read_only: runtime
            .impersonation()
            .is_some_and(crate::impersonation::Config::read_only),
    });
    // The quick filters this viewer may use, from the fields and named filters it is published.
    let quick_filters = crate::filters::quick::published(res, &fields, &lists.filters);
    let abilities = enforce::abilities(res, ctx).await;
    let screens = crate::screens::project(runtime, ctx, res, &fields, &availability, &abilities);
    // The row buttons this viewer gets, place by place and in order: the actions and row links
    // it has, Edit when it may update, and View (the row menu's View is unconditional). A place
    // none of whose items the viewer gets is left out.
    let offered = |item: &str| match item {
        "@edit" => abilities.update,
        "@view" => true,
        name => {
            actions.iter().any(|entry| entry.name == name)
                || record_links
                    .iter()
                    .any(|link| link.name == name && link.placement.contains(&crate::link::LinkPlacement::Row))
        }
    };
    let row_buttons: Vec<Vec<String>> = res
        .row_buttons()
        .iter()
        .map(|slot| {
            slot.items()
                .iter()
                .filter(|item| offered(item))
                .cloned()
                .collect::<Vec<_>>()
        })
        .filter(|slot| !slot.is_empty())
        .collect();
    let row_button_look = res.row_button_look();
    let reorder = match res.reorder() {
        Some(reorder) if enforce::may_reorder(res, ctx).await => Some(wire::manifest::ReorderHints {
            column: reorder.column.clone(),
            within: reorder.within.clone(),
        }),
        _ => None,
    };
    let evaluation = enforce::evaluate::plans(runtime, ctx, res).await;
    let mut placed = visible.clone();
    if let Some(plans) = &evaluation {
        for d in res.draft_displays() {
            if plans
                .create
                .iter()
                .chain(&plans.update)
                .any(|p| p.derived.iter().any(|out| out.name == d.field.name))
            {
                placed.push(&d.field);
            }
        }
    }
    wire::manifest::ResourceSchema {
        evaluation,
        default_sort: enforce::default_sort_with(res, &ctx.actor, &availability).map(|sort| sort.spec()),
        reorder,
        per_page_options: res.per_page_options().to_vec(),
        group: res.group().map(str::to_owned),
        in_navigation: res.display_in_navigation(),
        global_search: res.globally_searchable(),
        preview_changes: res.preview_changes(),
        subtitle_field: res.subtitle_field().filter(|name| readable(name)).map(str::to_owned),
        abilities: wire::manifest::ResourceAbilities {
            actions: abilities,
            // The caller already checked that the actor may list `res`.
            explore: crate::explore::gate::enabled(runtime, res, &ctx.actor)
                .then(|| crate::explore::gate::ability_for(res, &ctx.actor)),
        },
        related,
        depends_on,
        metrics: crate::metric::visible(res, ctx)
            .await
            .into_iter()
            .map(|def| widget::strip_metric(res, def))
            .collect(),
        slug: res.slug().to_owned(),
        label: res.label().to_owned(),
        plural_label: res.plural_label().to_owned(),
        id_field: res.id_field().to_owned(),
        icon: res.icon().map(str::to_owned),
        title_field: res
            .title_field()
            .filter(|name| enforce::readable_fields(res, &ctx.actor).any(|field| field.name == *name))
            .map(str::to_owned),
        capabilities: res.store().capabilities(),
        // Derived from the store itself, which no capability setter can claim.
        create_idempotency: res.store().capabilities().create && res.atomic_store().is_some(),
        fields,
        transitions: crate::transitions::graphs(res, &actions),
        actions,
        // The tabs and panels holding a field of this manifest.
        layout: crate::fields::layout::manifest(&layout, &placed),
        screens,
        record_widgets,
        record_links,
        list_widgets,
        list_query,
        list_columns,
        row_buttons,
        row_button_look,
        totals: res.totals().entry(),
        paging: (res.large_table() && enforce::cursor::store_ready(res) && enforce::cursor::available())
            .then_some(wire::manifest::Paging::Cursor),
        export_limit,
        // A `filter_with` view also makes the rows depend on more than the actor's roles.
        scope_dynamic: res.has_access_hook() || lists.dynamic_views,
        filters: lists.filters,
        quick_filters,
        group_by: crate::list_shape::groups::options(res, &ctx.actor),
        views: lists.views,
        badge: lists.badge,
        home: lists.home,
        nav_order: res.nav_order(),
        view_as,
        // Outside the trash every row's soft-delete column is empty, so a list leaves it out
        // unless it shows deleted records.
        soft_delete_field: res
            .store()
            .soft_delete_column()
            .filter(|name| readable(name))
            .map(str::to_owned),
    }
}

/// `GET /schema`: the manifest with an `ETag` over its canonical content (so it varies with the
/// actor's kind, read-only flag, and roles), `Cache-Control: private, no-cache`, and `304` for a
/// matching `If-None-Match`.
pub async fn schema(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    Ok(etagged(&request, schema_body(&runtime, &ctx).await))
}

/// `GET /schema/index`: the names of what the manifest holds, with an `ETag` as `GET /schema`.
pub async fn schema_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let index = wire::manifest::SchemaIndex::from(manifest(&runtime, &ctx).await);
    Ok(etagged(&request, serde_json::to_value(index).unwrap_or_default()))
}

/// `GET /schema/resources/{slug}`: the resource's entry of the manifest, alone. A resource the
/// caller may not list answers as one that doesn't exist.
pub async fn schema_resource(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?.fresh_form();
    let res = enforce::resource(&runtime, &slug).map_err(traced(&ctx))?;
    if enforce::authorize(res.as_ref(), &ctx, Op::List).await.is_err() {
        return Err(traced(&ctx)(BackroomError::NotFound));
    }
    let entry = resource_entry(&runtime, &ctx, res.as_ref()).await;
    Ok(etagged(&request, serde_json::to_value(entry).unwrap_or_default()))
}

/// `GET /schema/pages/{page}`: the page's entry of the manifest, alone. A page the caller doesn't
/// see answers as one that doesn't exist.
pub async fn schema_page(Params(page): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?.fresh_form();
    let entry = crate::pages::page_manifest(&runtime, &ctx, &page)
        .await
        .map_err(traced(&ctx))?;
    Ok(etagged(&request, serde_json::to_value(entry).unwrap_or_default()))
}

/// What `GET /schema` answers for `ctx`: the manifest and the route map.
pub(crate) async fn schema_body(runtime: &PanelRuntime, ctx: &AdminContext) -> Value {
    let mut body = manifest(runtime, ctx).await;
    // The route map, for API clients (the panel's own screens know their routes).
    body.endpoints = Some(super::endpoints::endpoints());
    body.conventions = Some(super::endpoints::conventions());
    serde_json::to_value(body).unwrap_or_default()
}

/// The `ETag` `GET /schema` would answer for `ctx`, byte for byte: the shell hands it to the SPA,
/// which then skips the request when its stored copy carries the same tag.
pub(crate) async fn schema_etag(runtime: &PanelRuntime, ctx: &AdminContext) -> String {
    etag_of(&schema_body(runtime, ctx).await)
}

/// The `ETag` of a reply's body (quoted).
pub(crate) fn etag_of(body: &Value) -> String {
    format!("\"{}\"", canonical_hash(body))
}

/// `body` with an `ETag` over its canonical content, `Cache-Control: private, no-cache`, and `304`
/// for a matching `If-None-Match` (`names_etag`).
fn etagged(request: &Request, body: Value) -> Response {
    let etag = etag_of(&body);
    let cache = [("etag", etag.as_str()), ("cache-control", "private, no-cache")];
    let lines: Vec<&[u8]> = request
        .headers()
        .get_all("if-none-match")
        .iter()
        .map(|line| line.as_bytes())
        .collect();
    let fresh = names_etag(&lines, etag.as_bytes());
    if fresh {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    (cache, Json(body)).into_response()
}

/// Whether an `If-None-Match` field, all its `lines` taken as one comma list, names `etag` (a quoted
/// strong tag) by the weak comparison: a compressing proxy hands the browser `W/"<hash>"` for the
/// strong tag sent here, and that is still the same body. The field has to parse whole, as `*`
/// alone or a list of `"…"` / `W/"…"` tags: anything else, even beside the current tag, matches
/// nothing, so stray bytes never turn a request into a `304`.
fn names_etag(lines: &[&[u8]], etag: &[u8]) -> bool {
    let field = lines.join(&b","[..]);
    let ows = |byte: &u8| *byte == b' ' || *byte == b'\t';
    let start = field.iter().position(|byte| !ows(byte)).unwrap_or(field.len());
    let end = field.iter().rposition(|byte| !ows(byte)).map_or(start, |last| last + 1);
    if &field[start..end] == b"*" {
        return true;
    }
    let etagc = |byte: u8| byte == 0x21 || (0x23..=0x7e).contains(&byte) || byte >= 0x80;
    let mut found = false;
    let mut i = 0;
    loop {
        while i < field.len() && (ows(&field[i]) || field[i] == b',') {
            i += 1;
        }
        if i == field.len() {
            return found;
        }
        if field[i..].starts_with(b"W/") {
            i += 2;
        }
        if field.get(i) != Some(&b'"') {
            return false;
        }
        let tag = i;
        i += 1;
        while i < field.len() && etagc(field[i]) {
            i += 1;
        }
        if field.get(i) != Some(&b'"') {
            return false;
        }
        i += 1;
        found |= &field[tag..i] == etag;
        while i < field.len() && ows(&field[i]) {
            i += 1;
        }
        if i < field.len() && field[i] != b',' {
            return false;
        }
    }
}

/// `GET /banner` (session API): `{ "banner": … | null }` from the panel's provider, with
/// its own `ETag` (apart from `/schema`'s, so a banner never resets the SPA's cache); `404` when
/// the panel has no banner.
pub async fn banner(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let Some(provider) = runtime.banner() else {
        return Err(traced(&ctx)(BackroomError::NotFound));
    };
    let banner = crate::banner::evaluate(provider, runtime.id(), &ctx).await;
    let body = serde_json::to_value(wire::inbox::BannerReply { banner }).unwrap_or(Value::Null);
    Ok(etagged(&request, body))
}

/// `GET /search?q=&limit=`: global search across the resources the caller may list.
pub async fn search(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let params = query_map(&request);
    let limit = query_number(&params, "limit").map_err(traced(&ctx))?;
    let q = params.get("q").map_or("", String::as_str);
    let hits = enforce::search(&runtime, &ctx, q, limit).await.map_err(traced(&ctx))?;
    Ok(Json(wire::lookups::SearchReply { data: hits }).into_response())
}

/// `GET /resources/{slug}`: a scoped, projected page.
pub async fn list(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = parse_list_query(request.uri().query()).map_err(traced(&ctx))?;
    let page = enforce::list_labelled(&runtime, &ctx, &slug, query)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(page)).into_response())
}

/// Lists, counts, view counts, and badges are per viewer and change with every write.
const NO_STORE: [(&str, &str); 1] = [("cache-control", "private, no-store")];

pub(super) fn form_context(request: &Request) -> Result<crate::AdminContext, crate::context::TracedError> {
    let mut ctx = context(request)?;
    let mut values = request.headers().get_all("backroom-form-today").iter();
    ctx.form_anchor = values.next().map(|value| {
        if values.next().is_some() {
            String::new()
        } else {
            value.to_str().unwrap_or_default().to_owned()
        }
    });
    Ok(ctx)
}

/// Evaluate a partial create draft without preparing a write.
pub async fn evaluate_create(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    evaluate(&runtime, &request, &slug, None).await
}

/// Evaluate a partial edit draft on the scoped live record.
pub async fn evaluate_update(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    evaluate(&runtime, &request, &slug, Some(&id)).await
}

async fn evaluate(rt: &PanelRuntime, request: &Request, slug: &str, id: Option<&str>) -> ApiResult {
    let ctx = context(request)?;
    let mut body = json_object(request).map_err(traced(&ctx))?;
    let Some(Value::Object(data)) = body.remove("data").filter(|_| body.is_empty()) else {
        return Err(traced(&ctx)(BackroomError::invalid(crate::i18n::msg!(
            "refusal.draft_data"
        ))));
    };
    let expected = if_match(request).map_err(traced(&ctx))?;
    let answer = enforce::evaluate::evaluate(rt, &ctx, slug, id, expected.as_deref(), data)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(answer)).into_response())
}

/// The header a keyed create's retry answers with: nothing was written; the body is the record
/// the key's first request created, as the caller reads it now.
const REPLAYED: &str = "backroom-replayed";

/// `POST /resources/{slug}`: create (`201`). An `Idempotency-Key` makes a retry with the same key
/// and body answer the record the first request created (`201`, `Backroom-Replayed: true`).
pub async fn create(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    let key = idempotency_key(request.headers().get_all("idempotency-key").iter()).map_err(traced(&ctx))?;
    let data = json_object(&request).map_err(traced(&ctx))?;
    let written = enforce::create_keyed(&runtime, &ctx, &slug, data, key.as_deref())
        .await
        .map_err(traced(&ctx))?;
    let replayed = written.is_replayed();
    let mut response = (StatusCode::CREATED, Json(written)).into_response();
    if replayed {
        response
            .headers_mut()
            .insert(REPLAYED, laravel::http::HeaderValue::from_static("true"));
    }
    Ok(response)
}

/// A create's `Idempotency-Key`, read from every line of the header: absent is `None`; a second
/// line, a byte that isn't visible ASCII, or a value that isn't 1–128 characters is `422` (taking
/// the first line, or dropping an unreadable one, would turn a keyed retry into a second create).
fn idempotency_key<'a>(
    mut lines: impl Iterator<Item = &'a laravel::http::HeaderValue>,
) -> Result<Option<String>, BackroomError> {
    let invalid = |message| BackroomError::invalid_field("Idempotency-Key", message);
    let Some(header) = lines.next() else {
        return Ok(None);
    };
    if lines.next().is_some() {
        return Err(invalid(crate::i18n::msg!("rule.idempotency_key_once")));
    }
    let bytes = header.as_bytes();
    if !bytes.iter().all(u8::is_ascii_graphic) {
        return Err(invalid(crate::i18n::msg!("rule.idempotency_key_ascii")));
    }
    let key = String::from_utf8_lossy(bytes).into_owned();
    if key.is_empty() || key.len() > crate::approvals::MAX_KEY_CHARS {
        return Err(invalid(crate::i18n::msg!("rule.idempotency_key_length")));
    }
    Ok(Some(key))
}

/// `GET /resources/{slug}/records/{id}`: a scoped, projected record.
pub async fn show(Params((slug, id)): Params<(String, String)>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let fields = query.get("fields").map(|value| parse_fields(value));
    let trashed = query
        .get("trashed")
        .map(|value| parse_trashed(value, true))
        .transpose()
        .map_err(traced(&ctx))?
        .unwrap_or_default();
    let record = enforce::get_trashed(&runtime, &ctx, &slug, &id, fields, trashed)
        .await
        .map_err(traced(&ctx))?;
    let with = query_map(&request).get("with").cloned().unwrap_or_default();
    let tag = version_tag(&record.version);
    let pending = if with.split(',').any(|part| part.trim() == "pending") {
        record_pending(&runtime, &ctx, &slug, &id).await.map_err(traced(&ctx))?
    } else {
        None
    };
    let body = wire::records::RecordReply {
        record: &record,
        pending,
    };
    Ok(with_version_tag(Json(body).into_response(), tag))
}

/// A record's or a section's `version` as an `ETag`: the value a conditional write sends back in
/// `If-Match`.
pub(crate) fn version_tag(version: &str) -> Option<laravel::http::HeaderValue> {
    laravel::http::HeaderValue::from_str(&format!("\"{version}\"")).ok()
}

/// `response` with its `ETag`, when there is one.
pub(crate) fn with_version_tag(mut response: Response, tag: Option<laravel::http::HeaderValue>) -> Response {
    if let Some(tag) = tag {
        response.headers_mut().insert(laravel::http::header::ETAG, tag);
    }
    response
}

/// `with=pending` on a record: the pending approval requests on it, exactly as
/// `GET /approvals?status=pending&resource=&record=` lists them (at most 50), and their actors'
/// names on the session SPA only. `None` when the viewer can't read this key (where that list is
/// always empty) or the list is refused: the record is still answered, and nothing tells whether
/// requests exist.
async fn record_pending(
    runtime: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
) -> Result<Option<wire::records::RecordPending>, BackroomError> {
    if approvals::keys_hidden(runtime, &ctx.actor, slug) {
        return Ok(None);
    }
    let filter = approvals::ApprovalFilter {
        status: Some(ApprovalStatus::Pending),
        resource: Some(slug.to_owned()),
        record: Some(id.to_owned()),
        limit: 50,
    };
    let data = match approvals::list(runtime, ctx, filter).await {
        Ok(data) => data,
        Err(error) if error.is_forbidden() => return Ok(None),
        Err(error) => return Err(error),
    };
    let actors = if ctx.surface == crate::context::Surface::Web {
        Some(approval_actors(runtime, &data.iter().collect::<Vec<_>>()).await)
    } else {
        None
    };
    Ok(Some(wire::records::RecordPending { data, actors }))
}

/// `GET /resources/{slug}/records/{id}/duplicate`: a create form's prefill from a copy of the record
/// (`{ data, labels, title }`); nothing is written.
pub async fn duplicate(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let draft = enforce::duplicate(&runtime, &ctx, &slug, &id)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(draft).into_response())
}

/// The `If-Match` precondition: one `version`, quoted or bare. `*` and a missing header mean no
/// check; a list, a weak tag, or an empty value is `422`.
pub(crate) fn if_match(request: &Request) -> Result<Option<String>, BackroomError> {
    parse_if_match(request.headers().get_all("if-match").iter())
}

fn parse_if_match<'a>(
    mut lines: impl Iterator<Item = &'a laravel::http::HeaderValue>,
) -> Result<Option<String>, BackroomError> {
    let invalid = || BackroomError::invalid_field("If-Match", "Give one `version` of the record, or `*`.");
    let Some(header) = lines.next() else {
        return Ok(None);
    };
    if lines.next().is_some() {
        return Err(invalid());
    }
    let text = header.to_str().map_err(|_| invalid())?.trim();
    if text == "*" {
        return Ok(None);
    }
    let value = text
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(text);
    if value.is_empty()
        || value.starts_with("W/")
        || value.contains(|c: char| c == ',' || c == '"' || c.is_whitespace())
    {
        return Err(invalid());
    }
    Ok(Some(value.to_owned()))
}

/// `PATCH /resources/{slug}/records/{id}`: partial update (`If-Match`: the version it was read at).
pub async fn update(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    let expected = if_match(&request).map_err(traced(&ctx))?;
    let data = json_object(&request).map_err(traced(&ctx))?;
    let written = match enforce::update(&runtime, &ctx, &slug, &id, data, expected.as_deref()).await {
        Ok(written) => written,
        Err(error) => return stale_or(&runtime, &ctx, &slug, &id, error).await,
    };
    Ok(Json(written).into_response())
}

/// `PATCH /resources/{slug}/reorder`: moves one row after or before another (`{ id, after }` or
/// `{ id, before }`), with the moved row's expected version in `If-Match`. A stale version gets
/// `409 record_changed` with the row's current one, as the record route answers it.
pub async fn reorder(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let expected = if_match(&request).map_err(traced(&ctx))?;
    let body = json_object(&request).map_err(traced(&ctx))?;
    let (id, place) = crate::reorder::request(&body).map_err(traced(&ctx))?;
    match enforce::reorder(&runtime, &ctx, &slug, &id, place, expected.as_deref()).await {
        Ok(reordered) => Ok(Json(reordered).into_response()),
        Err(error) => stale_or(&runtime, &ctx, &slug, &id, error).await,
    }
}

/// A record write's refusal: `409 record_changed` with the record's current version (as
/// [`record_changed`] answers it), any other error as it is. The real write and its dry run
/// answer a stale `If-Match` alike.
async fn stale_or(runtime: &PanelRuntime, ctx: &AdminContext, slug: &str, id: &str, error: BackroomError) -> ApiResult {
    if !matches!(error, BackroomError::RecordChanged) {
        return Err(traced(ctx)(error));
    }
    let current = enforce::get_fields(runtime, ctx, slug, id, None)
        .await
        .ok()
        .map(|record| record.version);
    Ok(record_changed(ctx, current))
}

/// `409 record_changed` with `error.current_version`, the version a retry sends in `If-Match`
/// once it has read the record again (absent when the caller can no longer read it), and that
/// version as the `ETag`.
pub(crate) fn record_changed(ctx: &AdminContext, current: Option<String>) -> Response {
    let tag = current.as_deref().and_then(version_tag);
    let mut error = BackroomError::RecordChanged.detail(Some(&ctx.trace_id));
    error.current_version = current;
    let body = wire::errors::ErrorEnvelope { error };
    with_version_tag((StatusCode::CONFLICT, Json(body)).into_response(), tag)
}

/// `POST /resources/{slug}/dry-run`: the create's checks, nothing written (`200 {
/// status: "dry_run", .. }`, or the error the create would give).
pub async fn create_dry_run(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    let data = json_object(&request).map_err(traced(&ctx))?;
    let dry = enforce::create_dry_run_labelled(&runtime, &ctx, &slug, data)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(dry).into_response())
}

/// `PATCH /resources/{slug}/records/{id}/dry-run`, with `If-Match` as for `PATCH`.
pub async fn update_dry_run(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    let expected = if_match(&request).map_err(traced(&ctx))?;
    let data = json_object(&request).map_err(traced(&ctx))?;
    match enforce::update_dry_run_labelled(&runtime, &ctx, &slug, &id, data, expected.as_deref()).await {
        Ok(dry) => Ok(Json(dry).into_response()),
        Err(error) => stale_or(&runtime, &ctx, &slug, &id, error).await,
    }
}

/// `DELETE /resources/{slug}/records/{id}/dry-run`, with `If-Match` as for `DELETE`.
pub async fn destroy_dry_run(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let expected = if_match(&request).map_err(traced(&ctx))?;
    match enforce::delete_dry_run(&runtime, &ctx, &slug, &id, expected.as_deref()).await {
        Ok(dry) => Ok(Json(dry).into_response()),
        Err(error) => stale_or(&runtime, &ctx, &slug, &id, error).await,
    }
}

/// The header a soft `DELETE` answers with: the opaque Undo marker of that deletion.
const TRASHED_AT: &str = "backroom-trashed-at";

/// `DELETE /resources/{slug}/records/{id}`: delete (`204`; `If-Match` as for `PATCH`). A soft delete
/// answers `Backroom-Trashed-At`, which an Undo passes to `@restore` as `if_trashed_at`.
pub async fn destroy(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let expected = if_match(&request).map_err(traced(&ctx))?;
    // The retry key of a delete that waits for the owner's confirmation.
    let key = request.header("idempotency-key").map(str::to_owned);
    // The body is optional, and says only why the caller asks.
    let reason = match request.content().is_some_and(|body| !body.is_empty()) {
        true => json_object(&request)
            .and_then(|body| approvals::sent_reason(&body))
            .map_err(traced(&ctx))?,
        false => None,
    };
    let held = approvals::Held {
        key: key.as_deref(),
        reason: reason.as_deref(),
    };
    let marker = match enforce::delete_marking(&runtime, &ctx, &slug, &id, expected.as_deref(), held).await {
        Ok(enforce::Marked::Done(marker)) => marker,
        Ok(enforce::Marked::Pending(receipt)) => return Ok((StatusCode::ACCEPTED, Json(receipt)).into_response()),
        Err(error) => return stale_or(&runtime, &ctx, &slug, &id, error).await,
    };
    let mut response = StatusCode::NO_CONTENT.into_response();
    // A soft delete names its trash when the actor may run `@restore` on this record now, in the
    // contexts a run uses: `@restore` with `if_trashed_at` undoes this deletion only.
    let restorable = match (&marker, enforce::resource(&runtime, &slug)) {
        (Some(_), Ok(res)) => {
            crate::lifecycle::tells_marker(res.as_ref(), &ctx)
                && approvals::may_run_on(res.as_ref(), &ctx, &id, crate::lifecycle::RESTORE).await
        }
        _ => false,
    };
    if let Some(value) = marker
        .filter(|_| restorable)
        .and_then(|marker| laravel::http::HeaderValue::from_str(&marker).ok())
    {
        response.headers_mut().insert(TRASHED_AT, value);
    }
    Ok(response)
}

/// `GET /resources/{slug}/options?field=&q=&limit=`: relation-picker options.
pub async fn options(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let field = query.get("field").map(String::as_str).unwrap_or_default();
    let limit = query_number(&query, "limit").map_err(traced(&ctx))?.unwrap_or(20);
    // `purpose=display|create|set|attach` (default `display`). Many fields clamp `limit`
    // to 1–200; belongs-to fields keep their fixed 50.
    let q = query.get("q").map(String::as_str);
    // `id`, `with[<parent_col>]` (an empty value is `null`: no options) and `key`.
    let with = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .filter_map(|(name, value)| {
            let column = name.strip_prefix("with[")?.strip_suffix(']')?.to_owned();
            Some((
                column,
                if value.is_empty() {
                    Value::Null
                } else {
                    Value::String(value.into_owned())
                },
            ))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    // `write` (the manifest's `picker.purpose`) and a bare `with` pick `create` or `set`.
    let purpose = enforce::OptionsPurpose::resolve(
        query.get("purpose").map(String::as_str),
        query.contains_key("id"),
        !with.is_empty(),
    )
    .map_err(traced(&ctx))?;
    let args = enforce::OptionsArgs {
        id: query.get("id").cloned(),
        with,
        key: query.get("key").cloned().map(Value::String),
    };
    let options = enforce::options_for(&runtime, &ctx, &slug, field, purpose, q, limit, &args)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(wire::lookups::RelationOptions { data: options }).into_response())
}

/// One filtered page of a readable many relation, with pivot columns and affordances.
pub async fn related(
    Params((slug, id, rel)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let request = child_request(request.uri().query(), false).map_err(traced(&ctx))?;
    let page = crate::relations::related(&runtime, &ctx, &slug, &id, &rel, request)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(page)).into_response())
}

/// `GET /resources/{slug}/records/{id}/tabs/{tab}`: a related tab's page.
pub async fn tab(
    Params((slug, id, tab)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let request = child_request(request.uri().query(), true).map_err(traced(&ctx))?;
    let page = crate::tabs::tab(&runtime, &ctx, &slug, &id, &tab, request)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(page)).into_response())
}

/// Preserve each filter operand, including empty strings. The older scalar parameters
/// keep their last non-empty value. Reject unsupported parameters before reading the parent.
fn child_request(raw: Option<&str>, tab: bool) -> Result<ListRequest, BackroomError> {
    let mut query = std::collections::BTreeMap::new();
    let mut conditions = Vec::new();
    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if let Some(spec) = key.strip_prefix("filter[") {
            conditions.push(parse_condition(spec, &value)?);
        } else if matches!(key.as_ref(), "page" | "per_page" | "q" | "sort" | "fields") {
            if !value.is_empty() {
                query.insert(key.into_owned(), value.into_owned());
            }
        } else {
            return Err(BackroomError::invalid_field(
                key.into_owned(),
                if tab {
                    crate::i18n::msg!("tab.params")
                } else {
                    crate::i18n::msg!("relation.params")
                },
            ));
        }
    }
    Ok(ListRequest {
        page: query_number(&query, "page")?,
        per_page: query_number(&query, "per_page")?,
        sort: query.remove("sort"),
        search: query.remove("q"),
        fields: query.get("fields").map(|value| parse_fields(value)),
        conditions,
        ..ListRequest::default()
    })
}

/// One comma-separated header for the chosen import mode.
pub async fn import_template(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    crate::impersonation::gate(&ctx, crate::impersonation::Gate::Never).map_err(traced(&ctx))?;
    let res = enforce::resource(&runtime, &slug).map_err(traced(&ctx))?;
    let mut modes = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .filter(|(k, _)| k == "mode")
        .map(|(_, v)| v);
    let mode = modes.next().filter(|_| modes.next().is_none());
    let (mode, line) = crate::import::template::download(&runtime, &ctx, res.as_ref(), mode.as_deref())
        .await
        .map_err(traced(&ctx))?;
    let disposition = format!(
        "attachment; filename=\"{}-{}.csv\"",
        csv_file_stem(&slug),
        mode.as_str()
    );
    Ok((
        [
            ("content-type", "text/csv; charset=utf-8"),
            ("content-disposition", disposition.as_str()),
            ("cache-control", "no-store"),
        ],
        line,
    )
        .into_response())
}

/// `GET /resources/{slug}/export?format=csv|jsonl`: the actor's readable columns, row-capped.
pub async fn export(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    crate::impersonation::gate(&ctx, crate::impersonation::Gate::Never).map_err(traced(&ctx))?;
    let list = parse_list_query(request.uri().query()).map_err(traced(&ctx))?;
    let format = match query_map(&request).get("format").map(String::as_str) {
        None | Some("csv") => ExportFormat::Csv,
        Some("jsonl") => ExportFormat::Jsonl,
        Some(_) => {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "format",
                "Use `csv` or `jsonl`.",
            )));
        }
    };
    let mut flags = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "with_version")
        .map(|(_, v)| v);
    let with_version = match (flags.next().as_deref(), flags.next()) {
        (None | Some("0"), None) => false,
        (Some("1"), None) => true,
        _ => {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "with_version",
                crate::i18n::msg!("export.with_version"),
            )));
        }
    };
    let export = enforce::export_with_version(&runtime, &ctx, &slug, list, format, with_version)
        .await
        .map_err(traced(&ctx))?;
    Ok(export_response(export))
}

/// A bounded export answers with its body; a streamed one with a download that ends early (and
/// fails in the browser) when a chunk fails.
fn export_response(export: enforce::Export) -> Response {
    match export {
        enforce::Export::Bounded {
            file_name,
            content_type,
            body,
            ..
        } => {
            let disposition = format!("attachment; filename=\"{file_name}\"");
            (
                [
                    ("content-type", content_type),
                    ("content-disposition", disposition.as_str()),
                    ("cache-control", "no-store"),
                ],
                body,
            )
                .into_response()
        }
        enforce::Export::Streamed {
            file_name,
            content_type,
            body,
        } => {
            let mut response = laravel::http::Download::try_stream(file_name, body)
                .content_type(content_type)
                .into_response();
            let headers = response.headers_mut();
            for (name, value) in [("cache-control", "no-store"), ("x-accel-buffering", "no")] {
                headers.insert(name, laravel::http::HeaderValue::from_static(value));
            }
            response
        }
    }
}

/// `POST /resources/{slug}/actions/{name}`: `200` with the result, or `202` with a pending
/// approval receipt.
pub async fn run_action(
    Params((slug, name)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    // A page action's preflight, before the body is read.
    crate::page_actions::preflight(&runtime, &ctx, &slug, &name)
        .await
        .map_err(traced(&ctx))?;
    let body = json_object(&request).map_err(traced(&ctx))?;
    let action_request = ActionRequest::from_body(body).map_err(traced(&ctx))?;
    let outcome = approvals::run_action(&runtime, &ctx, &slug, &name, action_request)
        .await
        .map_err(traced(&ctx))?;
    let status = match &outcome {
        ActionOutcome::PendingApproval(receipt) if receipt.status == "pending_approval" => StatusCode::ACCEPTED,
        ActionOutcome::Queued(_) => StatusCode::ACCEPTED,
        _ => StatusCode::OK,
    };
    let location = match &outcome {
        ActionOutcome::Queued(receipt) => run_location(&runtime, &ctx, &receipt.run_id),
        _ => None,
    };
    // A secret is in this reply only: nothing may keep it.
    let private = approvals::reveals_secret(&outcome);
    let mut response = (status, Json(outcome)).into_response();
    if private {
        response.headers_mut().insert(
            laravel::http::header::CACHE_CONTROL,
            laravel::http::HeaderValue::from_static("private, no-store"),
        );
    }
    if let Some(location) = location.and_then(|location| laravel::http::HeaderValue::from_str(&location).ok()) {
        response.headers_mut().insert(laravel::http::header::LOCATION, location);
        response
            .headers_mut()
            .insert(laravel::http::header::RETRY_AFTER, retry_run());
    }
    Ok(response)
}

/// `POST /resources/{slug}/actions/{name}/dry-run`: `200` with what the run would do now (no
/// envelope), or the run's own error, unaudited.
pub async fn dry_run_action(
    Params((slug, name)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = super::api::form_context(&request)?;
    // A page action's preflight, before the body is read.
    crate::page_actions::preflight(&runtime, &ctx, &slug, &name)
        .await
        .map_err(traced(&ctx))?;
    let body = json_object(&request).map_err(traced(&ctx))?;
    let action_request = ActionRequest::from_body(body).map_err(traced(&ctx))?;
    let dry = approvals::dry_run(&runtime, &ctx, &slug, &name, action_request)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(dry)).into_response())
}

/// `GET /resources/{slug}/actions/{name}/options/{input}?q=&limit=`: the choices a computed
/// option input offers the caller, `{ "data": [{ "value", "label" }] }`; authorized as
/// the action's availability, `404` for an input without computed options.
pub async fn action_options(
    Params((slug, name, input)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    // A page action's preflight, before `limit` is read.
    crate::page_actions::preflight(&runtime, &ctx, &slug, &name)
        .await
        .map_err(traced(&ctx))?;
    let query = query_map(&request);
    let limit = query_number(&query, "limit")
        .map_err(traced(&ctx))?
        .unwrap_or(approvals::MAX_OPTIONS_LIMIT);
    let choices = approvals::action_options(
        &runtime,
        &ctx,
        &slug,
        &name,
        &input,
        query.get("q").map(String::as_str),
        limit,
    )
    .await
    .map_err(traced(&ctx))?;
    Ok(Json(wire::lookups::ChoiceOptions { data: choices }).into_response())
}

/// `GET /resources/{slug}/actions/{name}/prefill/{id}`: the input values the action suggests for
/// record `id`, `{ "data": { "<input>": value, .. } }`, never cached.
pub async fn action_prefill(
    Params((slug, name, id)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let data = approvals::action_prefill(&runtime, &ctx, &slug, &name, &id)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::lookups::ActionPrefill { data })).into_response())
}

/// `GET /resources/{slug}/filters/{name}/options?q=&limit=`: the values a named
/// filter's provider offers the caller, `{ "data": [{ "value", "label" }] }`; `404` unless the
/// caller lists the resource and may use the filter.
pub async fn filter_options(
    Params((slug, name)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let limit = query_number(&query, "limit").map_err(traced(&ctx))?.unwrap_or(200);
    let choices =
        crate::filters::filter_options(&runtime, &ctx, &slug, &name, query.get("q").map(String::as_str), limit)
            .await
            .map_err(traced(&ctx))?;
    Ok(Json(wire::lookups::FilterOptions { data: choices }).into_response())
}

/// `GET /filters/{name}/options?q=&limit=`: a dashboard filter's provider options.
pub async fn board_filter_options(Params(name): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let limit = query_number(&query, "limit").map_err(traced(&ctx))?.unwrap_or(200);
    let choices = widget::filter_options(
        &runtime,
        &ctx,
        &[widget::Board::dashboard(&runtime)],
        &name,
        query.get("q").map(String::as_str),
        limit,
    )
    .await
    .map_err(traced(&ctx))?;
    Ok(Json(wire::lookups::FilterOptions { data: choices }).into_response())
}

/// `<api prefix>/runs/{id}`, under the mount the action's request came in on: the session API
/// for the SPA, the Bearer API for a Bearer request. `None` when that mount isn't there, rather
/// than another mount's path the caller can't use.
fn run_location(runtime: &PanelRuntime, ctx: &AdminContext, run_id: &str) -> Option<String> {
    location_on(ctx.surface, runtime.session_api(), runtime.api_path(), run_id)
}

/// [`run_location`] for a request on `surface`, with the panel's session API and Bearer API.
fn location_on(
    surface: crate::Surface,
    session_api: Option<String>,
    api: Option<String>,
    run_id: &str,
) -> Option<String> {
    let prefix = match surface {
        crate::Surface::Web => session_api?,
        crate::Surface::Api => api?,
        _ => return None,
    };
    Some(format!("{}/runs/{run_id}", prefix.trim_end_matches('/')))
}

async fn run_actors(runtime: &PanelRuntime, runs: &[&RunView]) -> crate::actors::ActorNames {
    let mut actors = Vec::new();
    for run in runs {
        actors.push((run.requested_by_kind, run.requested_by.clone()));
        if let Some(approver) = &run.approved_by {
            actors.push((ActorKind::Human, approver.clone()));
        }
    }
    crate::actors::names(runtime, &actors).await
}

/// `GET /runs?scope=mine|visible&status=active|done|<status>&resource=&page=&per_page=`: the runs
/// the caller may see, newest first, metadata only.
pub async fn runs_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let scope = match query.get("scope").map(String::as_str) {
        None | Some("mine") => runs::RunScope::Mine,
        Some("visible") => runs::RunScope::Visible,
        Some(_) => {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "scope",
                "Use `mine` or `visible`.",
            )));
        }
    };
    let status = query
        .get("status")
        .map(|status| runs::StatusFilter::parse(status))
        .transpose()
        .map_err(traced(&ctx))?;
    let run_query = runs::RunQuery {
        scope,
        status,
        resource: query.get("resource").cloned(),
        page: query_number(&query, "page").map_err(traced(&ctx))?.unwrap_or(1),
        per_page: query_number(&query, "per_page").map_err(traced(&ctx))?.unwrap_or(20),
    };
    let page = runs::list(&runtime, &ctx, run_query).await.map_err(traced(&ctx))?;
    let actors = run_actors(&runtime, &page.data.iter().collect::<Vec<_>>()).await;
    Ok(Json(wire::oversight::RunsPage {
        data: page.data,
        page: page.page,
        per_page: page.per_page,
        has_more: page.has_more,
        actors,
    })
    .into_response())
}

/// `GET /runs/{id}`: one run as the caller may see it (`404` when they may not).
pub async fn runs_show(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let run = runs::get(&runtime, &ctx, &id).await.map_err(traced(&ctx))?;
    let actors = run_actors(&runtime, &[&run]).await;
    let ended = run.status.is_terminal();
    let mut response = Json(wire::oversight::RunOne { data: run, actors }).into_response();
    if !ended {
        response
            .headers_mut()
            .insert(laravel::http::header::RETRY_AFTER, retry_run());
    }
    Ok(response)
}

/// How long a client waits before it reads a queued or running run again, in seconds.
fn retry_run() -> laravel::http::HeaderValue {
    laravel::http::HeaderValue::from_static("1")
}

/// `POST /runs/{id}/cancel`: `202` with the run; `409` once it ended, `403` for callers who may
/// not cancel it (read-only callers included), `404` for a run they may not see.
pub async fn runs_cancel(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let run = runs::cancel(&runtime, &ctx, &id).await.map_err(traced(&ctx))?;
    Ok((StatusCode::ACCEPTED, Json(wire::oversight::RunCancelled { data: run })).into_response())
}

/// `GET /inbox`: the header's counts in one read: `approvals_waiting`,
/// `notifications_unread` (exact up to 99, `100` meaning more; `null` for agents and services),
/// `runs_active` (the caller's queued and running runs) and `has_approvals` (whether the
/// `Approvals` link shows).
pub async fn inbox(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let waiting = approvals::waiting_count(&runtime, &ctx).await.map_err(traced(&ctx))?;
    let unread = crate::notify::unread_count(&ctx).await.map_err(traced(&ctx))?;
    let active = crate::notify::runs_active(&ctx).await.map_err(traced(&ctx))?;
    // The configuration says so, something waits, or the actor sees a request.
    let has_approvals = runtime.may_have_approvals()
        || waiting > 0
        || approvals::any_visible(&runtime, &ctx).await.map_err(traced(&ctx))?;
    Ok(Json(wire::inbox::Inbox {
        approvals_waiting: waiting,
        notifications_unread: unread,
        runs_active: active,
        has_approvals,
    })
    .into_response())
}

/// `GET /notifications?before=<id>&limit=20`: the caller's notices, newest first (people only).
pub async fn notifications_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let limit = query_number(&query, "limit")
        .map_err(traced(&ctx))?
        .unwrap_or(crate::notify::PAGE_DEFAULT);
    let page = crate::notify::list(&runtime, &ctx, query.get("before").map(String::as_str), limit)
        .await
        .map_err(traced(&ctx))?;
    let senders: Vec<(ActorKind, String)> = page
        .data
        .iter()
        .filter_map(|notice| notice.sender.as_ref().map(|sender| (sender.kind, sender.id.clone())))
        .collect();
    let actors = crate::actors::names(&runtime, &senders).await;
    Ok(Json(wire::inbox::NoticePage {
        data: page.data,
        has_more: page.has_more,
        actors,
    })
    .into_response())
}

/// `POST /notifications`: an agent or service sends a notice under the panel's opt-in (`201`).
pub async fn notifications_store(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let body = json_object(&request).map_err(traced(&ctx))?;
    let id = crate::notify::send_request(&runtime, &ctx, &body)
        .await
        .map_err(traced(&ctx))?;
    let created = wire::inbox::NoticeCreated {
        data: wire::inbox::NoticeId { id },
    };
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

/// `POST /notifications/{id}/read`: marks one of the caller's notices read.
pub async fn notifications_read(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let marked = crate::notify::mark_read(&runtime, &ctx, &id)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(wire::inbox::MarkedReply { data: marked }).into_response())
}

/// `POST /notifications/read-all`: marks every notice of the caller's read; replies with how many
/// and the runs of the notices it marked.
pub async fn notifications_read_all(request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let done = crate::notify::read_all(&ctx).await.map_err(traced(&ctx))?;
    Ok(Json(wire::inbox::ReadAllReply { data: done }).into_response())
}

/// `GET /widgets?ids=a,b&range=`: the dashboard items (widgets and dashboard metrics) the actor
/// may see, resolved in layout order; `ids` selects some (`404` when any is unknown or hidden).
pub async fn widgets(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let raw = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .into_owned()
        .find(|(key, _)| key == "ids")
        .map(|(_, value)| value);
    let ids: Option<Vec<String>> = raw.map(|text| {
        let mut ids: Vec<String> = text
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids
    });
    let query = query_map(&request);
    let ask = batch_ask(&request, &query);
    let data = widget::resolve_all_in(
        &runtime,
        &ctx,
        &[widget::Board::dashboard(&runtime)],
        ids.as_deref(),
        &ask,
    )
    .await
    .map_err(traced(&ctx))?;
    Ok(Json(wire::items::ItemsReply { data }).into_response())
}

/// `GET /widgets/{id}?range=`: one item of the dashboard universe, a widget or
/// `metric:{slug}:{name}` (`404` for an unknown or hidden id before the range is read).
pub async fn widget(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let csv = wants_csv(&query).map_err(traced(&ctx))?;
    let mut ask = board_ask(&request, &query);
    ask.export = csv;
    let data = widget::resolve_one_in(&runtime, &ctx, &[widget::Board::dashboard(&runtime)], &id, &ask)
        .await
        .map_err(traced(&ctx))?;
    if csv {
        return csv_reply(&ctx, data, None, None).await;
    }
    // The item's own failure keeps its envelope (with its trace) and answers with its status.
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "dashboard", "item": id }),
    ))
}

// --- Record widgets ---------------------------------------------------------------------

/// `GET /resources/{slug}/records/{id}/widgets?names=a,b&range=`: the record widgets of the record the
/// actor discovers, resolved in declaration order (`names` selects some). A hidden record and one
/// without discoverable widgets are the same `404`.
pub async fn record_widgets(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let names: Option<Vec<String>> = query.get("names").map(|text| {
        let mut names: Vec<String> = text
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        names.retain(|name| seen.insert(name.clone()));
        names
    });
    let data = crate::record_widget::resolve_all(
        &runtime,
        &ctx,
        &slug,
        &id,
        names.as_deref(),
        query.get("range").map(String::as_str),
    )
    .await
    .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::items::ItemsReply { data })).into_response())
}

/// `GET /resources/{slug}/records/{id}/widgets/{widget}?range=`: one record widget; its own failure keeps
/// its envelope and answers with its status.
pub async fn record_widget(
    Params((slug, id, widget)): Params<(String, String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let csv = wants_csv(&query).map_err(traced(&ctx))?;
    let data = crate::record_widget::resolve_one_as(
        &runtime,
        &ctx,
        &slug,
        &id,
        &widget,
        query.get("range").map(String::as_str),
        csv,
    )
    .await
    .map_err(traced(&ctx))?;
    if csv {
        return csv_reply(&ctx, data, Some(&slug), None).await;
    }
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "record", "resource": slug, "record": id, "widget": widget }),
    ))
}

/// Every successful single-item JSON reply: `Cache-Control: private, no-store` and a weak
/// `ETag` over the panel, the caller (as the item cache keys it), the identity, the route
/// placement with its query, and the projected envelope without `computed_at` and `cached`. A
/// matching `If-None-Match` is `304` with the tag and the envelope's `computed_at` and `cached` as
/// headers. The item is computed either way. An item error keeps its envelope and status, untagged.
pub(crate) fn item_response(
    rt: &PanelRuntime,
    request: &Request,
    ctx: &AdminContext,
    data: crate::data::ItemResult,
    placement: Value,
) -> Response {
    if let crate::data::ItemOutcome::Error(error) = &data.outcome {
        return (
            status_of(&error.code),
            NO_STORE,
            Json(wire::items::ItemErrorReply { data }),
        )
            .into_response();
    }
    let mut envelope = serde_json::to_value(&data).unwrap_or(Value::Null);
    if let Some(fields) = envelope.as_object_mut() {
        fields.remove("computed_at");
        fields.remove("cached");
    }
    let mut query: Vec<(String, String)> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .into_owned()
        .filter(|(key, _)| key != "fresh")
        .collect();
    query.sort();
    let caller = {
        let mut key = crate::item_cache::Key::new(rt.id(), "etag", "");
        key.caller(ctx);
        key.finish()
    };
    let tag = canonical_hash(&json!({
        "panel": rt.id(),
        "caller": caller,
        "identity": crate::impersonation::identity_of(rt, ctx),
        "variant": { "placement": placement, "query": query },
        "envelope": envelope,
    }));
    let etag = format!("W/\"{tag}\"");
    let computed_at = serde_json::to_value(data.computed_at)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let cached = if data.cached { "true" } else { "false" };
    let headers = [
        ("etag", etag.as_str()),
        ("cache-control", "private, no-store"),
        ("x-backroom-computed-at", computed_at.as_str()),
        ("x-backroom-cached", cached),
    ];
    if none_match(request, &tag) {
        return (StatusCode::NOT_MODIFIED, headers).into_response();
    }
    (headers, Json(wire::items::ItemReply { data })).into_response()
}

/// Whether `If-None-Match` names `tag` (weak comparison, comma lists over any number of lines;
/// `*` never matches an item).
fn none_match(request: &Request, tag: &str) -> bool {
    request
        .headers()
        .get_all("if-none-match")
        .iter()
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(','))
        .map(|candidate| {
            let candidate = candidate.trim();
            candidate.strip_prefix("W/").unwrap_or(candidate)
        })
        .any(|candidate| candidate.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) == Some(tag))
}

/// Whether a single-item request asks for its CSV (`format=csv`); any other `format` is
/// `400`.
pub(crate) fn wants_csv(query: &std::collections::BTreeMap<String, String>) -> Result<bool, BackroomError> {
    match query.get("format").map(String::as_str) {
        None | Some("json") => Ok(false),
        Some("csv") => Ok(true),
        Some(_) => Err(BackroomError::BadRequest(crate::i18n::msg!("error.bad_request"))),
    }
}

/// An item id as a file name: anything outside `[A-Za-z0-9_.-]` becomes `_`.
fn csv_file_stem(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The CSV download of an exported item, audited (`widget.exported`) before it answers.
/// The item's own failure keeps its JSON envelope and status; a result that isn't a table with
/// `export_csv` is `400`.
pub(crate) async fn csv_reply(
    ctx: &AdminContext,
    data: crate::data::ItemResult,
    resource: Option<&str>,
    page: Option<&str>,
) -> ApiResult {
    if let crate::data::ItemOutcome::Error(error) = &data.outcome {
        return Ok((
            status_of(&error.code),
            NO_STORE,
            Json(wire::items::ItemErrorReply { data }),
        )
            .into_response());
    }
    let body = widget::export_table(ctx, &data, resource, page)
        .await
        .map_err(traced(ctx))?;
    let disposition = format!("attachment; filename=\"{}.csv\"", csv_file_stem(&data.id));
    Ok((
        [
            ("content-type", "text/csv; charset=utf-8"),
            ("content-disposition", disposition.as_str()),
            ("cache-control", "private, no-store"),
        ],
        body,
    )
        .into_response())
}

/// The HTTP status of an error envelope's `code` (see `BackroomError::code`).
pub(crate) fn status_of(code: &str) -> StatusCode {
    match code {
        "unauthenticated" => StatusCode::UNAUTHORIZED,
        "forbidden" => StatusCode::FORBIDDEN,
        "not_found" => StatusCode::NOT_FOUND,
        "bad_request" => StatusCode::BAD_REQUEST,
        "validation_failed" | "too_slow" => StatusCode::UNPROCESSABLE_ENTITY,
        "quota_exceeded" => StatusCode::TOO_MANY_REQUESTS,
        "conflict" | "record_changed" => StatusCode::CONFLICT,
        "busy" => StatusCode::SERVICE_UNAVAILABLE,
        "gone" => StatusCode::GONE,
        "unsupported" => StatusCode::METHOD_NOT_ALLOWED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `GET /metrics/{slug}?range=&<the list's parameters>`: the resource's metrics the actor may see;
/// `sync_list` metrics read the list the parameters select.
pub async fn metrics(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let list = list_params(&request).map_err(traced(&ctx))?;
    let data = crate::metric::resolve_all_in(&runtime, &ctx, &slug, query.get("range").map(String::as_str), list)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::items::ItemsReply { data })).into_response())
}

/// `GET /metrics/{slug}/{name}?range=&<the list's parameters>`: one metric.
pub async fn metric(
    Params((slug, name)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let list = list_params(&request).map_err(traced(&ctx))?;
    let data = crate::metric::resolve_in(
        &runtime,
        &ctx,
        &slug,
        &name,
        query.get("range").map(String::as_str),
        list,
    )
    .await
    .map_err(traced(&ctx))?;
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "metric", "resource": slug, "metric": name }),
    ))
}

// --- Explore ------------------------------------------------------------------------------------

/// `GET /resources/{slug}/aggregate?measure=&by=&over=&range=&top=&<the list's parameters>[&format=csv]`:
/// one aggregate over the rows the actor's list returns for the same parameters. Any other key is
/// `422`; the list's own syntax errors answer after the aggregate's gate, as the list would.
pub async fn aggregate(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let pairs: Vec<(String, String)> = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    let mut spec = Vec::new();
    let mut list = Vec::new();
    let mut format: Option<bool> = None;
    for (key, value) in &pairs {
        match key.as_str() {
            "measure" | "by" | "over" | "range" | "top" => spec.push((key.as_str(), value.as_str())),
            "q" | "search" | "view" | "trashed" => list.push((key.as_str(), value.as_str())),
            filter if filter.starts_with("filter[") => list.push((key.as_str(), value.as_str())),
            "format" if format.is_some() => {
                return Err(traced(&ctx)(BackroomError::invalid_field(
                    "format",
                    crate::i18n::msg!("explore.given_twice", name = "format"),
                )));
            }
            "format" => match value.as_str() {
                "csv" => format = Some(true),
                "json" => format = Some(false),
                _ => {
                    return Err(traced(&ctx)(BackroomError::invalid_field(
                        "format",
                        crate::i18n::msg!("explore.format"),
                    )));
                }
            },
            other => return Err(traced(&ctx)(crate::explore::spec::unknown_parameter(other))),
        }
    }
    let spec = crate::explore::spec::ExploreSpec::from_pairs(spec).map_err(traced(&ctx))?;
    let kept: String = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(list)
        .finish();
    let (list, malformed) = match parse_list_query(Some(&kept)) {
        Ok(list) => (list, None),
        Err(error) => (ListRequest::default(), Some(error)),
    };
    let export = format == Some(true);
    let ask = crate::explore::Ask {
        spec,
        list,
        malformed,
        export,
    };
    let data = match crate::explore::run(&runtime, &ctx, &slug, ask).await {
        Ok(data) => data,
        Err(failure) => {
            let mut response = traced(&ctx)(failure.error).into_response();
            if let Some(seconds) = failure.retry_after
                && let Ok(value) = laravel::http::HeaderValue::from_str(&seconds.to_string())
            {
                response.headers_mut().insert(laravel::http::header::RETRY_AFTER, value);
            }
            return Ok(response);
        }
    };
    if export {
        let (body, rows) = crate::explore::csv(&data).ok_or_else(|| traced(&ctx)(widget::export_unavailable()))?;
        audit::record(
            &ctx,
            audit::AuditEntry::new("widget.exported", audit::Outcome::Ok)
                .resource(slug.as_str())
                .after(json!({ "item": data.id, "format": "csv", "rows": rows })),
        )
        .await
        .map_err(traced(&ctx))?;
        let disposition = format!("attachment; filename=\"aggregate-{}.csv\"", csv_file_stem(&slug));
        return Ok((
            [
                ("content-type", "text/csv; charset=utf-8"),
                ("content-disposition", disposition.as_str()),
                ("cache-control", "private, no-store"),
            ],
            body,
        )
            .into_response());
    }
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "aggregate", "resource": slug }),
    ))
}

// --- List widgets ---------------------------------------------------------------------

/// The list's parameters of a synced read: `filter[..]`, `view`, `q`/`search` and
/// `trashed`, parsed as the list parses them (never as board filters). `page`, `per_page`, `sort`,
/// `fields` and `count` are ignored.
pub(crate) fn list_params(request: &Request) -> Result<ListRequest, BackroomError> {
    let kept: String = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(
            form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                // A widget synced to a list reads its rows, never its grouping or its extras.
                .filter(|(key, _)| {
                    !matches!(
                        key.as_ref(),
                        "page" | "per_page" | "sort" | "fields" | "count" | "group_by" | "with"
                    )
                }),
        )
        .finish();
    parse_list_query(Some(&kept))
}

/// A list widget request's `range`, list parameters and `fresh` (exactly one `fresh=1`); a malformed
/// one is answered after the items' visibility.
fn list_ask<'r>(
    request: &Request,
    query: &'r std::collections::BTreeMap<String, String>,
) -> crate::list_widget::ListAsk<'r> {
    let (list, mut malformed) = match list_params(request) {
        Ok(list) => (list, None),
        Err(error) => (ListRequest::default(), Some(error)),
    };
    let flags: Vec<String> = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .filter(|(key, _)| key == "fresh")
        .map(|(_, value)| value.into_owned())
        .collect();
    let fresh = match flags.as_slice() {
        [] => false,
        [one] if one == "1" => true,
        _ => {
            malformed.get_or_insert(BackroomError::invalid_field(
                "fresh",
                crate::i18n::msg!("board_filter.fresh_value"),
            ));
            false
        }
    };
    crate::list_widget::ListAsk {
        range: query.get("range").map(String::as_str),
        list,
        fresh,
        malformed,
    }
}

/// `GET /resources/{slug}/list-widgets?ids=a,b&range=&<the list's parameters>`: the list widgets
/// the actor sees above the list, resolved in declaration order; synced ones read the list's rows.
pub async fn list_widgets(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let ids: Option<Vec<String>> = query.get("ids").map(|text| {
        let mut ids: Vec<String> = text
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids
    });
    let ask = list_ask(&request, &query);
    let data = crate::list_widget::resolve_all(&runtime, &ctx, &slug, ids.as_deref(), ask)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(wire::items::ItemsReply { data }).into_response())
}

/// `GET /resources/{slug}/list-widgets/{id}?range=&fresh=&<the list's parameters>`: one list widget;
/// its own failure keeps its envelope and answers with its status.
pub async fn list_widget(
    Params((slug, id)): Params<(String, String)>,
    runtime: PanelRuntime,
    request: Request,
) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let ask = list_ask(&request, &query);
    let data = crate::list_widget::resolve_one(&runtime, &ctx, &slug, &id, ask)
        .await
        .map_err(traced(&ctx))?;
    Ok(item_response(
        &runtime,
        &request,
        &ctx,
        data,
        json!({ "route": "list", "resource": slug, "item": id }),
    ))
}

/// `GET /governance`: the dashboard's governance row (`null` for numbers the actor may not see).
pub async fn governance(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let data = crate::governance::summary(&runtime, &ctx).await.map_err(traced(&ctx))?;
    Ok(Json(wire::oversight::GovernanceReply { data }).into_response())
}

/// The actors of `approvals` (requester, decider) named for the response.
async fn approval_actors(runtime: &PanelRuntime, approvals: &[&approvals::ApprovalView]) -> crate::actors::ActorNames {
    let mut actors = Vec::new();
    for approval in approvals {
        actors.push((approval.requested_by_kind, approval.requested_by_id.clone()));
        // The person a request acts for, and its confirmer.
        for decider in [
            &approval.approved_by_id,
            &approval.decided_by_id,
            &approval.on_behalf_of,
            &approval.confirm_by_id,
        ]
        .into_iter()
        .flatten()
        {
            actors.push((ActorKind::Human, decider.clone()));
        }
    }
    crate::actors::names(runtime, &actors).await
}

fn approval_status(
    query: &std::collections::BTreeMap<String, String>,
) -> Result<Option<ApprovalStatus>, BackroomError> {
    query
        .get("status")
        .map(|status| {
            ApprovalStatus::parse(status).ok_or_else(|| BackroomError::invalid_field("status", "Unknown status."))
        })
        .transpose()
}

/// `GET /approvals`: with `view=waiting|history` a page of the inbox (`page`, `per_page`,
/// `status` for history); without it, the requests the actor may see, newest first (`status`,
/// `resource`, `record`, `limit`).
pub async fn approvals_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = query_map(&request);
    let status = approval_status(&query).map_err(traced(&ctx))?;
    let view = match query.get("view").map(String::as_str) {
        None => None,
        Some("waiting") => Some(approvals::InboxView::Waiting),
        Some("history") => Some(approvals::InboxView::History),
        Some(_) => {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "view",
                "Use `waiting` or `history`.",
            )));
        }
    };
    if let Some(view) = view {
        let inbox = approvals::InboxQuery {
            status,
            resource: query.get("resource").cloned(),
            record: query.get("record").cloned(),
            page: query_number(&query, "page").map_err(traced(&ctx))?.unwrap_or(1),
            per_page: query_number(&query, "per_page").map_err(traced(&ctx))?.unwrap_or(25),
        };
        let page = approvals::inbox(&runtime, &ctx, view, inbox)
            .await
            .map_err(traced(&ctx))?;
        let actors = approval_actors(&runtime, &page.data.iter().collect::<Vec<_>>()).await;
        return Ok(Json(wire::oversight::ApprovalInboxPage {
            data: page.data,
            page: page.page,
            per_page: page.per_page,
            has_more: page.has_more,
            actors,
        })
        .into_response());
    }
    let limit = query_number(&query, "limit")
        .map_err(traced(&ctx))?
        .unwrap_or(50)
        .min(200);
    let filter = approvals::ApprovalFilter {
        status,
        resource: query.get("resource").cloned(),
        record: query.get("record").cloned(),
        limit,
    };
    let data = approvals::list(&runtime, &ctx, filter).await.map_err(traced(&ctx))?;
    let actors = approval_actors(&runtime, &data.iter().collect::<Vec<_>>()).await;
    Ok(Json(wire::oversight::ApprovalList { data, actors }).into_response())
}

async fn one_approval(runtime: &PanelRuntime, approval: approvals::ApprovalView) -> Response {
    let actors = approval_actors(runtime, &[&approval]).await;
    Json(wire::oversight::ApprovalOne { data: approval, actors }).into_response()
}

/// `GET /approvals/waiting`: `{ "count": n }`, the pending requests the caller could decide.
pub async fn approvals_waiting(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let count = approvals::waiting_count(&runtime, &ctx).await.map_err(traced(&ctx))?;
    Ok(Json(wire::oversight::WaitingCount { count }).into_response())
}

/// `GET /approvals/{id}`.
pub async fn approvals_show(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let approval = approvals::get(&runtime, &ctx, &id).await.map_err(traced(&ctx))?;
    Ok(one_approval(&runtime, approval).await)
}

fn decision_reason(request: &Request) -> Option<String> {
    json_object(request)
        .ok()
        .and_then(|body| body.get("reason").and_then(Value::as_str).map(str::to_owned))
}

/// `POST /approvals/{id}/approve`: human approvers only; executes as the requester.
pub async fn approve(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let approval = approvals::approve(&runtime, &ctx, &id, decision_reason(&request))
        .await
        .map_err(traced(&ctx))?;
    Ok(one_approval(&runtime, approval).await)
}

/// `POST /approvals/{id}/reject`: human approvers only.
pub async fn reject(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let approval = approvals::reject(&runtime, &ctx, &id, decision_reason(&request))
        .await
        .map_err(traced(&ctx))?;
    Ok(one_approval(&runtime, approval).await)
}

/// `POST /approvals/{id}/withdraw`: the requester, or the person a delegated requester acts for.
pub async fn withdraw(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let approval = approvals::withdraw(&runtime, &ctx, &id).await.map_err(traced(&ctx))?;
    Ok(one_approval(&runtime, approval).await)
}

/// `GET /audit?resource=&record=&actor=&event=&page=&per_page=`: administrators only.
pub async fn audit_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    audit::ensure_can_read(&runtime, &ctx.actor).map_err(traced(&ctx))?;
    let query = query_map(&request);
    let filters = audit_query(&query).map_err(traced(&ctx))?;
    let page = audit::list(&runtime, &ctx, filters).await.map_err(traced(&ctx))?;
    let mut actors = Vec::new();
    for row in &page.data {
        actors.push((row.actor_kind, row.actor_id.clone()));
        if let (Some(id), Some(kind)) = (&row.requested_by_id, row.requested_by_kind) {
            actors.push((kind, id.clone()));
        }
        if let Some(id) = &row.approved_by_id {
            actors.push((ActorKind::Human, id.clone()));
        }
        // The person an agent acted for.
        if let Some(id) = &row.on_behalf_of {
            actors.push((ActorKind::Human, id.clone()));
        }
        // The admin behind a row, and the person a lifecycle row names.
        if let Some(id) = &row.impersonator_id {
            actors.push((ActorKind::Human, id.clone()));
        }
        if audit::IMPERSONATION_EVENTS.contains(&row.event.as_str())
            && let Some(target) = row
                .after
                .as_ref()
                .and_then(|after| after.get("target"))
                .and_then(Value::as_str)
        {
            actors.push((ActorKind::Human, target.to_owned()));
        }
    }
    let actors = crate::actors::names(&runtime, &actors).await;
    let body = wire::oversight::AuditPage {
        data: page.data,
        page: page.page,
        per_page: page.per_page,
        total: page.total,
        actors,
    };
    Ok(Json(body).into_response())
}

/// One enum value per comma-separated item of `key` (`422` naming `key` for an unknown one).
fn enum_list<T: serde::de::DeserializeOwned>(
    query: &std::collections::BTreeMap<String, String>,
    key: &str,
) -> Result<Vec<T>, BackroomError> {
    let Some(text) = query.get(key) else {
        return Ok(Vec::new());
    };
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            serde_json::from_value(Value::String(item.to_owned()))
                .map_err(|_| BackroomError::invalid_field(key, format!("Unknown value `{item}`.")))
        })
        .collect()
}

fn timestamp(
    query: &std::collections::BTreeMap<String, String>,
    key: &str,
) -> Result<Option<Timestamp>, BackroomError> {
    query
        .get(key)
        .map(|text| {
            text.parse::<Timestamp>()
                .map_err(|_| BackroomError::invalid_field(key, "Use an RFC 3339 timestamp."))
        })
        .transpose()
}

fn audit_query(query: &std::collections::BTreeMap<String, String>) -> Result<AuditQuery, BackroomError> {
    let actor_kind = match enum_list::<ActorKind>(query, "actor_kind")?.as_slice() {
        [] => None,
        [kind] => Some(*kind),
        _ => return Err(BackroomError::invalid_field("actor_kind", "Give one kind.")),
    };
    Ok(AuditQuery {
        resource: query.get("resource").cloned(),
        subject: query.get("record").cloned(),
        actor: query.get("actor").cloned(),
        event: query.get("event").cloned(),
        actor_kind,
        outcomes: enum_list(query, "outcome")?,
        surfaces: enum_list(query, "surface")?,
        trace: query.get("trace").cloned(),
        token: query.get("token").cloned(),
        impersonator: query.get("impersonator").cloned(),
        on_behalf_of: query.get("on_behalf_of").cloned(),
        impersonated: match query.get("impersonated").map(String::as_str) {
            None => None,
            Some("true") => Some(true),
            Some("false") => Some(false),
            Some(_) => {
                return Err(BackroomError::invalid_field(
                    "impersonated",
                    crate::i18n::msg!("rule.shape.boolean"),
                ));
            }
        },
        from: timestamp(query, "from")?,
        to: timestamp(query, "to")?,
        page: query_number(query, "page")?,
        per_page: query_number(query, "per_page")?,
    })
}

/// `GET /tokens`: human administrators; a person under the personal-token rules gets
/// their own delegated tokens.
pub async fn tokens_index(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    crate::impersonation::gate(&ctx, crate::impersonation::Gate::Never).map_err(traced(&ctx))?;
    let mut data = if tokens::can_manage_tokens(&ctx.actor, runtime.admin_roles()) {
        // The admin list, filtered by client after `tokens::visible`.
        let client = query_map(&request).remove("oauth_client_id");
        tokens::list(&ctx, runtime.admin_roles()).await.map(|mut list| {
            if let Some(client) = client {
                list.retain(|token| token.oauth_client_id.as_deref() == Some(client.as_str()));
            }
            list
        })
    } else if tokens::personal_policy(&runtime, &ctx).is_some() {
        tokens::list_personal(&ctx).await
    } else if ctx.in_verified_session() {
        // Anyone else sees their own app connections, whatever their roles now.
        tokens::list_own_oauth(&ctx).await
    } else {
        tokens::list(&ctx, runtime.admin_roles()).await
    }
    .map_err(traced(&ctx))?;
    tokens::name_clients(&ctx, &mut data).await.map_err(traced(&ctx))?;
    for token in &mut data {
        token.can_clear_trip = crate::guardrails::can_clear(&runtime, &ctx, token).await;
    }
    let mut actors = Vec::new();
    for token in &data {
        actors.push((token.actor_kind, token.actor_id.clone()));
        if let Some(owner) = &token.on_behalf_of {
            actors.push((ActorKind::Human, owner.clone()));
        }
        if crate::parse_human_actor_id(&token.created_by_id).is_some() {
            actors.push((ActorKind::Human, token.created_by_id.clone()));
        }
    }
    let actors = crate::actors::names(&runtime, &actors).await;
    Ok(Json(wire::tokens::TokenList { data, actors }).into_response())
}

/// `POST /tokens`: human administrators only; `201 { "data": { "token" }, "reveal": { "label",
/// "value" } }`, the raw `bkrm_…` secret shown once and never cached. An optional
/// `idempotency_key` beside the token request makes a repeat `409 already_ran`.
pub async fn tokens_store(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    crate::impersonation::gate(&ctx, crate::impersonation::Gate::Never).map_err(traced(&ctx))?;
    let mut body = json_object(&request).map_err(traced(&ctx))?;
    let key = match body.remove("idempotency_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) => Some(key),
        Some(_) => {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "idempotency_key",
                "Must be 1–128 characters.",
            )));
        }
    };
    // A person's own agents, under the personal-token caps.
    if let Some(policy) = tokens::personal_policy(&runtime, &ctx) {
        if body.contains_key("claims") {
            return Err(traced(&ctx)(BackroomError::invalid_field(
                "claims",
                crate::i18n::msg!("rule.token_personal_claims"),
            )));
        }
        let personal: tokens::PersonalRequest = serde_json::from_value(Value::Object(body))
            .map_err(|error| traced(&ctx)(BackroomError::invalid(format!("Invalid token request: {error}"))))?;
        let minted = tokens::mint_personal(&ctx, policy, personal, key.as_deref())
            .await
            .map_err(traced(&ctx))?;
        let body = wire::tokens::TokenMinted::of(&minted, None);
        return Ok((StatusCode::CREATED, NO_STORE, Json(body)).into_response());
    }
    // A refused minter learns nothing from the request's shape.
    if !tokens::can_manage_tokens(&ctx.actor, runtime.admin_roles()) {
        return Err(traced(&ctx)(BackroomError::Forbidden(crate::i18n::msg!(
            "refusal.token_admins"
        ))));
    }
    // A bad claim set is a `claims` field error, not a malformed request.
    let claims = match body.remove("claims") {
        None => crate::claims::Claims::new(),
        // `null` isn't "no claims": `from_json` refuses it as a field error.
        Some(value) => crate::claims::Claims::from_json(&value).map_err(|error| {
            traced(&ctx)(BackroomError::invalid_field(
                "claims",
                crate::i18n::msg!("rule.claims", problem = error),
            ))
        })?,
    };
    let mut mint: MintRequest = serde_json::from_value(Value::Object(body))
        .map_err(|error| traced(&ctx)(BackroomError::invalid(format!("Invalid token request: {error}"))))?;
    mint.claims = claims;
    let minted = tokens::mint_keyed(&ctx, runtime.admin_roles(), mint, key.as_deref())
        .await
        .map_err(traced(&ctx))?;
    let note = tokens::confirmation_note(&runtime, &minted.token).await;
    let body = wire::tokens::TokenMinted::of(&minted, note.as_deref());
    Ok((StatusCode::CREATED, NO_STORE, Json(body)).into_response())
}

/// `DELETE /tokens/{id}`: human administrators only.
pub async fn tokens_destroy(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    crate::impersonation::gate(&ctx, crate::impersonation::Gate::Never).map_err(traced(&ctx))?;
    let mut token = if tokens::can_manage_tokens(&ctx.actor, runtime.admin_roles()) {
        tokens::revoke_audited(&ctx, runtime.admin_roles(), &id, false).await
    } else if tokens::personal_policy(&runtime, &ctx).is_some() {
        tokens::revoke_personal(&ctx, &id).await
    } else if ctx.in_verified_session() {
        tokens::revoke_own_oauth(&ctx, &id).await
    } else {
        tokens::revoke_audited(&ctx, runtime.admin_roles(), &id, false).await
    }
    .map_err(traced(&ctx))?;
    token.name_builtin_client(&ctx);
    Ok(Json(wire::tokens::TokenRevoked { data: token }).into_response())
}

/// `POST /tokens/{id}/clear-trip`: a person clears a token's tripped guardrail (an
/// administrator, or the person the token acts for); `200 { "data": token }`. `404` for a token
/// the caller may not see, `403` for an agent, a service, a read-only person or one viewing as
/// someone, `409` for a token that isn't tripped.
pub async fn tokens_clear_trip(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let mut token = crate::guardrails::clear_trip(&runtime, &ctx, &id)
        .await
        .map_err(traced(&ctx))?;
    token.name_builtin_client(&ctx);
    Ok(Json(wire::tokens::TokenTripCleared { data: token }).into_response())
}

/// `POST /tokens/{id}/restore`: human administrators only; a person's assistant that was turned off
/// answers them again. `404` for any other token.
pub async fn tokens_restore(Params(id): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let token = tokens::assistant::restore(&ctx, runtime.admin_roles(), &id)
        .await
        .map_err(traced(&ctx))?;
    Ok(Json(wire::tokens::TokenRestored { data: token }).into_response())
}

/// `GET /guardrails`: the caller's guardrails, read fresh on every call (never cached): its
/// token's trip and each budget's approximate use.
pub async fn guardrails(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let data = crate::guardrails::trip_state(&runtime, &ctx)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::tokens::GuardrailsReply { data })).into_response())
}

/// Query parameters, without empty values.
pub(crate) fn query_map(request: &Request) -> std::collections::BTreeMap<String, String> {
    form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .into_owned()
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

/// A board request's `range`, `filter[name]` pairs and `fresh` (`1` or `true`).
pub(crate) fn board_ask<'r>(
    request: &Request,
    query: &'r std::collections::BTreeMap<String, String>,
) -> widget::Ask<'r> {
    let raw = request.uri().query().unwrap_or("");
    let (filters, mut malformed) = match crate::board_filter::RawFilters::from_query(Some(raw)) {
        Ok(filters) => (filters, None),
        Err(error) => (crate::board_filter::RawFilters::default(), Some(error)),
    };
    // From the raw pairs (`query_map` drops `fresh=` and collapses repeats): exactly one `fresh=1`.
    let flags: Vec<String> = form_urlencoded::parse(raw.as_bytes())
        .filter(|(key, _)| key == "fresh")
        .map(|(_, value)| value.into_owned())
        .collect();
    let fresh = match flags.as_slice() {
        [] => false,
        [one] if one == "1" => true,
        _ => {
            malformed.get_or_insert(BackroomError::invalid_field(
                "fresh",
                crate::i18n::msg!("board_filter.fresh_value"),
            ));
            false
        }
    };
    widget::Ask {
        range: query.get("range").map(String::as_str),
        filters,
        fresh,
        malformed,
        bad_range: None,
        export: false,
    }
}

/// [`board_ask`] for a batch route: `fresh` is a single-item route's alone, so here it is
/// refused (after the visibility checks, as other malformed values are).
pub(crate) fn batch_ask<'r>(
    request: &Request,
    query: &'r std::collections::BTreeMap<String, String>,
) -> widget::Ask<'r> {
    let mut ask = board_ask(request, query);
    if ask.fresh
        || form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).any(|(key, _)| key == "fresh")
    {
        ask.malformed.get_or_insert(BackroomError::invalid_field(
            "fresh",
            crate::i18n::msg!("board_filter.fresh_one"),
        ));
        ask.fresh = false;
    }
    ask
}

/// An optional positive-integer query parameter (`422` when malformed).
pub(crate) fn query_number(
    query: &std::collections::BTreeMap<String, String>,
    key: &str,
) -> Result<Option<u64>, BackroomError> {
    query
        .get(key)
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|_| BackroomError::invalid_field(key, "Must be a positive integer."))
        })
        .transpose()
}

fn sorted_roles(roles: &[String]) -> Vec<String> {
    let mut roles = roles.to_vec();
    roles.sort();
    roles
}

/// Any unknown API path: a JSON `404`. A path that matches another method's route on this mount
/// answers `405` with `Allow` (or `200` for `OPTIONS`), restoring Laravel's method-not-allowed
/// reply under method-aware routing where `ANY /{*rest}` otherwise matches first. A path shaped
/// like a record route from before record routes moved under `records/` says where they are now.
/// It reads only the path, so the answer is the same whether the resource exists and whoever asks.
pub async fn not_found(request: Request) -> ApiResult {
    let ctx = context(&request)?;
    if let Some(rest) = request.route("rest") {
        let allowed = allowed_methods(rest, ctx.surface == crate::context::Surface::Web);
        if !allowed.is_empty() {
            let mut response = if request.method() == laravel::http::Method::OPTIONS {
                StatusCode::OK.into_response()
            } else {
                laravel::abort(405).into_response()
            };
            if let Ok(header_value) = laravel::http::HeaderValue::from_str(&allowed.join(", ")) {
                response
                    .headers_mut()
                    .insert(laravel::http::header::ALLOW, header_value);
            }
            return Ok(response);
        }
    }
    let error = match request.route("rest").and_then(old_record_slug) {
        Some(slug) => BackroomError::RecordPathMoved(crate::i18n::msg!("error.record_path_moved", slug = slug)),
        None => BackroomError::NotFound,
    };
    Err(traced(&ctx)(error))
}

/// The HTTP methods served at `/{rest}` on this mount, sorted and deduplicated (with `HEAD`
/// whenever `GET` is allowed), or empty when no concrete API route matches the path.
fn allowed_methods(rest: &str, is_session: bool) -> Vec<&'static str> {
    let trimmed = rest.trim_start_matches('/');
    let parts: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };
    let mut allowed = Vec::new();
    for route in crate::wire::routes::ROUTES {
        if route.method == "ANY" {
            continue;
        }
        if route.mount == crate::wire::routes::Mount::Session && !is_session {
            continue;
        }
        let pattern = route.path.trim_start_matches('/');
        let mut pat_parts = if pattern.is_empty() {
            Vec::new()
        } else {
            pattern.split('/').collect()
        };
        if pat_parts.len() != parts.len() {
            continue;
        }
        let matches = pat_parts.drain(..).zip(parts.iter().copied()).all(|(pat, seg)| {
            if pat.starts_with('{') && pat.ends_with('}') {
                !seg.is_empty()
            } else {
                pat == seg
            }
        });
        if matches {
            allowed.push(route.method);
            if route.method == "GET" {
                allowed.push("HEAD");
            }
        }
    }
    allowed.sort_unstable();
    allowed.dedup();
    allowed
}

/// The slug of `rest` (a path below the API mount) when it reads as an old record route,
/// `resources/{slug}/{key}[/…]`: `{key}` is no word a collection route starts with (`count`,
/// `export`, `records`, …), and the slug is a slug's characters.
fn old_record_slug(rest: &str) -> Option<&str> {
    let mut parts = rest.trim_start_matches('/').split('/');
    if parts.next()? != "resources" {
        return None;
    }
    let slug = parts.next().filter(|slug| {
        !slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    })?;
    let key = parts.next().filter(|key| !key.is_empty())?;
    let collection = crate::wire::routes::ROUTES.iter().any(|route| {
        route
            .path
            .strip_prefix("/resources/{slug}/")
            .and_then(|below| below.split('/').next())
            == Some(key)
    });
    (!collection).then_some(slug)
}

/// Parses the raw request body (never the middleware-rewritten input, so `TrimStrings` and
/// `ConvertEmptyStringsToNull` can't alter submitted values) as a JSON object.
pub(crate) fn json_object(request: &Request) -> Result<Row, BackroomError> {
    let body = request
        .content()
        .filter(|body| !body.is_empty())
        .ok_or_else(|| BackroomError::invalid("A JSON object body is required."))?;
    match serde_json::from_slice::<Value>(body)? {
        Value::Object(object) => Ok(object),
        _ => Err(BackroomError::invalid("A JSON object body is required.")),
    }
}

/// Parses `?page=&per_page=&sort=-col&q=&filter[col][op]=val` (`filter[col]=val` means `eq`).
/// `GET /resources/{slug}/count?<the list's q, filter, and view>`: `{ total, exact }`, authorized
/// and validated like the list and capped by the resource's totals mode.
pub async fn count(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = parse_list_query(request.uri().query()).map_err(traced(&ctx))?;
    let counted = enforce::list_count(&runtime, &ctx, &slug, query)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(counted)).into_response())
}

/// `GET /resources/{slug}/views?<the list's q, filter, and trashed>`: `{ data: [{ name, count,
/// exact }] }` for the views the caller may use, each counted under the current chips and search,
/// so a tab never promises rows its list won't show. The query parses as the list's, so a chip or
/// search the list refuses is refused here too.
pub async fn views(Params(slug): Params<String>, runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    let query = parse_list_query(request.uri().query()).map_err(traced(&ctx))?;
    let counts = crate::filters::view_counts_matching(&runtime, &ctx, &slug, query)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::lookups::ViewCounts { data: counts })).into_response())
}

/// `GET /badges`: `{ data: { slug: { count, exact, tone, view, label } }, pages: { page_id: … } }`
/// for the caller (pages beside resources, so an id never meets a slug).
pub async fn badges(runtime: PanelRuntime, request: Request) -> ApiResult {
    let ctx = context(&request)?;
    // One read of the panel's clock for every badge in the reply.
    let today = crate::metric::today_in(ctx.timezone());
    let badges = crate::filters::badges_on(&runtime, &ctx, today)
        .await
        .map_err(traced(&ctx))?;
    let pages = crate::filters::page_badges_on(&runtime, &ctx, today)
        .await
        .map_err(traced(&ctx))?;
    Ok((NO_STORE, Json(wire::lookups::Badges { data: badges, pages })).into_response())
}

/// Parses a list's query string: paging, sort, search, `fields`, `count`, `view`, `trashed`,
/// `versions`, `with` (a comma list; a list knows `row_actions` and `summaries`), `group_by`, and
/// `filter[..]` conditions (unknown keys pass through untouched).
pub fn parse_list_query(query: Option<&str>) -> Result<ListRequest, BackroomError> {
    let mut request = ListRequest::default();
    let number = |key: &str, value: &str| {
        value
            .parse::<u64>()
            .map_err(|_| BackroomError::invalid_field(key, "Must be a positive integer."))
    };
    let pairs = form_urlencoded::parse(query.unwrap_or_default().as_bytes());
    // Beside a cursor, `page` is only noted: the list refuses the pair before any value of it.
    let cursor = pairs.clone().any(|(key, _)| key == "cursor");
    for (key, value) in pairs {
        match key.as_ref() {
            "page" if cursor => request.page_sent = true,
            "page" => request.page = Some(number("page", &value)?),
            "cursor" => request.cursor = Some(value.into_owned()),
            "per_page" => request.per_page = Some(number("per_page", &value)?),
            "sort" => request.sort = Some(value.into_owned()),
            "q" | "search" => request.search = Some(value.into_owned()),
            "fields" => request.fields = Some(parse_fields(&value)),
            "count" => {
                request.count = Some(match value.as_ref() {
                    "true" | "1" => true,
                    "false" | "0" => false,
                    _ => return Err(BackroomError::invalid_field("count", "Must be true or false.")),
                });
            }
            "view" => request.view = Some(value.into_owned()).filter(|view| !view.is_empty()),
            "trashed" => request.trashed = Some(parse_trashed(&value, false)?),
            "versions" => {
                request.versions = match value.as_ref() {
                    "true" | "1" => true,
                    "false" | "0" => false,
                    _ => return Err(BackroomError::invalid_field("versions", "Must be true or false.")),
                };
            }
            "with" => {
                for part in value.split(',') {
                    match part.trim() {
                        "row_actions" => request.with_row_actions = true,
                        "summaries" => request.with_summaries = true,
                        _ => {}
                    }
                }
            }
            "group_by" => request.group_by = Some(value.into_owned()),
            key => {
                if let Some(spec) = key.strip_prefix("filter[") {
                    request.conditions.push(parse_condition(spec, &value)?);
                }
            }
        }
    }
    Ok(request)
}

/// A `trashed=` value: `with` or `only` (`with` only, for one record).
pub(crate) fn parse_trashed(value: &str, one: bool) -> Result<crate::context::Trashed, BackroomError> {
    match crate::context::Trashed::parse(value) {
        Some(crate::context::Trashed::Only) if one => Err(BackroomError::invalid_field(
            "trashed",
            "Use `with` to read a record in trash.",
        )),
        Some(mode) => Ok(mode),
        None => Err(BackroomError::invalid_field("trashed", "Use `with` or `only`.")),
    }
}

/// `fields=a,b` as names (an empty value is an empty list: the kernel answers `422`).
fn parse_fields(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parses `field]` / `field][op]` and its value; the kernel checks the field, then the operator.
/// A bare `filter[x]=v` is `eq` with `explicit_op: false` (a named filter's input).
fn parse_condition(spec: &str, value: &str) -> Result<enforce::Condition, BackroomError> {
    let invalid = || BackroomError::invalid_field("filter", "Malformed filter.");
    let (field, rest) = spec.split_once(']').ok_or_else(invalid)?;
    let explicit_op = !rest.is_empty();
    let op = match rest {
        "" => "eq",
        rest => rest
            .strip_prefix('[')
            .and_then(|op| op.strip_suffix(']'))
            .ok_or_else(invalid)?,
    };
    if field.is_empty() {
        return Err(invalid());
    }
    // A query string carries text; `null` takes a boolean, so read its flag here.
    let value = match (op, value) {
        ("null", "true" | "1") => Value::Bool(true),
        ("null", "false" | "0") => Value::Bool(false),
        (_, value) => Value::String(value.to_owned()),
    };
    Ok(enforce::Condition {
        field: field.to_owned(),
        op: Some(op.to_owned()),
        value,
        explicit_op,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_none_match_parses_whole_and_compares_weakly() {
        let names = |lines: &[&[u8]]| names_etag(lines, b"\"abc\"");
        for matching in [
            &[&b"\"abc\""[..]][..],
            &[b"W/\"abc\""],
            &[b" * "],
            &[b"\"x\", W/\"abc\""],
            &[b"\"a,b\",\"abc\""],
            &[b"\"x\" ,, \"abc\" ,"],
            &[b"\"\xfe\", \"abc\""],
            &[b"\"x\"", b"W/\"abc\""],
        ] {
            assert!(
                names(matching),
                "{:?}",
                matching.iter().map(|l| String::from_utf8_lossy(l)).collect::<Vec<_>>()
            );
        }
        for other in [
            &[][..],
            &[&b""[..]],
            &[b" , "],
            &[b"\"x\""],
            &[b"\"a,*,b\""],
            &[b"abc"],
            &[b"W/abc"],
            &[b"w/\"abc\""],
            &[b"W/ \"abc\""],
            &[b"\"abc"],
            &[b"W/\"abc\"junk"],
            &[b"\"stale\"\"abc\""],
            &[b"\"stale\"*"],
            &[b"\"stale\" \"abc\""],
            &[b"*, \"abc\""],
            &[b"*", b"\"abc\""],
            &[b"\"stale\"*", b"\"abc\""],
            &[b"\"a\x01\", \"abc\""],
        ] {
            assert!(
                !names(other),
                "{:?}",
                other.iter().map(|l| String::from_utf8_lossy(l)).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn csv_file_names_keep_only_safe_characters() {
        assert_eq!(csv_file_stem("orders-report_2.v1"), "orders-report_2.v1");
        assert_eq!(csv_file_stem("metric:a b/\"c\"\\é"), "metric_a_b__c___");
    }

    #[test]
    fn if_match_takes_one_line_with_one_value() {
        let value = |text: &str| laravel::http::HeaderValue::from_str(text).expect("header");
        let parse = |lines: &[&str]| {
            let values: Vec<_> = lines.iter().map(|text| value(text)).collect();
            parse_if_match(values.iter()).map_err(|error| error.code())
        };
        assert_eq!(parse(&[]), Ok(None));
        assert_eq!(parse(&["*"]), Ok(None));
        assert_eq!(parse(&["\"abc\""]), Ok(Some("abc".to_owned())));
        assert_eq!(parse(&["abc"]), Ok(Some("abc".to_owned())));
        for invalid in [&["*", "\"abc\""][..], &["\"a\", \"b\""], &["W/\"a\""], &["\"\""]] {
            assert_eq!(parse(invalid), Err("validation_failed"), "{invalid:?}");
        }
    }

    #[test]
    fn a_create_key_takes_one_line_of_visible_ascii() {
        let parse = |lines: &[&[u8]]| {
            let values: Vec<_> = lines
                .iter()
                .map(|bytes| laravel::http::HeaderValue::from_bytes(bytes).expect("header"))
                .collect();
            idempotency_key(values.iter()).map_err(|error| error.code())
        };
        assert_eq!(parse(&[]), Ok(None));
        assert_eq!(parse(&[b"order-7"]), Ok(Some("order-7".to_owned())));
        let longest = "k".repeat(128);
        assert_eq!(parse(&[longest.as_bytes()]), Ok(Some(longest.clone())));
        let too_long = "k".repeat(129);
        for invalid in [
            &[&b"a"[..], b"a"][..],
            &[b"a", b"b"],
            &[b""],
            &[too_long.as_bytes()],
            &[b"a b"],
            &[b"a\tb"],
            &[b"caf\xc3\xa9"],
            &[b"\xfe"],
        ] {
            assert_eq!(parse(invalid), Err("validation_failed"), "{invalid:?}");
        }
    }

    #[test]
    fn parses_list_queries() {
        let request = parse_list_query(Some(
            "page=2&per_page=10&sort=-title&q=rust&filter[status][ne]=published&filter[author_id]=7",
        ))
        .unwrap();
        assert_eq!(request.page, Some(2));
        assert_eq!(request.per_page, Some(10));
        assert_eq!(request.sort.as_deref(), Some("-title"));
        assert_eq!(request.search.as_deref(), Some("rust"));
        let conditions: Vec<(&str, Option<&str>)> = request
            .conditions
            .iter()
            .map(|condition| (condition.field.as_str(), condition.op.as_deref()))
            .collect();
        assert_eq!(conditions, [("status", Some("ne")), ("author_id", Some("eq"))]);
        assert!(parse_list_query(Some("filter[x=1")).is_err());
        assert!(parse_list_query(Some("page=-1")).is_err());
    }

    /// A queued run's `Location` is on the mount the request came in on, or absent: never another
    /// mount's path.
    #[test]
    fn a_runs_location_is_on_the_requests_own_mount() {
        let session = || Some("/admin/api/v2".to_owned());
        let api = || Some("/api/ops/v2/".to_owned());
        assert_eq!(
            location_on(crate::Surface::Web, session(), api(), "r1").as_deref(),
            Some("/admin/api/v2/runs/r1")
        );
        assert_eq!(
            location_on(crate::Surface::Api, session(), api(), "r1").as_deref(),
            Some("/api/ops/v2/runs/r1")
        );
        // A headless panel's session request can't happen, and gets no fallback if it did.
        assert_eq!(location_on(crate::Surface::Web, None, api(), "r1"), None);
        // A Bearer request with no API mount, and a request with no HTTP mount at all.
        assert_eq!(location_on(crate::Surface::Api, session(), None, "r1"), None);
        assert_eq!(location_on(crate::Surface::App, session(), api(), "r1"), None);
        assert_eq!(location_on(crate::Surface::Mcp, session(), api(), "r1"), None);
    }
}
