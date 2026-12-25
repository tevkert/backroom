//! `uploads_create` and `{slug}_file`.

use super::*;

/// `uploads_create { resource, field, file: { name, mimeType?, data } }` (mutating), listed when
/// the actor can upload to some file field or some action's file input.
pub(crate) fn uploads_create_tool(rt: &PanelRuntime) -> BackroomResult<ToolSpec> {
    let limit = rt.files().uploads.mcp_inline;
    // The HTTP hint only where the panel has a Bearer API.
    let larger = match rt.api_path() {
        Some(api) => format!("; larger files go through `POST {api}/uploads` with the same token."),
        None => ".".to_owned(),
    };
    Ok(tool(
        "uploads_create".into(),
        format!(
            "Upload a file for a file field and get a single-use token; send `{{ \"upload\": token }}` as \
             that field in a create or update. For an action's file input, `field` is `@action.input` (as the \
             action's input schema names it) and the token goes in that input. `data` is standard base64 of at \
             most {limit} bytes{larger}"
        ),
        &json!({ "type": "object", "properties": {
            "resource": { "type": "string", "description": "The resource's slug." },
            "field": { "type": "string", "description": "The file field, or `@action.input` for an action's file input." },
            "file": { "type": "object", "properties": {
                "name": { "type": "string" },
                "mimeType": { "type": "string", "description": "Your claim; the server classifies the bytes itself." },
                "data": { "type": "string", "description": "Standard base64." }
            }, "required": ["name", "data"], "additionalProperties": false }
        }, "required": ["resource", "field", "file"], "additionalProperties": false }),
        annotations_for(SideEffect::Mutating),
    )?
    .with_title("Upload a file"))
}

/// `uploads_create`: authorizes as `POST /uploads`, refuses data above
/// `mcp_inline` from its length alone, takes an admission before decoding, then streams the
/// decoded bytes into `files::ingest`.
///
/// In-process (`probe_transaction`) it refuses inside an open transaction before any
/// storage work, as `Acting::upload` does: a rollback would orphan the stored object.
pub(crate) async fn call_upload(
    rt: &PanelRuntime,
    admin: &AdminContext,
    args: JsonObject,
    probe_transaction: bool,
) -> BackroomResult<ToolOutput> {
    super::call::check_builtin("uploads_create", &args)?;
    let resource = text_arg(&args, "resource")?;
    let field = text_arg(&args, "field")?;
    let target = crate::files::authorize(rt, admin, &resource, &field).await?;
    let file = args
        .get("file")
        .and_then(Value::as_object)
        .ok_or_else(|| BackroomError::invalid_field("file", "Give `{ name, data }`."))?;
    if let Some(key) = file
        .keys()
        .find(|key| !matches!(key.as_str(), "name" | "mimeType" | "data"))
    {
        return Err(BackroomError::invalid_field("file", format!("Unknown member `{key}`.")));
    }
    let name = file
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| BackroomError::invalid_field("file", "Give the file's `name`."))?;
    let data = file
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| BackroomError::invalid_field("file", "Give the file's `data` (standard base64)."))?;
    let size = crate::files::decoded_len(data)
        .ok_or_else(|| BackroomError::invalid_field("file", "The file's data must be standard base64."))?;
    let limit = rt.files().uploads.mcp_inline;
    if size > limit {
        let route = rt.api_path().map(|api| format!("{api}/uploads"));
        return Ok(ToolOutput::error(crate::files::too_large(
            size,
            limit,
            true,
            route.as_deref(),
            &admin.trace_id,
        )));
    }
    if probe_transaction {
        // In-process only (MCP keeps its order: a bad tail is found while decoding): `422` before
        // the transaction refusal.
        if !crate::files::canonical_tail(data) {
            return Err(BackroomError::invalid_field(
                "file",
                "The file's data must be standard base64.",
            ));
        }
        crate::files::refuse_inside_transaction().await?;
    }
    let admission = crate::files::admit(rt, &admin.actor)?;
    let bytes = crate::files::decoded(data.to_owned(), limit);
    let receipt = crate::files::ingest(rt, admin, admission, &target, name, bytes).await?;
    Ok(serde_json::to_value(receipt)?.into())
}

/// `{slug}_file { id, field, trashed? }` (read-only), listed when the actor can read some file
/// field of `res` and may `Get` its records. The HTTP route is named only where the
/// panel has a Bearer API (`bearer_api`).
pub(crate) async fn file_tool(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    admin: &AdminContext,
    limit: u64,
    bearer_api: bool,
) -> BackroomResult<Option<ToolSpec>> {
    let readable: Vec<&str> = res
        .fields()
        .iter()
        .filter(|field| {
            matches!(field.kind, crate::schema::FieldType::File(_))
                && crate::security::can_read_field(&admin.actor, field)
        })
        .map(|field| field.name.as_str())
        .collect();
    if readable.is_empty() || enforce::authorize(res, admin, Op::Get).await.is_err() {
        return Ok(None);
    }
    let slug = res.slug();
    let larger = if bearer_api {
        "larger files answer `too_large` with the HTTP route (and, over MCP, a `download_url` valid for 5 minutes)"
    } else {
        "larger files answer `too_large` with a `download_url` valid for 5 minutes"
    };
    Ok(Some(
        tool(
            registered(rt, slug, ToolOp::File)?,
            format!(
                "Read one file of one of {}: images come back as image content, other files as an embedded \
                 resource, up to {limit} bytes; {larger}.",
                res.plural_label()
            ),
            &json!({ "type": "object", "properties": {
                "id": key_schema(),
                "field": { "type": "string", "enum": readable },
                "trashed": { "type": "string", "enum": ["with"], "description": "Find the record in trash too." }
            }, "required": ["id", "field"], "additionalProperties": false }),
            read_only(),
        )?
        .with_title(format!("{} file", res.label())),
    ))
}

/// A path segment, percent-encoded (everything but unreserved characters).
pub(crate) fn segment(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// `{slug}_file`: `files::locate` (the route's refusals, the same `404`), then the metadata
/// before any byte.
pub(crate) async fn call_file(
    rt: &PanelRuntime,
    admin: &AdminContext,
    slug: &str,
    args: JsonObject,
) -> BackroomResult<ToolOutput> {
    use crate::files::serve::{self, Holder, Inline};

    super::ToolOp::File.check_arguments(&args)?;
    let id = id(&args)?;
    let field = text_arg(&args, "field")?;
    let trashed = match optional_text(&args, "trashed")?.as_deref() {
        None => crate::context::Trashed::Without,
        Some(value) => crate::http::api::parse_trashed(value, true).map_err(|_| BackroomError::NotFound)?,
    };
    let located = serve::locate(rt, admin, Holder::Record { slug, id: &id }, &field, trashed).await?;
    let limit = rt.files().uploads.mcp_inline;
    match serve::read_inline(&located, limit).await? {
        Inline::TooLarge { size, exact } => {
            let route = rt
                .api_path()
                .map(|api| crate::link::api_record_file_path(&api, slug, &id, &field));
            let mut answer = crate::files::too_large(size, limit, exact, route.as_deref(), &admin.trace_id);
            // An MCP token also gets a short-lived download URL.
            crate::oauth::grants::attach(admin, &located, slug, &id, &field, trashed, &mut answer).await?;
            Ok(ToolOutput::error(answer))
        }
        Inline::Bytes(bytes, size) => {
            let bytes = bytes.to_vec();
            let block = if located.inline(false) {
                ToolContent::Image {
                    bytes,
                    mime_type: located.content_type(false).to_string(),
                }
            } else {
                let uri = format!(
                    "backroom://files/{}/{}/{}",
                    segment(slug),
                    segment(&id),
                    segment(&field)
                );
                ToolContent::File { bytes, uri }
            };
            Ok(ToolOutput {
                content: vec![block],
                ..ToolOutput::from(located.read_value(size))
            })
        }
    }
}
