//! Resolve file operands against the same eligible set as the write kernel.
//! Keep the input separate from the key until the row's operation is known.
use super::{
    evidence::malformed,
    mapping::Fields,
    rows::{self, Failed, Found, Plan, Ready},
};
use crate::{
    AdminContext,
    context::{BackroomError, BackroomResult},
    relations::writable,
    resource::{Keyset, ListQuery, Row, Sort},
    schema::{FieldDef, FieldType, WriteOp},
    security::{FilterExpr, FilterValue, can_read_field},
    wire::imports::{ImportErrorCode, ImportRowError},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

type Outcome = Result<Value, ImportErrorCode>;
#[derive(Default)]
pub(super) struct Resolution {
    // Declaration index, read authority, effective controller and the eligible key or error.
    results: BTreeMap<usize, (bool, Value, Outcome)>,
    inherited: Row,
}

impl Resolution {
    pub fn digest(&self, file: &str, row: u64, codec: bool) -> BackroomResult<[u8; 16]> {
        let hash = Sha256::digest(serde_json::to_vec(&(file, row, codec, &self.results))?);
        Ok(hash[..16].try_into().expect("fixed digest length"))
    }

    pub fn apply<'a>(
        &self,
        fields: &Fields<'_>,
        ready: &'a Ready,
        plan: &Plan,
        overlay: Option<&Row>,
    ) -> Result<Cow<'a, Ready>, Box<Failed>> {
        if self.results.is_empty() {
            return Ok(Cow::Borrowed(ready));
        }
        let op = match plan {
            Plan::Create if overlay.is_none() => WriteOp::Create,
            Plan::Failed(_) => return Ok(Cow::Borrowed(ready)),
            _ => WriteOp::Update,
        };
        let mut row = ready.clone();
        for (&i, (_, _, result)) in &self.results {
            let r = &fields.config.resolvers[i];
            if !fields.writes_on(&r.fk, op) {
                continue;
            }
            if let Some(parent) = fields.field(&r.fk).and_then(writable::parent)
                && let Some(controller) = self.inherited.get(parent)
            {
                if let Some(before) = overlay
                    && before.get(parent) != Some(controller)
                {
                    return Err(Box::new(failure(ready, &r.header, ImportErrorCode::RecordChanged)));
                }
                row.inherited.insert(parent.to_owned(), controller.clone());
            }
            match result {
                Ok(key) => {
                    row.data.insert(r.fk.clone(), key.clone());
                }
                Err(code) => return Err(Box::new(failure(ready, &r.header, *code))),
            }
        }
        Ok(Cow::Owned(row))
    }
}

fn failure(row: &Ready, field: &str, code: ImportErrorCode) -> Failed {
    let message = match code {
        ImportErrorCode::Ambiguous => crate::i18n::msg!("import.ambiguous").to_string(),
        ImportErrorCode::RecordChanged => BackroomError::RecordChanged.to_string(),
        _ => BackroomError::NotFound.to_string(),
    };
    Failed {
        error: ImportRowError {
            row: row.row,
            line: row.line,
            field: Some(field.to_owned()),
            code,
            message,
        },
        codec: false,
        echo: row.echo.clone(),
    }
}

pub(super) fn changed(fields: &Fields<'_>, row: &Ready) -> Option<Failed> {
    row.operands
        .iter()
        .find(|(_, v)| !v.is_null())
        .map(|(&i, _)| failure(row, &fields.config.resolvers[i].header, ImportErrorCode::RecordChanged))
}

/// Driver padding is significant only for a fixed-width column. Ask the same
/// connection that reads the target, with bound catalog operands.
async fn padded(table: &str, field: &FieldDef) -> BackroomResult<bool> {
    use laravel::db::Driver;
    if !matches!(field.kind, FieldType::String | FieldType::Text | FieldType::Enum(_)) {
        return Ok(false);
    }
    let db = laravel::db::default_connection()?;
    let table = table.split_once(':').ok_or_else(malformed)?.1;
    let kind = match db.driver() {
        Driver::Postgres => {
            let quoted = table
                .split('.')
                .map(|part| format!(r#""{}""#, part.replace('"', r#""""#)))
                .collect::<Vec<_>>()
                .join(".");
            db.query(
                "SELECT t.typname::text FROM pg_attribute a JOIN pg_type t ON t.oid=a.atttypid \
                      WHERE a.attrelid=to_regclass($1) AND a.attname::text=$2 AND NOT a.attisdropped",
            )
            .bind(quoted)
            .bind(field.name.clone())
            .scalar::<String>()
            .await?
        }
        Driver::MySql | Driver::MariaDb => {
            let (schema, name) = table.split_once('.').unwrap_or(("", table));
            db.query(
                "SELECT CAST(DATA_TYPE AS CHAR) FROM information_schema.columns \
                      WHERE TABLE_SCHEMA=COALESCE(NULLIF(?, ''),DATABASE()) AND TABLE_NAME=? AND COLUMN_NAME=?",
            )
            .bind(schema.to_owned())
            .bind(name.to_owned())
            .bind(field.name.clone())
            .scalar::<String>()
            .await?
        }
        _ => return Ok(false),
    }
    .ok_or_else(|| BackroomError::Internal("Missing import lookup column metadata".to_owned()))?;
    Ok(matches!(kind.as_str(), "bpchar" | "char"))
}

fn canonical(field: &FieldDef, value: &Value, fixed: bool) -> Option<(String, FilterValue)> {
    let mut operand = writable::operand(field, value)?;
    let text = match &mut operand {
        FilterValue::Int(v) => v.to_string(),
        FilterValue::Uuid(v) => v.to_string(),
        FilterValue::Str(v) => {
            if fixed {
                v.truncate(v.trim_end_matches(' ').len());
            }
            v.clone()
        }
        _ => return None,
    };
    Some((text, operand))
}

async fn candidates(
    ctx: &AdminContext,
    set: &writable::WriteSet,
    field: &FieldDef,
    fixed: bool,
    operands: &BTreeMap<String, FilterValue>,
) -> BackroomResult<HashMap<String, Outcome>> {
    let target = set.target.as_ref();
    let mut result = HashMap::new();
    let values: Vec<_> = operands.iter().collect();
    for group in values.chunks(100) {
        let mut query = ListQuery {
            page: 1,
            per_page: 256,
            sort: Some(Sort::asc(target.id_field())),
            filter: Some(FilterExpr::In {
                col: field.name.clone(),
                vals: group.iter().map(|(_, v)| (*v).clone()).collect(),
            }),
            ..Default::default()
        };
        loop {
            let rows = writable::list_in(
                &ctx.with_trashed(set.mode),
                target,
                query.clone(),
                set.scope.clone(),
                &set.terms,
            )
            .await?;
            for row in &rows {
                let Some((text, _)) = row.get(&field.name).and_then(|v| canonical(field, v, fixed)) else {
                    continue;
                };
                if !operands.contains_key(&text) {
                    continue;
                }
                let key = row
                    .get(target.id_field())
                    .filter(|v| !v.is_null())
                    .ok_or_else(malformed)?;
                let matched = result.entry(text).or_insert_with(|| Ok(key.clone()));
                if matches!(matched, Ok(first) if first != key) {
                    *matched = Err(ImportErrorCode::Ambiguous);
                }
            }
            if rows.len() < query.per_page as usize || group.iter().all(|(s, _)| matches!(result.get(*s), Some(Err(_))))
            {
                break;
            }
            let last = rows
                .last()
                .and_then(|r| r.get(target.id_field()))
                .ok_or_else(malformed)?;
            let bound = Keyset::listed(None, last.clone());
            if query.after.as_ref() == Some(&bound) {
                return Err(malformed());
            }
            query.after = Some(bound);
        }
    }
    Ok(result)
}

pub(super) type Batch = HashMap<u64, Resolution>;

pub(super) async fn batch(
    ctx: &AdminContext,
    fields: &Fields<'_>,
    pending: &[&Ready],
    found: &HashMap<String, Found>,
) -> BackroomResult<Batch> {
    let mut out = Batch::new();
    let rt = fields.rt;
    for (i, r) in fields.config.resolvers.iter().enumerate() {
        let relevant: Vec<_> = pending
            .iter()
            .filter_map(|row| row.operands.get(&i).map(|v| (*row, v)))
            .collect();
        if relevant.is_empty() {
            continue;
        }
        let source = fields.field(&r.fk).ok_or_else(malformed)?;
        let target = r.target(rt, fields.res).ok_or_else(malformed)?;
        let lookup = fields.lookup_field(i).ok_or_else(malformed)?;
        let parent = writable::parent(source);
        let readable = can_read_field(&ctx.actor, source)
            && parent.is_none_or(|p| fields.field(p).is_some_and(|f| can_read_field(&ctx.actor, f)))
            && writable::readable_options(ctx, target, &r.lookup);
        let fixed = if readable {
            *fields.padding[i]
                .get_or_try_init(|| async {
                    padded(&target.store().table_identity().ok_or_else(malformed)?, lookup).await
                })
                .await?
        } else {
            false
        };
        let mut stored = Vec::new();
        if parent.is_some() && readable {
            for (row, _) in &relevant {
                stored.push(match rows::plan(fields.res, fields, found, row) {
                    Plan::Update { stored, .. } => stored,
                    _ => Value::Null,
                });
            }
            crate::tenancy::LinkGuard::new(rt, ctx, fields.res)
                .hide(ctx, &mut stored)
                .await?;
        }
        let mut groups = BTreeMap::<String, Vec<(u64, String, FilterValue)>>::new();
        for (at, (row, operand)) in relevant.iter().enumerate() {
            let answer = out.entry(row.row).or_default();
            if operand.is_null() {
                answer.results.insert(i, (true, Value::Null, Ok(Value::Null)));
                continue;
            }
            let mut controller = Value::Null;
            if let Some(name) = parent
                && readable
            {
                let op = if stored[at].is_null() {
                    WriteOp::Create
                } else {
                    WriteOp::Update
                };
                if let Some(value) = row.data.get(name).filter(|_| fields.writes_on(name, op)) {
                    controller = value.clone();
                } else if let Some(value) = stored[at].get(name) {
                    controller = value.clone();
                    answer.inherited.insert(name.to_owned(), controller.clone());
                }
            }
            answer
                .results
                .insert(i, (false, controller.clone(), Err(ImportErrorCode::NotFound)));
            if readable && let Some((key, value)) = canonical(lookup, operand, fixed) {
                groups
                    .entry(controller.to_string())
                    .or_default()
                    .push((row.row, key, value));
            }
        }
        for (raw, group) in groups {
            let controller: Value = serde_json::from_str(&raw)?;
            let Some(set) = writable::write_set(rt, ctx, source, Some(&controller)).await? else {
                continue;
            };
            let values = group.iter().map(|(_, key, v)| (key.clone(), v.clone())).collect();
            let matches = candidates(ctx, &set, lookup, fixed, &values).await?;
            for (row, key, _) in group {
                let hit = matches.get(&key).cloned().unwrap_or(Err(ImportErrorCode::NotFound));
                out.entry(row)
                    .or_default()
                    .results
                    .insert(i, (true, controller.clone(), hit));
            }
        }
    }
    Ok(out)
}
