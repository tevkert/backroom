//! The actor's projection of a resource's field schemas: one field's
//! read schema with its `x-admin` hints and write schemas, and a record's, as the manifest's
//! `resources[].fields` and a page section's inline `fields` publish them. There is no second
//! projection.

use crate::wire::manifest::{FieldSchema, FilterOperator};
use serde_json::Value;

use crate::PanelRuntime;
use crate::context::AdminContext;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, WriteOp};
use crate::security::enforce;
use crate::security::{can_write_field, can_write_field_on};

/// `field`'s schema as `ctx`'s actor sees it: the read schema, `x-admin` with the name, the
/// required, writable, write-only, sortable and link hints, the create and update schemas when
/// they differ, and the relation keys.
pub(crate) fn field_entry(
    runtime: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    layout: &crate::fields::layout::FormLayout,
    field: &FieldDef,
    availability: &crate::relations::Availability,
) -> FieldSchema {
    let resolved = crate::fields::when::resolved(ctx, res.fields(), field);
    let field = resolved.as_ref();
    let mut schema = super::projected_schema(res.fields(), field, None);
    let base = serde_json::to_value(&schema).unwrap();
    let hints = &mut schema.admin;
    hints.project(&field.name);
    hints.tab(layout.tab_of(field).map(str::to_owned));
    hints.publish_flags();
    hints.required = field.publishes_required();
    hints.writable = can_write_field(&ctx.actor, field);
    hints.write_only(field.is_write_only().then_some(true));
    hints.sortable(enforce::can_sort(res, &ctx.actor, &field.name).then_some(true));
    hints.link(
        res.field_links()
            .iter()
            .any(|link| link.field() == field.name)
            .then_some(true),
    );
    for op in [WriteOp::Create, WriteOp::Update] {
        let can = can_write_field_on(&ctx.actor, field, op);
        let write = can
            .then(|| crate::schema::field_schema_for(res.fields(), field, Some(op)))
            .filter(|write| *write != base)
            .map(|write| {
                let Value::Object(mut object) = write else {
                    unreachable!("write schema object")
                };
                object.remove("x-admin");
                object
            });
        hints.publish_write(op, can, write);
    }
    crate::relations::manifest_keys(runtime, res, &ctx.actor, field, availability, hints);
    if hints.filterable == Some(true) && crate::security::can_read_field(&ctx.actor, field) {
        hints.filter_operators(Some(
            enforce::field_filter_operators(field)
                .iter()
                .map(|name| FilterOperator::from_name(name))
                .collect(),
        ));
    }
    schema
}

/// The schemas of `res`'s fields `ctx`'s actor sees, in order ([`field_entry`] each), with the
/// many fields' write keys.
pub(crate) async fn record_fields(
    runtime: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    availability: &crate::relations::Availability,
) -> Vec<FieldSchema> {
    let visible = enforce::visible_fields_with(res, ctx, availability).await;
    let layout = res.layout();
    let mut fields: Vec<FieldSchema> = visible
        .iter()
        .copied()
        .map(|field| field_entry(runtime, ctx, res, &layout, field, availability))
        .collect();
    crate::relations::manifest_write_keys(runtime, ctx, res, &mut fields).await;
    crate::relations::writable::publish(runtime, ctx, res, &mut fields).await;
    enforce::publish_inline(runtime, ctx, res, &mut fields).await;
    fields
}
