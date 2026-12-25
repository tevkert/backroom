//! Moving one row of a reorderable list: the static gate, the locked partition, the plan, and
//! the per-row writes through the update kernel.

use std::sync::Mutex;

use super::write::{LockedWrite, RowFailure};
use super::*;
use crate::relations::sql::KeyKind;
use crate::reorder::{Place, REORDER_MAX, Reorder, Reordered, STEP};
use crate::schema::FieldType;
use crate::security::FilterValue;

/// The audit event of every write a move makes, and of its denied rows.
pub(crate) const EVENT: &str = "resource.reordered";

/// Whether `ctx`'s actor may reorder `res` at all: the resource declares an order, the actor
/// may update and list it, reads and writes the position, and reads the
/// partition column. One answer for the REST route, MCP, `Acting` and the manifest.
pub async fn may_reorder(res: &dyn ErasedResource, ctx: &AdminContext) -> bool {
    let Some(reorder) = res.reorder() else {
        return false;
    };
    // A view-as session that may not write is refused the move itself, so it gets no handle.
    if !res.store().capabilities().update || crate::impersonation::gate(ctx, crate::impersonation::Gate::Write).is_err()
    {
        return false;
    }
    let Some(position) = res.field(&reorder.column) else {
        return false;
    };
    let fields_ok = crate::security::can_read_field(&ctx.actor, position)
        && crate::security::can_write_field_on(&ctx.actor, position, crate::schema::WriteOp::Update)
        && reorder.within.as_deref().is_none_or(|within| {
            res.field(within)
                .is_some_and(|field| crate::security::can_read_field(&ctx.actor, field))
        });
    fields_ok && authorize(res, ctx, Op::Update).await.is_ok() && authorize(res, ctx, Op::List).await.is_ok()
}

/// Moves the row `id` of `slug` to `place` in its partition (the rows that share its `within`
/// value and tenant), writing as few positions as it can. Every written row passes the whole
/// update path (policy, write gates, `before_save`, rules, `validate`, `after_update`, tenancy,
/// the final checks) and leaves a `resource.reordered` audit row; any refusal rolls the move
/// back. `expected` is the moved row's version, checked unless the row is already in place.
///
/// # Errors
///
/// `404` when the resource isn't reorderable or the row isn't one the actor may list and update;
/// `403` when the actor may not reorder; `422` for a neighbour outside the list or a list too
/// long; `409` for a stale version, a row that moved partition, no room, or a renumbered row
/// that refused its write; any error of the moved row's own write.
pub async fn reorder(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    place: Place,
    expected: Option<&str>,
) -> BackroomResult<Reordered> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let (Some(reorder), Some(store)) = (res.reorder(), res.atomic_store()) else {
        return Err(BackroomError::NotFound);
    };
    write::refuse_nested_write()?;
    let move_ = Move {
        rt,
        ctx,
        res,
        store,
        slug,
        reorder,
        expected,
        denied: Mutex::default(),
    };
    let denied = AuditEntry::new(EVENT, Outcome::Denied)
        .resource(slug)
        .record(id)
        .subject(id);
    // Nothing is charged until the move is planned under its lock: then the write and every row
    // it renumbers, before any is written. A move that changes nothing costs nothing.
    let cost = crate::guardrails::Ask {
        write: true,
        ..crate::guardrails::Ask::default()
    };
    let charge = crate::guardrails::admit(rt, ctx, cost).await?;
    let result = charge.run(Box::pin(write::kernel_write(move_.run(id, &place)))).await;
    charge.finish().await;
    // A per-row write's refusal leaves that row's own denied entry, written now that its
    // transaction rolled back; any other refusal is the move's own.
    let rows = move_
        .denied
        .lock()
        .map(|mut cell| std::mem::take(&mut *cell))
        .unwrap_or_default();
    match result {
        Err(Failure::Row(error)) => {
            for entry in rows {
                crate::audit::record_denied(ctx, entry).await;
            }
            Err(error)
        }
        Err(Failure::Move(error)) => write::audited(ctx, denied, async { Err(error) }).await,
        Ok(reordered) => Ok(reordered),
    }
}

/// Why a move failed: before any row write, or in one (whose denied row is already collected).
enum Failure {
    Move(BackroomError),
    Row(BackroomError),
}

impl From<BackroomError> for Failure {
    fn from(error: BackroomError) -> Self {
        Self::Move(error)
    }
}

struct Move<'a> {
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    res: &'a dyn ErasedResource,
    store: &'a dyn crate::resource::AtomicStore,
    slug: &'a str,
    reorder: &'a Reorder,
    expected: Option<&'a str>,
    denied: Mutex<Vec<AuditEntry>>,
}

/// One row of the locked partition: its key as routes name it, its typed key, its position.
struct Slot {
    key: String,
    typed: String,
    position: i64,
}

impl Move<'_> {
    /// The gate, then the attempts: one root transaction each, `Busy` retried; inside an
    /// application transaction, a single attempt.
    async fn run(&self, id: &str, place: &Place) -> Result<Reordered, Failure> {
        if !may_reorder(self.res, self.ctx).await {
            return Err(Failure::Move(BackroomError::Forbidden(self.ctx.read_only_refusal(
                msg!("refusal.reorder", plural = crate::i18n::app(self.res.plural_label())),
            ))));
        }
        let kind = KeyKind::of(self.res);
        let typed_id = crate::tenancy::typed_key(kind, &Value::String(id.to_owned())).ok_or(BackroomError::NotFound)?;
        let neighbour = match place {
            Place::After(Some(key)) | Place::Before(Some(key)) => Some(
                crate::tenancy::typed_key(kind, &Value::String(key.clone())).ok_or_else(|| self.neighbour(place))?,
            ),
            Place::After(None) | Place::Before(None) => None,
        };
        let mut busy_left: u32 = 3;
        loop {
            let nested = std::sync::atomic::AtomicBool::new(false);
            let failure: Mutex<Option<Failure>> = Mutex::default();
            if let Ok(mut cell) = self.denied.lock() {
                cell.clear();
            }
            let attempt = match write_point_result!(BeforeLock) {
                Err(error) => Err(error.into_laravel()),
                Ok(()) => {
                    db::transaction(async |tx: &mut Transaction<'_>| {
                        let inside = tx.level() > 1;
                        nested.store(inside, std::sync::atomic::Ordering::SeqCst);
                        if !inside {
                            write::read_committed(tx).await?;
                        }
                        let sqlite = tx.driver() == db::Driver::Sqlite;
                        match Box::pin(self.attempt(&typed_id, neighbour.as_deref(), place, sqlite)).await {
                            Ok(reordered) => Ok(reordered),
                            Err(failure_) => {
                                let error = match &failure_ {
                                    Failure::Move(error) | Failure::Row(error) => error.clone(),
                                };
                                if let Ok(mut cell) = failure.lock() {
                                    *cell = Some(failure_);
                                }
                                Err(error.into_laravel())
                            }
                        }
                    })
                    .await
                }
            };
            let result = match attempt {
                Ok(reordered) => {
                    may_last();
                    Ok(reordered)
                }
                Err(error) => Err(failure
                    .lock()
                    .ok()
                    .and_then(|mut cell| cell.take())
                    .unwrap_or_else(|| Failure::Move(BackroomError::from_laravel(error)))),
            };
            if nested.load(std::sync::atomic::Ordering::SeqCst) {
                break result;
            }
            match result {
                Err(Failure::Move(BackroomError::Busy) | Failure::Row(BackroomError::Busy)) if busy_left > 1 => {
                    busy_left -= 1;
                }
                other => break other,
            }
        }
    }

    /// One attempt, inside its transaction.
    async fn attempt(
        &self,
        typed_id: &str,
        neighbour: Option<&str>,
        place: &Place,
        sqlite: bool,
    ) -> Result<Reordered, Failure> {
        let (ctx, res, store) = (self.ctx, self.res, self.store);
        let kind = KeyKind::of(res);
        let route = |typed: &str| typed.get(2..).unwrap_or_default().to_owned();
        let id = route(typed_id);
        // SQLite's write lock first, before any read, so two moves never both read and then both
        // wait to write. The other databases lock the partition's rows in key order below.
        if sqlite {
            store.lock_row(ctx, &id).await?;
        }
        let update = authorize(res, ctx, Op::Update).await?;
        let list = authorize(res, ctx, Op::List).await?;
        let movable = FilterExpr::and_opt(list.clone(), update.clone());
        let moved = store
            .get(ctx, id.clone(), movable.clone())
            .await?
            .ok_or(BackroomError::NotFound)?;
        write_point!(AfterRead);
        let partition = partition(self.rt, res, self.reorder, &moved)?;
        // The partition's rows the actor lists, locked in key order before any position is read.
        let query = ListQuery {
            filter: partition.clone(),
            ..ListQuery::default()
        };
        let keys = store.list_keys(ctx, query, list.clone(), REORDER_MAX + 1).await?;
        if keys.len() as u64 > REORDER_MAX {
            return Err(Failure::Move(BackroomError::Validation {
                message: msg!("reorder.too_large"),
                fields: std::collections::BTreeMap::new(),
            }));
        }
        let scoped = FilterExpr::and_opt(list.clone(), partition.clone());
        #[cfg(feature = "testing")]
        crate::testing::relation_step(crate::testing::RelationStep::PartitionLock(keys.clone()));
        let rows = store.get_many(ctx, &keys, scoped, true).await?;
        write_point!(PartitionLocked);
        let column = self.reorder.column.as_str();
        let mut order: Vec<(usize, Slot)> = Vec::with_capacity(rows.len());
        for (index, row) in rows.into_iter().enumerate() {
            let Some(row) = row else { continue };
            let key = record_id(res, &row);
            let typed = crate::tenancy::typed_key(kind, &Value::String(key.clone())).unwrap_or_default();
            let position = row
                .get(column)
                .and_then(|value| match value {
                    Value::Number(number) => number.as_i64(),
                    Value::String(text) => text.parse().ok(),
                    _ => None,
                })
                .ok_or_else(|| {
                    BackroomError::Internal(format!(
                        "`{}.{column}` holds a row without an integer position",
                        res.slug()
                    ))
                })?;
            order.push((index, Slot { key, typed, position }));
        }
        order.sort_by_key(|(index, slot)| (slot.position, *index));
        let order: Vec<Slot> = order.into_iter().map(|(_, slot)| slot).collect();
        // The moved row left the partition or the scope between the reads.
        let current = order
            .iter()
            .position(|slot| slot.typed == typed_id)
            .ok_or(BackroomError::RecordChanged)?;
        let others: Vec<&Slot> = order.iter().filter(|slot| slot.typed != typed_id).collect();
        let at = match (place, neighbour) {
            (Place::After(None), _) => 0,
            (Place::Before(None), _) => others.len(),
            (Place::After(Some(_)) | Place::Before(Some(_)), Some(neighbour)) => {
                let found = others
                    .iter()
                    .position(|slot| slot.typed == neighbour)
                    .ok_or_else(|| self.neighbour(place))?;
                if matches!(place, Place::After(_)) {
                    found + 1
                } else {
                    found
                }
            }
            (_, None) => return Err(Failure::Move(self.neighbour(place))),
        };
        // Already there: nothing is written, nothing audited, no version checked. The version
        // is the row's as it stands under the lock (`moved` may predate it), and, as a move's
        // reply, only for an actor who may open the row.
        if at == current {
            let position = order[current].position;
            let unreadable = |error: &BackroomError| error.is_forbidden() || matches!(error, BackroomError::NotFound);
            let row = match authorize(res, ctx, Op::Get).await {
                Ok(scope) => match store.read_locked(ctx, &id, scope).await {
                    Ok(row) => row,
                    Err(error) if unreadable(&error) => None,
                    Err(error) => return Err(error.into()),
                },
                Err(error) if unreadable(&error) => None,
                Err(error) => return Err(error.into()),
            };
            return Ok(Reordered {
                id: id.clone(),
                version: match row {
                    Some(row) => Some(visible_version(self.rt, ctx, res, &row).await?),
                    None => None,
                },
                position,
                moved: false,
                renumbered: 0,
            });
        }
        let range = res
            .field(column)
            .and_then(|field| field.int_range)
            .unwrap_or((i64::from(i32::MIN), i64::from(i32::MAX)));
        let prev = at.checked_sub(1).map(|before| others[before].position);
        let next = others.get(at).map(|slot| slot.position);
        let plan: Vec<(Option<String>, i64)> = match crate::positions::between(prev, next, STEP, range) {
            Some(position) => vec![(None, position)],
            None => {
                // Which rows the actor may write, so the respacing walks around the others.
                let candidates: Vec<String> = others.iter().map(|slot| slot.key.clone()).collect();
                let writable = FilterExpr::and_opt(movable.clone(), partition.clone());
                let updatable = store.get_many(ctx, &candidates, writable, false).await?;
                let rows: Vec<(String, i64, bool)> = others
                    .iter()
                    .zip(&updatable)
                    .map(|(slot, row)| (slot.key.clone(), slot.position, row.is_some()))
                    .collect();
                crate::positions::spread(&rows, at, STEP, range)
                    .ok_or_else(|| Failure::Move(BackroomError::Conflict(msg!("reorder.no_room"))))?
            }
        };
        // The moved row first, then the renumbered ones.
        let mut plan = plan;
        plan.sort_by_key(|(key, _)| key.is_some());
        // The caller's guardrails pay for the move and every row it renumbers, all of it admitted
        // before any is written.
        crate::guardrails::meter("reorder".to_owned(), 1, plan.len() as u64)
            .await
            .map_err(Failure::Move)?;
        let mut reply = None;
        let mut position = 0;
        let mut renumbered = 0_u32;
        for (key, target) in plan {
            let mut body = Row::new();
            body.insert(column.to_owned(), Value::from(target));
            match key {
                None => {
                    position = target;
                    reply = self
                        .write(&id, self.expected, body)
                        .await
                        .map_err(|failure| self.collect(failure))?;
                }
                Some(key) => {
                    self.write(&key, None, body).await.map_err(|failure| {
                        let failure = self.collect(failure);
                        match failure {
                            Failure::Row(error) | Failure::Move(error) if matches!(error, BackroomError::Busy) => {
                                Failure::Row(BackroomError::Busy)
                            }
                            _ => Failure::Row(BackroomError::Conflict(msg!("reorder.blocked"))),
                        }
                    })?;
                    renumbered += 1;
                }
            }
        }
        Ok(Reordered {
            id,
            version: match reply {
                Some(row) => Some(visible_version(self.rt, ctx, res, &row).await?),
                None => None,
            },
            position,
            moved: true,
            renumbered,
        })
    }

    /// One row's position, written by the update kernel as a nested attempt of this move.
    async fn write(&self, key: &str, expected: Option<&str>, body: Row) -> Result<Option<Value>, RowFailure> {
        let write = LockedWrite {
            rt: self.rt,
            ctx: self.ctx,
            res: self.res,
            store: self.store,
            slug: self.slug,
            target: Some((key, expected)),
            guard: None,
            dry: None,
            reached: None,
            child_denied: Mutex::default(),
            event: Some(EVENT),
            key: None,
            claim: None,
        };
        Box::pin(write.run_reorder(body)).await
    }

    /// A row write's failure: its denied row kept for after the rollback, its error the move's.
    fn collect(&self, failure: RowFailure) -> Failure {
        if let Some(entry) = failure.denied
            && let Ok(mut cell) = self.denied.lock()
        {
            cell.push(*entry);
        }
        Failure::Row(failure.error)
    }

    /// The `422` for a neighbour outside the list: one message, whatever the reason, and never
    /// the key.
    fn neighbour(&self, place: &Place) -> BackroomError {
        let field = match place {
            Place::After(_) => "after",
            Place::Before(_) => "before",
        };
        BackroomError::Validation {
            message: msg!("reorder.neighbour"),
            fields: std::iter::once((field.to_owned(), vec![msg!("reorder.neighbour")])).collect(),
        }
    }
}

/// The rows a row is ordered among: its `within` value (or `NULL`), and on a
/// tenant-bound resource its tenant, so an exempt actor still moves it among its own
/// tenant's rows.
fn partition(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    reorder: &Reorder,
    moved: &Value,
) -> BackroomResult<Option<FilterExpr>> {
    let mut parts = Vec::new();
    let declared = res.declared_tenancy();
    let mut columns: Vec<&str> = reorder.within.iter().map(String::as_str).collect();
    if let Some(tenant) = declared.column()
        && !columns.contains(&tenant)
    {
        columns.push(tenant);
    }
    for column in columns {
        let value = moved.get(column).unwrap_or(&Value::Null);
        parts.push(match operand(rt, res, column, value)? {
            None => FilterExpr::IsNull {
                col: column.to_owned(),
                is_null: true,
            },
            Some(val) => FilterExpr::Eq {
                col: column.to_owned(),
                val,
            },
        });
    }
    // An unscoped list is one partition.
    Ok(match parts.len() {
        0 => None,
        1 => Some(parts.remove(0)),
        _ => Some(FilterExpr::And(parts)),
    })
}

/// A stored partition value as an operand of its column (`None` for `NULL`).
fn operand(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    column: &str,
    value: &Value,
) -> BackroomResult<Option<FilterValue>> {
    let unknown = || {
        BackroomError::Internal(format!(
            "`{}.{column}` holds a value the reorder partition can't compare",
            res.slug()
        ))
    };
    // A belongs-to column holds its target's key, so it compares as that key's column.
    let kind = match res.field(column).map(|field| &field.kind) {
        Some(FieldType::Relation(relation)) => rt
            .resource(&relation.target_resource)
            .and_then(|target| target.field(target.id_field()).map(|key| key.kind.clone())),
        kind => kind.cloned(),
    };
    Ok(Some(match (kind.as_ref(), value) {
        (_, Value::Null) => return Ok(None),
        (_, Value::Bool(flag)) => FilterValue::Bool(*flag),
        (_, Value::Number(number)) => FilterValue::Int(number.as_i64().ok_or_else(unknown)?),
        (Some(FieldType::Uuid), Value::String(text)) => FilterValue::Uuid(text.parse().map_err(|_| unknown())?),
        (Some(FieldType::Integer), Value::String(text)) => FilterValue::Int(text.parse().map_err(|_| unknown())?),
        (_, Value::String(text)) => FilterValue::Str(text.clone()),
        _ => return Err(unknown()),
    }))
}

/// The position a new row of `res` gets when neither its body nor the kernel gave one: past the
/// largest position among the rows of its partition the actor may list (so no hidden row's
/// position shows through), `STEP` when there is none or the actor lists nothing; `max + 1` when
/// `max + STEP` leaves the column's range, and `422 reorder.full` when that does too.
pub(super) async fn appended(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    reorder: &Reorder,
    effective: &Row,
) -> BackroomResult<Value> {
    let column = reorder.column.as_str();
    let range = res
        .field(column)
        .and_then(|field| field.int_range)
        .unwrap_or((i64::from(i32::MIN), i64::from(i32::MAX)));
    let largest = match authorize(res, ctx, Op::List).await {
        Ok(list) => {
            // A partition value the store can't compare fails the write's own checks later.
            match partition(rt, res, reorder, &Value::Object(effective.clone())) {
                Ok(partition) => {
                    let filter = FilterExpr::and_opt(list, partition);
                    let max = res
                        .store()
                        .aggregate(ctx, crate::resource::AggregateOp::Max, column.to_owned(), filter)
                        .await?;
                    max.and_then(|value| match value {
                        Value::Number(number) => number.as_i64(),
                        Value::String(text) => text.parse().ok(),
                        _ => None,
                    })
                }
                Err(_) => None,
            }
        }
        Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => None,
        Err(error) => return Err(error),
    };
    let position = match largest {
        None => Some(STEP),
        Some(max) => max
            .checked_add(STEP)
            .filter(|next| *next <= range.1)
            .or_else(|| max.checked_add(1).filter(|next| *next <= range.1)),
    };
    let position = position
        .filter(|position| *position >= range.0)
        .ok_or_else(|| BackroomError::Validation {
            message: msg!("reorder.full"),
            fields: std::iter::once((column.to_owned(), vec![msg!("reorder.full")])).collect(),
        })?;
    Ok(Value::from(position))
}
