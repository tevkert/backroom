//! One header planner serves the manifest hint and the CSV download.
use super::{
    ImportConfig, ImportFormat, ImportMode,
    mapping::{Fields, Header, Slot, takes_json},
    request,
};
use crate::{
    AdminContext, PanelRuntime,
    context::{BackroomError, BackroomResult},
    resource::ErasedResource,
    security::{can_read_field, enforce},
    wire::manifest::ImportOptions,
};
use serde_json::Value;

pub(crate) async fn options(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Option<ImportOptions> {
    let config = res.import_config()?;
    let mut modes = Vec::new();
    let mut csv_template_modes = Vec::new();
    for mode in config.modes.list() {
        if request::mode_allowed(res, ctx, mode).await.is_ok() {
            modes.push(mode);
            if plan(rt, ctx, res, config, mode).await.is_ok() {
                csv_template_modes.push(mode);
            }
        }
    }
    Some(ImportOptions {
        modes,
        csv_template_modes,
    })
}

pub(crate) async fn download(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    mode: Option<&str>,
) -> BackroomResult<(ImportMode, String)> {
    let config = request::config_of(res)?;
    let action = res.action(super::CHECK).ok_or_else(BackroomError::forbidden)?;
    if !crate::approvals::action_available(res, action.as_ref(), ctx).await {
        return Err(BackroomError::forbidden());
    }
    let mode = config
        .modes
        .list()
        .into_iter()
        .find(|m| Some(m.as_str()) == mode)
        .ok_or_else(|| BackroomError::invalid_field("mode", crate::i18n::msg!("import.mode_not_offered")))?;
    request::mode_allowed(res, ctx, mode).await?;
    let line = plan(rt, ctx, res, config, mode).await?;
    crate::audit::record(
        ctx,
        crate::audit::AuditEntry::new("import.template", crate::audit::Outcome::Ok)
            .resource(res.slug())
            .after(serde_json::json!({"mode":mode})),
    )
    .await?;
    Ok((mode, line))
}

async fn plan(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    config: &ImportConfig,
    mode: ImportMode,
) -> BackroomResult<String> {
    let unavailable = || BackroomError::invalid_field("mode", crate::i18n::msg!("import.no_template"));
    if !config.formats.has(ImportFormat::Csv) {
        return Err(unavailable());
    }
    let columns = Default::default();
    let fields = Fields::of(rt, res, ctx, config, (mode, ImportFormat::Csv), &columns, None);
    let mut names = Vec::new();
    if let Some(name) = &fields.match_on {
        let field = res.field(name).ok_or_else(unavailable)?;
        if !can_read_field(&ctx.actor, field) {
            return Err(BackroomError::forbidden());
        }
        if takes_json(&field.kind) {
            return Err(unavailable());
        }
        names.push(config.preferred(name).to_owned());
        names.push("_version".to_owned());
    }
    for f in res.fields() {
        if fields.match_on.as_ref() == Some(&f.name)
            || !can_read_field(&ctx.actor, f)
            || f.is_write_only()
            || f.server.is_some()
            || res.kernel_stamped_tenant() == Some(&f.name)
            || takes_json(&f.kind)
        {
            continue;
        }
        if !matches!(
            fields.classify(&f.name, true),
            Slot::Field { .. } | Slot::Key { writes: true }
        ) {
            continue;
        }
        let mut dest = &f.name;
        if let Some((i, r)) = config.resolvers.iter().enumerate().find(|(_, r)| r.fk == f.name)
            && fields.lookups.contains(&i)
            && crate::relations::writable::available(rt, ctx, f).await?
        {
            dest = &r.header;
        }
        names.push(config.preferred(dest).to_owned());
    }
    let header = Header::classify(&fields, &names, true)?;
    if header.columns.is_empty() {
        return Err(unavailable());
    }
    Ok(enforce::csv_line(names.into_iter().map(Value::String)))
}
