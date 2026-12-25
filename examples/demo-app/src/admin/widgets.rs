//! The dashboard's widgets, each an `async fn` with `#[backroom::widget]`. They return typed,
//! exact data (no preformatted numbers or times): the SPA, MCP, and the CLI format it.

use backroom::audit::{self, AuditQuery};
use backroom::prelude::*;
use backroom::{Approval, ApprovalStatus, Sort};

use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::models::{Article, Order, OrderStatus, Product, Supplier};

/// How many approval requests wait for a decision.
#[backroom::widget(roles("admin"), poll = "15s")]
pub async fn pending_approvals(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    let pending = Approval::query()
        .filter(Approval::status.eq(ApprovalStatus::Pending) & Approval::expires_at.gt(laravel::now().timestamp()))
        .count()
        .await?;
    Ok(ValueCard::count(pending)
        .label("Waiting for an admin")
        .tone(if pending > 0 { Tone::Warning } else { Tone::Positive }))
}

/// Revenue per day, refunds excluded.
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::placed_on, Order::total_cents, Order::status),
    ranges(Days(14), Days(30), Mtd),
    size(2, 2)
)]
pub async fn order_revenue(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    // The slowest widget with `DEMO_LATENCY`: a report over the whole orders table.
    crate::latency::pause(1200).await;
    let paid = field(Order::status).ne(OrderStatus::Refunded);
    let period = q.period().expect("a ranged widget always has a period");
    let days = q
        .data::<Order>(ctx)
        .aggregate_buckets(
            BucketOp::Sum,
            Order::total_cents,
            Order::placed_on,
            Bucketing::Daily,
            period,
            Some(paid),
        )
        .await?;
    Ok(ChartData::area()
        .buckets("Revenue", days)
        .format(Format::currency("EUR").minor_units()))
}

const OUTCOME_TONES: [(&str, Tone); 6] = [
    ("ok", Tone::Positive),
    ("pending_approval", Tone::Info),
    ("queued", Tone::Info),
    ("denied", Tone::Critical),
    ("error", Tone::Critical),
    ("expired", Tone::Neutral),
];

/// The latest audit events. People only: it reads the audit log, not a resource.
#[backroom::widget(roles("admin"), size(full, 3))]
pub async fn recent_audit_events(ctx: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    // The panel this widget runs in.
    let runtime = backroom::panel_named(ctx.panel()).await?;
    // Nine rows fill the card's three board rows.
    let query = AuditQuery::default().per_page(9);
    let events = audit::list(&runtime, ctx, query).await?.data;
    let mut table = TableData::new()
        .instant("When")
        .actor("Actor")
        .text("Event")
        .badge("Outcome", OUTCOME_TONES);
    // Data a widget writes is in the viewer's language (`ctx.locale()`); the column
    // keys stay the English ones, so a client's lookup by key doesn't change with the language.
    let empty = if ctx.locale() == "ru" {
        for (column, label) in table.columns.iter_mut().zip(["Когда", "Кто", "Событие", "Итог"]) {
            column.label = label.to_owned();
        }
        "Пока ничего не произошло."
    } else {
        "Nothing happened yet."
    };
    Ok(table
        .rows(events.iter().map(|event| {
            cells![
                event.created_at,
                ActorRef::new(event.actor_kind, &event.actor_id),
                event_words(ctx, &event.event).unwrap_or(event.event.as_str()),
                event.outcome.as_str()
            ]
        }))
        .empty_text(empty))
}

/// An audit event's key (`file.uploaded`) as words a reader of the dashboard knows, in the
/// viewer's language; `None` for a key this table has no words for, which then shows as it is.
fn event_words(ctx: &AdminContext, event: &str) -> Option<&'static str> {
    let (english, russian) = match event {
        "resource.created" => ("Created", "Создание"),
        "resource.updated" => ("Changed", "Изменение"),
        "resource.deleted" => ("Deleted", "Удаление"),
        "resource.restored" => ("Restored", "Восстановление"),
        "resource.force_deleted" => ("Deleted for good", "Удаление навсегда"),
        "resource.exported" => ("Exported", "Экспорт"),
        "action.executed" => ("Ran an action", "Запуск действия"),
        "action.requested" => ("Asked to run an action", "Запрос запуска"),
        "action.queued" => ("Queued an action", "Действие в очереди"),
        "approval.requested" => ("Asked for approval", "Запрос одобрения"),
        "approval.approved" | "approval.executed" => ("Approved", "Одобрение"),
        "approval.rejected" | "approval.denied" => ("Rejected", "Отклонение"),
        "approval.withdrawn" => ("Took a request back", "Отзыв запроса"),
        "approval.expired" => ("Request expired", "Запрос истёк"),
        "approval.stale" => ("Request went stale", "Запрос устарел"),
        "file.uploaded" => ("Uploaded a file", "Загрузка файла"),
        "file.downloaded" => ("Downloaded a file", "Скачивание файла"),
        "notification.sent" => ("Sent a notification", "Отправка уведомления"),
        "run.cancelled" => ("Cancelled a run", "Отмена запуска"),
        "token.minted" => ("Created a token", "Создание токена"),
        "token.revoked" => ("Revoked a token", "Отзыв токена"),
        "relation.attached" => ("Attached items", "Привязка"),
        "relation.detached" => ("Detached items", "Отвязка"),
        "impersonation.started" => ("Started viewing as someone", "Начало просмотра от имени"),
        "impersonation.stopped" | "impersonation.ended" => ("Stopped viewing as someone", "Конец просмотра от имени"),
        _ => return None,
    };
    Some(words(ctx, english, russian))
}

/// The system health checks, at a glance. Monitoring agents and services may read it too: it
/// reads no resource data.
#[backroom::widget(roles("admin", "ops"), unscoped, poll = "30s")]
pub async fn runtime_health(ctx: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    // Slow on purpose with `DEMO_LATENCY` (see `crate::latency`).
    crate::latency::pause(300).await;
    let mut data = KeyValueData::new();
    for check in super::health::checks().await {
        let tone = match check["status"].as_str() {
            Some("ok") => Tone::Positive,
            Some("warning") => Tone::Warning,
            _ => Tone::Critical,
        };
        let text = |key: &str| check[key].as_str().unwrap_or_default().to_owned();
        // The labels translate through the catalog; a value's unit is text the widget writes.
        let value = if ctx.locale() == "ru" {
            russian_units(&text("value"))
        } else {
            text("value")
        };
        data = data.entry(text("check"), value, Some(tone));
    }
    Ok(data)
}

/// A check's value with its unit in Russian (`5.70 ms` → `5,70 мс`, `61 s` → `61 с`).
fn russian_units(value: &str) -> String {
    // Russian writes a decimal comma: "0,09 мс", not "0.09 мс".
    let comma = |number: &str| number.replace('.', ",");
    if let Some(number) = value.strip_suffix(" ms") {
        format!("{} мс", comma(number))
    } else if let Some(number) = value.strip_suffix(" s") {
        format!("{} с", comma(number))
    } else {
        value.to_owned()
    }
}

/// The five newest orders in the board's period and statuses, inside the reader's own order scope:
/// two board rows hold the five exactly.
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::id, Order::placed_on, Order::total_cents, Order::status),
    filters("period", "status"),
    size(2, 2)
)]
pub async fn latest_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    // The board's filters narrow the read; the reader's scope still applies.
    let mut clause = None;
    if let Some((start, end)) = q.filters().period("period") {
        clause = Some(field(Order::placed_on).ge(start) & field(Order::placed_on).lt(end));
    }
    let statuses: Vec<OrderStatus> = q.filters().values_as("status")?;
    if !statuses.is_empty() {
        let only = field(Order::status).is_in(statuses);
        clause = Some(match clause {
            Some(clause) => clause & only,
            None => only,
        });
    }
    let rows = q
        .data::<Order>(ctx)
        .rows(&["placed_on", "total_cents"], clause, Sort::desc("placed_on"), 5)
        .await?;
    Ok(TableData::new()
        .record("Order", "orders")
        .date("Placed")
        .number("Total", Format::currency("EUR").minor_units())
        .rows(rows.iter().map(|row| {
            cells![
                row.key(),
                row.get(Order::placed_on),
                row.get(Order::total_cents).map(Num::from)
            ]
        }))
        .empty_text("No orders yet."))
}

/// The shop at a glance: six figures in one full-width stats card (two even rows of three),
/// cached for two minutes per caller, so it polls every two minutes despite the dashboard's 60 s.
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::placed_on, Order::total_cents, Order::status, Order::quantity),
    stats = 6,
    cache_for = "2m"
)]
pub async fn shop_pulse(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<StatsData> {
    let orders = q.data::<Order>(ctx);
    let (today, tomorrow, fortnight) = days()?;
    let today_only = || field(Order::placed_on).ge(today) & field(Order::placed_on).lt(tomorrow);
    let paid = || field(Order::status).ne(OrderStatus::Refunded);
    let euros = Format::currency("EUR").minor_units();

    let placed = orders.count(Some(today_only())).await?;
    let placed_days = orders
        .count_buckets(Order::placed_on, Bucketing::Daily, fortnight, None)
        .await?;
    let revenue = orders
        .aggregate(AggregateOp::Sum, Order::total_cents, Some(today_only() & paid()))
        .await?;
    let revenue_days = orders
        .aggregate_buckets(
            BucketOp::Sum,
            Order::total_cents,
            Order::placed_on,
            Bucketing::Daily,
            fortnight,
            Some(paid()),
        )
        .await?;
    let items = orders
        .aggregate(AggregateOp::Sum, Order::quantity, Some(today_only() & paid()))
        .await?;
    let pending = orders
        .count(Some(field(Order::status).eq(OrderStatus::Pending)))
        .await?;
    let refunded = orders
        .count(Some(field(Order::status).eq(OrderStatus::Refunded)))
        .await?;
    let basket = orders
        .aggregate(AggregateOp::Avg, Order::total_cents, Some(paid()))
        .await?;

    // Its titles are data the widget writes, so they follow the viewer's language.
    let say = |english: &'static str, russian: &'static str| words(ctx, english, russian);
    Ok(StatsData::new()
        .stat(
            say("Orders today", "Заказов сегодня"),
            ValueCard::count(placed).spark(ChartData::line().buckets(say("Orders", "Заказы"), placed_days)),
        )
        .stat(
            say("Revenue today", "Выручка сегодня"),
            ValueCard::new(revenue, euros.clone()).spark(
                ChartData::line()
                    .buckets(say("Revenue", "Выручка"), revenue_days)
                    .format(euros.clone()),
            ),
        )
        .stat(
            say("Items sold today", "Продано сегодня"),
            ValueCard::new(items, Format::count()).label(say("Refunds excluded", "Без возвратов")),
        )
        .stat(
            say("Pending", "Ждут оплаты"),
            ValueCard::count(pending)
                .label(say("Waiting for payment", "Оплата не поступила"))
                // Pending's own blue, as in every chart and badge: one status, one colour.
                .tone(if pending > 0 { Tone::Info } else { Tone::Positive }),
        )
        .stat(
            say("Refunded", "Возвраты"),
            ValueCard::count(refunded)
                .lower_is_better()
                .label(say("all time", "за всё время")),
        )
        .stat(
            say("Average basket", "Средний чек"),
            ValueCard::new(basket, euros).label(say("Refunds excluded", "Без возвратов")),
        ))
}

/// `english`, or `russian` for a Russian-speaking viewer: text a widget writes into its data.
fn words(ctx: &AdminContext, english: &'static str, russian: &'static str) -> &'static str {
    if ctx.locale() == "ru" { russian } else { english }
}

/// Today, tomorrow, and the fortnight ending today as `[start, end)`, in UTC days.
fn days() -> backroom::Result<(Date, Date, (Date, Date))> {
    let bug = |error: laravel::time::Error| BackroomError::Internal(error.to_string());
    let today = laravel::now().date();
    let tomorrow = today.tomorrow().map_err(bug)?;
    let start = today.checked_sub(13_i64.days()).map_err(bug)?;
    Ok((today, tomorrow, (start, tomorrow)))
}

/// Articles published per day over two weeks, with today's and this week's counts in the header
/// (chart header stats).
#[backroom::widget(roles("admin"), reads(Article::published_at), size(2, 2))]
pub async fn article_activity(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let articles = q.data::<Article>(ctx);
    let (_, _, fortnight) = days()?;
    let days = articles
        .count_buckets(Article::published_at, Bucketing::Daily, fortnight, None)
        .await?;
    let week = days
        .values
        .iter()
        .rev()
        .take(7)
        .flatten()
        .try_fold(Num::Int(0), |sum, day| match (sum, day) {
            (Num::Int(sum), Num::Int(day)) => Some(Num::Int(sum + day)),
            _ => None,
        });
    let today_count = days.values.last().cloned().flatten();
    Ok(ChartData::bars()
        .buckets(words(ctx, "Published", "Публикации"), days)
        .stat(words(ctx, "Today", "Сегодня"), today_count, Format::count())
        .stat(words(ctx, "This week", "За неделю"), week, Format::count()))
}

/// A slow report: with `DEMO_LATENCY` it takes 1.5 s, so per-slot loading shows without
/// DevTools. Every other card paints first. It counts through the scoped reader, so it never
/// counts orders outside the reader's own scope.
#[backroom::widget(roles("admin"), reads(Order::status))]
pub async fn slow_report(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    crate::latency::pause(1500).await;
    let open = q
        .data::<Order>(ctx)
        .count(Some(field(Order::status).eq(OrderStatus::Pending)))
        .await?;
    Ok(ValueCard::count(open).label("Orders still waiting for payment"))
}

/// The import window and who is on call: the Operations page's notes. It reads no
/// resource data, so the moderator agent may read it: the one block of that page it sees.
#[backroom::widget(roles("admin", "ops", "moderator"), unscoped)]
pub async fn operations_notes(_: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new()
        .entry("Import window", "02:00–04:00 UTC", None)
        .entry("On call", "ops", None))
}

/// The bytes a day's receipts take: one 48 KiB PDF per order (an estimate, for the report).
const RECEIPT_BYTES: i64 = 48 * 1024;

/// A bucket's whole number (counts and sums of whole columns are integers).
fn whole(value: Option<&Num>) -> i64 {
    match value {
        Some(Num::Int(value)) => *value,
        Some(Num::Decimal(text)) => text.parse().unwrap_or_default(),
        Some(Num::Float(value)) => *value as i64,
        _ => 0,
    }
}

/// The orders report. One row per day with revenue, orders, units and the receipts'
/// storage, a totals line, and a chart of its own columns above it: revenue bars, orders on a right
/// axis, and units in the picker. Viewers sort it and download it as CSV (with `Export` on orders).
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::placed_on, Order::total_cents, Order::quantity, Order::status),
    ranges(Days(30), Days(90)),
    max_rows = 90,
    size(full, 4)
)]
pub async fn orders_report(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let paid = || field(Order::status).ne(OrderStatus::Refunded);
    let period = q.period().expect("a ranged widget always has a period");
    let orders = q.data::<Order>(ctx);
    let revenue = orders
        .aggregate_buckets(
            BucketOp::Sum,
            Order::total_cents,
            Order::placed_on,
            Bucketing::Daily,
            period,
            Some(paid()),
        )
        .await?;
    let placed = orders
        .count_buckets(Order::placed_on, Bucketing::Daily, period, Some(paid()))
        .await?;
    let units = orders
        .aggregate_buckets(
            BucketOp::Sum,
            Order::quantity,
            Order::placed_on,
            Bucketing::Daily,
            period,
            Some(paid()),
        )
        .await?;
    let rows = revenue.days.iter().enumerate().map(|(index, day)| {
        let count = whole(placed.values.get(index).and_then(Option::as_ref));
        cells![
            day,
            revenue.values.get(index).cloned().flatten(),
            count,
            units.values.get(index).cloned().flatten(),
            count * RECEIPT_BYTES
        ]
    });
    let count = whole(placed.total.as_ref());
    Ok(TableData::new()
        .column_key("day", "Day", CellKind::Date)
        .column_key(
            "revenue",
            "Revenue",
            CellKind::Number {
                format: Format::currency("EUR").minor_units(),
            },
        )
        .column_key(
            "orders",
            "Orders",
            CellKind::Number {
                format: Format::number(),
            },
        )
        .column_key(
            "units",
            "Units",
            // Exact, as the orders beside them: a total row that read "2.4K" next to "1,181"
            // would mix two precisions in one line.
            CellKind::Number {
                format: Format::number(),
            },
        )
        .column_key(
            "receipts",
            "Receipts",
            CellKind::Number {
                format: Format::bytes(),
            },
        )
        .rows(rows)
        .totals(cells![
            Value::Null,
            revenue.total,
            count,
            units.total,
            count * RECEIPT_BYTES
        ])
        .chart(
            TablePlot::bars("day", "revenue")
                .right_y("orders")
                .picker(["revenue", "units"]),
        )
        .sortable()
        .export_csv()
        .empty_text("No orders in this period."))
}

/// The build behind this panel, with its configuration as a code entry (copyable).
#[backroom::widget(roles("admin"), size(full, 2))]
pub async fn build_info(_: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new()
        .entry("Version", env!("CARGO_PKG_VERSION"), None)
        .entry("Profile", if cfg!(debug_assertions) { "debug" } else { "release" }, None)
        .code(
            "Configuration",
            "[panel]\nid = \"demo\"\nroles = [\"admin\"]\nlocale = \"en\"\n\n[dashboard]\ncolumns = 4\npoll = \"60s\"\n",
        ))
}

/// The statuses in the order a shop reads them.
const STATUSES: [(OrderStatus, &str, &str); 4] = [
    (OrderStatus::Pending, "Pending", "Ожидает"),
    (OrderStatus::Paid, "Paid", "Оплачен"),
    (OrderStatus::Shipped, "Shipped", "Отправлен"),
    (OrderStatus::Refunded, "Refunded", "Возврат"),
];

/// A status's colour: the tone its badge wears in the orders list, so every chart agrees.
const fn status_tone(status: OrderStatus) -> Tone {
    match status {
        OrderStatus::Pending => Tone::Info,
        OrderStatus::Paid => Tone::Positive,
        OrderStatus::Shipped => Tone::Neutral,
        OrderStatus::Refunded => Tone::Critical,
    }
}

/// Above the orders list (synced): how many orders the list shows and their revenue,
/// refunds excluded. A filter, a view, a search or the trash toggle changes both.
#[backroom::widget(roles("admin", "ops"), reads(Order::total_cents, Order::status), stats = 2)]
pub async fn listed_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<StatsData> {
    let listed = q.data::<Order>(ctx).within_list();
    let count = listed.count(None).await?;
    let revenue = listed
        .aggregate(
            AggregateOp::Sum,
            Order::total_cents,
            Some(field(Order::status).ne(OrderStatus::Refunded)),
        )
        .await?;
    let say = |english: &'static str, russian: &'static str| words(ctx, english, russian);
    Ok(StatsData::new()
        .stat(say("Listed orders", "Заказов в списке"), ValueCard::count(count))
        .stat(
            say("Their revenue", "Их выручка"),
            ValueCard::new(revenue, Format::currency("EUR").minor_units())
                .label(say("Refunds excluded", "Без возвратов")),
        ))
}

/// Above the orders list (synced): the listed orders by status.
#[backroom::widget(roles("admin", "ops"), reads(Order::status), size(2, 2))]
pub async fn listed_statuses(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let listed = q.data::<Order>(ctx).within_list();
    let mut labels = Vec::new();
    let mut counts = Vec::new();
    for (status, english, russian) in STATUSES {
        labels.push(words(ctx, english, russian));
        counts.push(Num::from(listed.count(Some(field(Order::status).eq(status))).await?));
    }
    Ok(ChartData::bars()
        .categories(labels)
        .series(words(ctx, "Orders", "Заказы"), counts))
}

// Drawn by the demo extension's element as one stacked strip; its built-in card (a bar
// chart) shows until the module loads. The doc comment below is the agents' description, so it
// never names the element.
/// Every order by status, on the dashboard, the operations page and the order workbench.
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::status),
    element = "demo-status-strip",
    size(2, 1)
)]
pub async fn order_status_strip(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let orders = q.data::<Order>(ctx);
    let mut labels = Vec::new();
    let mut counts = Vec::new();
    for (status, english, russian) in STATUSES {
        labels.push(words(ctx, english, russian));
        counts.push(Num::from(orders.count(Some(field(Order::status).eq(status))).await?));
    }
    Ok(ChartData::bars()
        .categories(labels)
        .series(words(ctx, "Orders", "Заказы"), counts))
}

/// Whether `ctx` may change orders: read-only callers never see the status chart below.
async fn order_writers(ctx: &AdminContext) -> backroom::Result<bool> {
    Ok(!ctx.actor.is_read_only())
}

/// Orders a day by status, stacked, with the day's total as a line. Every
/// status starts visible, refunds too, so the stack adds up to the line.
#[backroom::widget(
    roles("admin", "ops"),
    reads(Order::placed_on, Order::status),
    ranges(Days(14), Days(30)),
    can_view = order_writers,
    size(2, 2)
)]
pub async fn status_days(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let period = q.period().expect("a ranged widget always has a period");
    let orders = q.data::<Order>(ctx);
    let mut chart = ChartData::bars().stacked();
    // Each `buckets` call sets the header total to that status's; the header shows them all.
    let mut all = 0_i64;
    for (status, english, russian) in STATUSES {
        let days = orders
            .count_buckets(
                Order::placed_on,
                Bucketing::Daily,
                period,
                Some(field(Order::status).eq(status)),
            )
            .await?;
        if let Some(Num::Int(count)) = &days.total {
            all += count;
        }
        chart = chart.buckets(words(ctx, english, russian), days);
        if let Some(series) = chart.series.last_mut() {
            series.tone = Some(status_tone(status));
        }
    }
    Ok(chart.total(Num::Int(all)).show_total_line())
}

/// Gift-wrapped orders in the period, against the period before, in the viewer's language.
#[backroom::widget(
    roles("admin", "ops"),
    localized,
    reads(Order::placed_on, Order::gift),
    ranges(Days(7), Days(30), Mtd),
    default_range(Days(30))
)]
pub async fn gift_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let orders = q.data::<Order>(ctx);
    let gifts = |(start, end): (Date, Date)| {
        field(Order::gift).eq(true) & field(Order::placed_on).ge(start) & field(Order::placed_on).lt(end)
    };
    let period = q.period().expect("a ranged widget always has a period");
    let now = orders.count(Some(gifts(period))).await?;
    let before = match q.previous_period() {
        Some(previous) => Some(Num::from(orders.count(Some(gifts(previous))).await?)),
        None => None,
    };
    let compare = q.range().map(|range| range.compare_label_for(ctx)).unwrap_or_default();
    Ok(ValueCard::count(now)
        .label(ctx.t("Gift-wrapped orders"))
        .compare_with(before, compare))
}

/// The dashboard's supplier filter offers the shop's suppliers, by name (a provider).
pub async fn supplier_choices(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    let suppliers = Supplier::query()
        .filter(Supplier::archived_at.is_null())
        .order_by(Supplier::name)
        .limit(200)
        .get()
        .await?;
    Ok(suppliers
        .into_iter()
        .map(|supplier| Choice::new(supplier.id.to_string(), supplier.name))
        .collect())
}

// Reads the dashboard's supplier filter.
/// The products of the suppliers the board's filter picks (every product without a pick).
#[backroom::widget(roles("admin", "ops"), localized, reads(Product::supplier_id), filters("supplier"))]
pub async fn supplier_products(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let picked: Vec<i64> = q
        .filters()
        .values("supplier")
        .iter()
        .filter_map(|id| id.parse().ok())
        .collect();
    let filter = (!picked.is_empty()).then(|| field(Product::supplier_id).is_in(picked));
    let products = q.data::<Product>(ctx).count(filter).await?;
    Ok(ValueCard::count(products).label(ctx.t("Products from these suppliers")))
}

/// Every product's price against its stock, one series per supplier, each point labelled with the
/// product's name. A chart has at most eight series, so past eight suppliers the seven with the
/// most products keep theirs and the rest share "Other".
#[backroom::widget(
    roles("admin", "ops"),
    title = "Price and stock",
    reads(Product::name, Product::price, Product::stock, Product::supplier_id),
    max_rows = 200,
    size(2, 2)
)]
pub async fn price_stock(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let rows = q
        .data::<Product>(ctx)
        .rows(
            &["name", "price", "stock", "supplier_id"],
            None,
            Sort::asc("price"),
            200,
        )
        .await?;
    let mut groups: Vec<(Option<i64>, Vec<ScatterPoint>)> = Vec::new();
    for row in &rows {
        let (Some(price), Some(stock)) = (row.get(Product::price), row.get(Product::stock)) else {
            continue;
        };
        let point = ScatterPoint::new(price, stock).label(row.get(Product::name).unwrap_or_default());
        let supplier = row.get(Product::supplier_id).flatten();
        match groups.iter_mut().find(|(id, _)| *id == supplier) {
            Some((_, points)) => points.push(point),
            None => groups.push((supplier, vec![point])),
        }
    }
    // The biggest suppliers get their own series; a stable sort keeps ties in price order.
    groups.sort_by_key(|group| std::cmp::Reverse(group.1.len()));
    let ids: Vec<i64> = groups.iter().filter_map(|(id, _)| *id).collect();
    let names: std::collections::HashMap<i64, String> = Supplier::query()
        .filter(Supplier::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|supplier| (supplier.id, supplier.name))
        .collect();
    let mut chart = ChartData::scatter()
        .x_format(Format::currency("EUR"))
        .x_label(words(ctx, "Price", "Цена"))
        .y_label(words(ctx, "In stock", "На складе"));
    let own = if groups.len() > 8 { 7 } else { 8 };
    let mut rest = Vec::new();
    for (index, (supplier, points)) in groups.into_iter().enumerate() {
        match supplier.and_then(|id| names.get(&id).cloned()) {
            Some(name) if index < own => chart = chart.with_series(Series::points(name, points)),
            _ => rest.extend(points),
        }
    }
    // A chart has at least one series: with no products, one empty one.
    if !rest.is_empty() || chart.series.is_empty() {
        let label = if rest.is_empty() {
            words(ctx, "Products", "Товары")
        } else {
            words(ctx, "Other", "Другие")
        };
        chart = chart.with_series(Series::points(label, rest));
    }
    Ok(chart)
}
