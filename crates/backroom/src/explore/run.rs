//! One Explore request, from the resource lookup to the computed card: the gate's steps in
//! order (each refusal reveals only what the steps before it admitted), the cost controls, and
//! the computation under a timeout the database enforces where it can.

use std::future::Future;
use std::time::Duration;

use laravel::db::{AssertSqlSafe, Driver, Transaction};

use crate::PanelRuntime;
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::data::{ItemKind, ItemOutcome, ItemResult, WidgetData};
use crate::i18n::msg;
use crate::metric::{MetricDef, MetricKind, Synced, Window};
use crate::resource::{AggregateOp, ErasedResource};
use crate::security::{Op, enforce};

use super::gate::{self, Slot};
use super::spec::{Dimension, ExploreSpec};

/// What a surface asks: the spec (its syntax already checked), the list's parameters, and the
/// list's syntax error, answered only after the gate.
#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) spec: ExploreSpec,
    pub(crate) list: enforce::ListRequest,
    pub(crate) malformed: Option<BackroomError>,
    /// The result is downloaded as CSV: an export, gated like one.
    pub(crate) export: bool,
}

/// A refusal or failure, with the seconds a `429` asks the caller to wait.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) error: BackroomError,
    pub(crate) retry_after: Option<u64>,
}

impl From<BackroomError> for Failure {
    fn from(error: BackroomError) -> Self {
        Self {
            error,
            retry_after: None,
        }
    }
}

/// The time past the budget after which the request ends whatever the database does.
const BACKSTOP: Duration = Duration::from_secs(1);

/// Answers `ask` on resource `slug` for `ctx`.
pub(crate) async fn run(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, ask: Ask) -> Result<ItemResult, Failure> {
    // 1. The resource, and the list behind it.
    let res = enforce::resource(rt, slug)?.as_ref();
    match enforce::authorize(res, ctx, Op::List).await {
        Ok(_) => {}
        Err(error) if error.is_forbidden() => return Err(BackroomError::NotFound.into()),
        Err(error) => return Err(error.into()),
    }
    // 2. Explore for this actor.
    if !gate::enabled(rt, res, &ctx.actor) {
        return Err(gate::disabled(res).into());
    }
    // 3. Every named field, in request order, each refused alike.
    let spec = ask.spec;
    let mut named: Vec<(&str, Slot)> = Vec::new();
    if let Some(field) = spec.measure.field() {
        named.push((field, Slot::Measure(spec.measure.op())));
    }
    for item in &spec.by {
        let slot = match item {
            Dimension::Field(_) => Slot::By,
            Dimension::Date { .. } => Slot::Date,
        };
        named.push((item.field(), slot));
    }
    if let Some(over) = spec.over.as_deref() {
        named.push((over, Slot::Over));
    }
    for (name, slot) in named {
        if gate::eligible(res, &ctx.actor, name, slot).is_none() {
            return Err(gate::refused(name).into());
        }
    }
    // 4. The shape.
    let def = super::compile::compile(ctx, res, &spec)?;
    // 5. The list's own refusals, exactly as the list gives them.
    if let Some(error) = ask.malformed {
        return Err(error.into());
    }
    // One read of the clock for the list and the window.
    let today = crate::metric::today(rt);
    let synced = Synced::of(rt, res, ctx, ask.list, today).await?;
    // A download is an export: a chart's table only, never while viewing as someone, and only
    // for an actor who may export the resource. Refused before anything is charged.
    if ask.export {
        if def.kind == MetricKind::Value {
            return Err(crate::widget::export_unavailable().into());
        }
        crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
        enforce::authorize(res, ctx, Op::Export).await?;
    }
    // 6. Concurrency, before anything is charged. Under view-as the admin viewing pays.
    let payer = ctx.impersonator().unwrap_or(&ctx.actor);
    let busy = || Failure {
        error: BackroomError::RateLimited,
        retry_after: Some(1),
    };
    let explore = rt.explore();
    let _panel = std::sync::Arc::clone(&explore.concurrent)
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let key = format!("{}:{}", payer.kind.as_str(), payer.id);
    let _actor = explore
        .actors
        .get(&key, super::slots(payer.is_human()))
        .try_acquire_owned()
        .map_err(|_| busy())?;
    // 7. The hourly quota.
    let limit = limit(rt, res, payer);
    // A charge that couldn't get a connection in time is as busy as a full panel.
    let charged = match super::quota::charge(rt, payer, &super::quota::EXPLORE, limit, res.aggregates().budget()).await
    {
        Err(BackroomError::RateLimited) => return Err(busy()),
        charged => charged?,
    };
    if let Err(retry_after) = charged {
        return Err(Failure {
            error: BackroomError::QuotaExceeded,
            retry_after: Some(retry_after),
        });
    }
    #[cfg(feature = "testing")]
    crate::testing::explore_paused().await;
    // 8. The computation, under the resource's timeout.
    let range = def.default_range;
    let window = Window::of(range, today);
    let budget = res.aggregates().budget();
    let data = execute(res, budget, || {
        crate::metric::compute_in(res, &synced.ctx, &def, &window, None, Some(&synced.membership))
    })
    .await
    .map_err(|error| match error {
        BackroomError::TooSlow(_) => BackroomError::TooSlow(msg!("explore.too_slow")),
        other => other,
    })?;
    Ok(envelope(res, &def, &window, unstacked(&def, data), ctx.timezone_name()))
}

/// The hourly limit `payer` explores `res` under: the panel's, or the resource's when tighter.
fn limit(rt: &PanelRuntime, res: &dyn ErasedResource, payer: &Actor) -> u32 {
    let panel = rt.explore().settings.hourly(payer.is_human());
    res.aggregates().per_hour.map_or(panel, |own| own.min(panel))
}

/// Averages and distinct counts don't add up, so their split trend isn't stacked.
fn unstacked(def: &MetricDef, data: WidgetData) -> WidgetData {
    match data {
        WidgetData::Chart(mut chart)
            if def.kind == MetricKind::Trend
                && def.split.is_some()
                && matches!(def.op, AggregateOp::Avg | AggregateOp::CountDistinct) =>
        {
            chart.stacked = false;
            WidgetData::Chart(chart)
        }
        other => other,
    }
}

/// The card: an item of the resource, not one of its metrics, with the asked range and no range
/// picker of its own (the range belongs to the request).
fn envelope(
    res: &dyn ErasedResource,
    def: &MetricDef,
    window: &Window,
    data: WidgetData,
    timezone: &str,
) -> ItemResult {
    ItemResult {
        id: format!("aggregate:{}", res.slug()),
        kind: ItemKind::Metric,
        title: def.label.clone(),
        resource: Some(res.slug().to_owned()),
        metric: None,
        tab: None,
        range: window.range,
        ranges: Vec::new(),
        period: window
            .current
            .and_then(|period| crate::data::ItemPeriod::of(period, timezone)),
        computed_at: crate::data::now(),
        cached: false,
        outcome: ItemOutcome::Data(data),
        actors: None,
        records: None,
        localized: false,
    }
}

/// `work` under `limit`; past it, the work is dropped (on SQLite, dropping a query interrupts
/// it) and the request is too slow.
async fn deadline<T>(limit: Duration, work: impl Future<Output = BackroomResult<T>>) -> BackroomResult<T> {
    match tokio::time::timeout(limit, work).await {
        Ok(result) => result,
        Err(_) => {
            #[cfg(feature = "testing")]
            crate::testing::count_explore_backstop();
            Err(BackroomError::TooSlow(msg!("explore.too_slow")))
        }
    }
}

/// `work` under `budget`: the database's own statement timeout on PostgreSQL and MySQL (and
/// MariaDB), set in a read transaction that always rolls back, behind a backstop deadline; a
/// deadline alone on SQLite and on other stores.
async fn execute<'w, F, Fut>(res: &dyn ErasedResource, budget: Duration, work: F) -> BackroomResult<WidgetData>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = BackroomResult<WidgetData>> + 'w,
{
    let Some(name) = res.store().db_connection() else {
        return deadline(budget, work()).await;
    };
    let connection = match name {
        Some(name) => laravel::db::connection(name),
        None => laravel::db::default_connection(),
    }
    .map_err(BackroomError::from_laravel)?;
    if connection.driver() == Driver::Sqlite {
        return deadline(budget, work()).await;
    }
    let mut tx = connection.begin().await.map_err(BackroomError::from_laravel)?;
    let session = match (tx.driver(), tx.level() > 1) {
        (Driver::Postgres, _) => Session::Postgres,
        // Inside an application's transaction a failed restore couldn't discard the connection,
        // so MySQL and MariaDB set nothing there: the deadline alone ends the request.
        (Driver::MySql | Driver::MariaDb, true) => Session::Nested,
        (Driver::MariaDb, false) => Session::MariaDb,
        (_, false) => Session::MySql,
        (_, true) => Session::Nested,
    };
    #[cfg(feature = "testing")]
    let skip = crate::testing::skips_server_timeout();
    #[cfg(not(feature = "testing"))]
    let skip = false;
    let saved = if skip || session == Session::Nested {
        Ok(Saved::Nothing)
    } else {
        setup(&mut tx, session, budget).await
    };
    let saved = match saved {
        Ok(saved) => saved,
        Err(error) => {
            let _ = tx.rollback().await;
            return Err(BackroomError::from_laravel(error));
        }
    };
    let limit = if session == Session::Nested {
        budget
    } else {
        budget + BACKSTOP
    };
    let read = tx.scope(async move |_| work().await.map_err(BackroomError::into_laravel));
    let result = match tokio::time::timeout(limit, read).await {
        Ok(result) => result.map_err(BackroomError::from_laravel),
        Err(_) => {
            #[cfg(feature = "testing")]
            crate::testing::count_explore_backstop();
            // The database didn't end the statement, so it may still be running: a root
            // transaction is dropped uncommitted, which closes the connection rather than pooling
            // it busy or with the setting. Inside an application's transaction the connection
            // isn't ours to close: the canceled statement leaves that transaction unusable, so the
            // application must roll it back, and its connection is discarded then.
            if session != Session::Nested {
                drop(tx);
                return Err(BackroomError::TooSlow(msg!("explore.too_slow")));
            }
            Err(BackroomError::TooSlow(msg!("explore.too_slow")))
        }
    };
    match restore(&mut tx, &saved).await {
        // A read never commits: a rollback also undoes PostgreSQL's `SET LOCAL`, where releasing a
        // savepoint would leak it into the enclosing transaction.
        Ok(()) => {
            if let Err(error) = tx.rollback().await {
                tracing::warn!(error = %error, "backroom: an Explore read transaction didn't roll back");
            }
        }
        // The setting may still be on the connection: dropping the uncommitted root transaction
        // closes the connection instead of returning it to the pool.
        Err(error) => {
            tracing::warn!(error = %error, "backroom: an Explore read couldn't restore its session timeout");
            drop(tx);
        }
    }
    result
}

/// How the statement timeout is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    Postgres,
    MySql,
    MariaDb,
    Nested,
}

/// The session value to put back afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Saved {
    Nothing,
    MySql(String),
    MariaDb(String),
}

/// The statements that set and restore the timeout, as SQL built from integers and from the
/// server's own numeric setting (checked to be one), so no input reaches them.
mod statements {
    use std::time::Duration;

    pub(super) fn milliseconds(budget: Duration) -> u64 {
        u64::try_from(budget.as_millis()).unwrap_or(u64::MAX).max(1)
    }

    pub(super) fn postgres(budget: Duration) -> String {
        format!("SET LOCAL statement_timeout = {}", milliseconds(budget))
    }

    pub(super) fn mysql(budget: Duration) -> String {
        format!("SET SESSION max_execution_time = {}", milliseconds(budget))
    }

    pub(super) fn mariadb(budget: Duration) -> String {
        let ms = milliseconds(budget);
        format!("SET SESSION max_statement_time = {}.{:03}", ms / 1000, ms % 1000)
    }

    /// A saved setting, when it is a plain non-negative number.
    pub(super) fn numeric(value: &str) -> Option<&str> {
        let value = value.trim();
        let mut parts = value.splitn(2, '.');
        let whole = parts.next()?;
        let fraction = parts.next().unwrap_or("0");
        (!whole.is_empty()
            && whole.len() <= 20
            && fraction.len() <= 6
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && fraction.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(value)
    }

    pub(super) fn restore_mysql(saved: &str) -> String {
        format!("SET SESSION max_execution_time = {saved}")
    }

    pub(super) fn restore_mariadb(saved: &str) -> String {
        format!("SET SESSION max_statement_time = {saved}")
    }
}

/// Whether a failed read of MySQL's setting means the server is MariaDB (reached as
/// `mysql://`): MySQL's "unknown system variable" (`1193`).
const fn is_mariadb(mysql_errno: Option<u16>) -> bool {
    matches!(mysql_errno, Some(1193))
}

fn mysql_errno(error: &laravel::Error) -> Option<u16> {
    error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error)
        .and_then(|server| server.mysql_errno)
}

async fn read_setting(tx: &mut Transaction<'_>, variable: &str) -> laravel::Result<String> {
    let sql = format!("SELECT CAST(@@SESSION.{variable} AS CHAR)");
    let value = tx
        .query(AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    statements::numeric(&value)
        .map(str::to_owned)
        .ok_or_else(|| laravel::Error::msg(format!("unexpected {variable} `{value}`")))
}

/// Sets the timeout and returns what to restore.
async fn setup(tx: &mut Transaction<'_>, session: Session, budget: Duration) -> laravel::Result<Saved> {
    match session {
        Session::Nested => Ok(Saved::Nothing),
        Session::Postgres => {
            tx.query(AssertSqlSafe(statements::postgres(budget)))
                .unprepared()
                .await?;
            Ok(Saved::Nothing)
        }
        Session::MariaDb => mariadb(tx, budget).await,
        Session::MySql => match read_setting(tx, "max_execution_time").await {
            Ok(saved) => {
                tx.query(AssertSqlSafe(statements::mysql(budget))).unprepared().await?;
                Ok(Saved::MySql(saved))
            }
            Err(error) if is_mariadb(mysql_errno(&error)) => mariadb(tx, budget).await,
            Err(error) => Err(error),
        },
    }
}

async fn mariadb(tx: &mut Transaction<'_>, budget: Duration) -> laravel::Result<Saved> {
    let saved = read_setting(tx, "max_statement_time").await?;
    tx.query(AssertSqlSafe(statements::mariadb(budget)))
        .unprepared()
        .await?;
    Ok(Saved::MariaDb(saved))
}

/// Puts the session setting back.
async fn restore(tx: &mut Transaction<'_>, saved: &Saved) -> laravel::Result<()> {
    #[cfg(feature = "testing")]
    if *saved != Saved::Nothing && crate::testing::fails_explore_restore() {
        return Err(laravel::Error::msg("the test failed the restore"));
    }
    let sql = match saved {
        Saved::Nothing => return Ok(()),
        Saved::MySql(value) => statements::restore_mysql(value),
        Saved::MariaDb(value) => statements::restore_mariadb(value),
    };
    tx.query(AssertSqlSafe(sql)).unprepared().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::statements::{milliseconds, mysql, numeric, postgres, restore_mariadb, restore_mysql};
    use super::*;

    #[test]
    fn the_session_statements_are_built_from_numbers() {
        let budget = Duration::from_millis(300);
        assert_eq!(postgres(budget), "SET LOCAL statement_timeout = 300");
        assert_eq!(mysql(budget), "SET SESSION max_execution_time = 300");
        assert_eq!(statements::mariadb(budget), "SET SESSION max_statement_time = 0.300");
        assert_eq!(
            statements::mariadb(Duration::from_secs(20)),
            "SET SESSION max_statement_time = 20.000"
        );
        assert_eq!(milliseconds(Duration::ZERO), 1);
        assert_eq!(numeric("0"), Some("0"));
        assert_eq!(numeric("10.500000"), Some("10.500000"));
        assert_eq!(numeric(" 7 "), Some("7"));
        for bad in ["", "-1", "1e3", "0; DROP TABLE x", "1.2.3", "abc"] {
            assert_eq!(numeric(bad), None, "{bad}");
        }
        assert_eq!(restore_mysql("0"), "SET SESSION max_execution_time = 0");
        assert_eq!(restore_mariadb("0.000000"), "SET SESSION max_statement_time = 0.000000");
    }

    #[test]
    fn an_unknown_variable_at_the_read_means_mariadb() {
        assert!(is_mariadb(Some(1193)));
        for errno in [None, Some(1064), Some(3024), Some(1969)] {
            assert!(!is_mariadb(errno), "{errno:?}");
        }
        assert_eq!(mysql_errno(&laravel::Error::msg("not a database error")), None);
    }
}
