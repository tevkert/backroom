# Widgets & Metrics

`backroom` supports two complementary analytics layers:
1. **Inline resource metrics** (`ModelResource::metrics()`) — cards shown above a resource list (and optionally on the dashboard via `.on_dashboard()`).
2. **Custom dashboard widgets** (`#[backroom::widget(...)]`) — typed async functions returning `ValueCard`, `ChartData`, `TableData`, `ProgressCard`, `StatsData`, or `KeyValueData`.

Both are fetched asynchronously by the SPA (never blocking the initial HTML shell).

## Inline Resource Metrics

```rust
fn metrics() -> Metrics<Self> {
    metrics![
        Metric::sum("Pending Total", Order::total_cents)
            .filter(field(Order::status).eq(OrderStatus::Pending)),
        Metric::count("Refunded Orders")
            .filter(field(Order::status).eq(OrderStatus::Refunded)),
        Metric::trend("Daily Orders", Order::created_at)
            .daily()
            .ranges([Range::Days(30)])
            .cache_for(std::time::Duration::from_secs(300))
            .on_dashboard(),
    ]
}
```

- Operations: `Metric::count`, `Metric::sum`, `Metric::avg`, `Metric::min`, `Metric::max`, `Metric::count_distinct`, `Metric::trend`, `Metric::partition`.
- `.sync_list()` makes a resource strip metric dynamically reflect the list's active filters and search.
- `.cache_for(Duration)` caches board metric results in the app's default cache store (`5s` to `24h`).

## Metrics in a resource file

Metrics go in the same file:

```rust
fn metrics() -> Metrics<Self> {
    metrics![
        Metric::count("Awaiting review").filter(field(Article::status).eq(ArticleStatus::InReview)).on_dashboard(),
        Metric::trend("Published", Article::published_at).daily().ranges([Range::Days(30), Range::Days(90)]),
    ]
}
```

They show as cards above the list (and on the dashboard with `.on_dashboard()`), count only rows the viewer may list, and stay hidden from anyone who can't read every column they use. Agents read them with the MCP `metrics` tool; the CLI has `backroom metrics articles`. The dashboard also opens with a governance row: requests waiting for you, agent actions and refusals in the last 24 hours, and active tokens.

A value metric's `sum` over no rows is `0`; over rows that have no value in its column (as far as the store can tell: `ModelStore` reads the sum and the row count in one query, a custom store's empty sum is `0`), and an empty `avg`, `min`, or `max`, it has no value and shows as "—". Trend buckets always plot a sum, `0` when a day has no values.

Metrics draw every common chart form:

```rust
metrics![
    // One series per enum or bool value ("Empty" too for a nullable column): stacked bars.
    Metric::trend("Orders by status", Order::placed_on).weekly().split_by(Order::status).ranges([Range::Days(90)]),
    // The previous period as a dashed line, with its total and the change.
    Metric::trend("Daily revenue", Order::placed_on).sum_of(Order::total_cents).compare_previous(),
    // Shares per value: a donut with 6 slices or fewer, none negative; horizontal bars otherwise.
    Metric::partition("Status mix", Order::status).over(Order::placed_on).top(5),
    // A sparkline beside the value, and progress towards a target.
    Metric::count("Orders placed").over(Order::placed_on).ranges([Range::Days(30)]).spark(),
    Metric::count("Refunds this month").over(Order::placed_on).ranges([Range::Mtd])
        .filter(field(Order::status).eq(OrderStatus::Refunded)).target(10).lower_is_better(),
]
```

`.line()`, `.area()`, `.bars()`, `.stacked_bars()`, and `.horizontal()` pick a form, `.format(Format::percent())` overrides the inferred format, `.span(2)` / `.rows(3)` size the card, and `.poll(secs(30))` refreshes it. Combinations that can't work (an average or distinct-count partition drawn as shares or cut at `.top(n)`, a min sparkline, a split with a comparison) are boot errors naming the metric, as is any metric over a write-only or `redact()` column. As `.horizontal()` bars without `top`, an average or distinct-count partition of an enum or boolean shows every value (an empty one blank for an average), with no "Other"; an average has no total, and a distinct count's total is the window's own. A split or partition makes one query per value (at most 8 and 24).

Numbers are exact on every surface: big integers and decimals travel as JSON strings, sums of integer and decimal columns stay exact (one too large to show exactly is an error, never a rounded float), and only averages, float sums and the change in percent are rounded.

**Header summaries.** A trend's header shows its total ("Total €57,924.40"); an average trend's shows its average ("Avg 2.1"), so the header, the table's footer, CSV, the CLI and MCP all name it "Avg". `.summary(..)` picks one to four figures instead:

```rust
Metric::trend("Daily revenue", Order::placed_on)
    .sum_of(Order::total_cents)
    .summary((ChartSummary::total(), ChartSummary::avg(), ChartSummary::max()))
```

`ChartSummary::total()` is the period's total (a sum, a count, or a distinct count over the whole period). `avg()`, `median()`, `min()`, `max()` and `p(95)` (any percentile from `0.01` to `99.99`, with at most two decimal places: `p(99.5)` reads "p99.5") read the buckets, one value per hour, day, week or month: `max()` is the busiest day, not the largest order. They leave out buckets that aren't over yet (the running hour, today, this week or month), the hours still ahead of a day, and the part week or month a range starts inside, unless none of the others has a value; `.include_partial()` takes the running ones in (never those ahead). A percentile interpolates between the two nearest buckets (the R-7 rule spreadsheets use) and is exact where it lands on one. Each takes `.label("Peak day")`, `.tone(Tone::Positive)` and `.format(..)`; an average or percentile of whole counts shows one decimal. On an average trend, `avg()` is the trend's own average, weighted by its rows (as its header shows without summaries), and `total()` is a boot error, as are summaries on a value metric or a partition, a split drawn as `.line()`, a split average, and a split distinct count's bucket figures (a value seen in two groups counts once in the bucket, so only `total()` applies). They cost no query: they read the buckets the chart already has.

A custom chart computes the same figures when it is built: `ChartData::line().days(..).series(..).exclude_last_bucket().summarize((ChartSummary::total(), ChartSummary::avg()))`. A one-series chart reads its series, stacked bars or areas each category's sum over every series (hidden ones too), and `summarize_series("key", ..)` one series of several. `exclude_last_bucket()` leaves a running last category out of the bucket figures. The figures join any `.stat(..)` ones, four in all; misuse (summarizing twice, before adding series, a donut, a scatter, a sparkline) fails the item. `ChartData::average_total(value)` marks a custom chart's total as an average. List footers (`SummaryOp`) summarize rows; chart summaries summarize buckets.

## Custom Dashboard Widgets

Declare the columns a widget reads in `reads(...)` and query through `q.data::<M>(ctx)` so every count, aggregate, bucket, and row automatically respects the viewer's resource scope and column permissions:

```rust
#[backroom::widget(
    roles("admin", "support"),
    reads(Ticket::priority, Ticket::status)
)]
pub async fn open_urgent_tickets(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let clause = field(Ticket::priority).eq(Priority::Urgent)
        & field(Ticket::status).is_in([TicketStatus::Open, TicketStatus::InProgress]);
    let count = q.data::<Ticket>(ctx).count(Some(clause)).await?;
    Ok(ValueCard::count(count))
}
```

### Caching (`cache_for`)

Add `cache_for = "60s"` or `cache_for = "5m"` (5 seconds to 24 hours) to cache computed widget values in the app's cache store:

```rust
#[backroom::widget(
    roles("admin", "support"),
    reads(Order::total_cents, Order::status, Order::created_at),
    cache_for = "60s"
)]
pub async fn recent_revenue(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let cutoff = laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_hours(30 * 24))
        .expect("timestamp in range");
    let clause = field(Order::status).ne(OrderStatus::Refunded)
        & field(Order::created_at).ge(cutoff);
    let cents = q.data::<Order>(ctx)
        .aggregate(AggregateOp::Sum, Order::total_cents, Some(clause))
        .await?;
    Ok(ValueCard::new(cents, Format::currency("USD").minor_units()))
}
```

### Time-Series Charts (`ChartData`)

Use `count_buckets(...)` for daily/weekly/monthly row counts, or `aggregate_buckets(BucketOp::Sum | Avg | CountDistinct, ...)` for column aggregates:

```rust
#[backroom::widget(
    roles("admin", "support"),
    reads(Order::created_at),
    ranges(Days(30)),
    cache_for = "5m",
    size(2, 2)
)]
pub async fn daily_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let period = q.period().expect("ranged widget always has a period");
    let days = q.data::<Order>(ctx)
        .count_buckets(Order::created_at, Bucketing::Daily, period, None)
        .await?;
    Ok(ChartData::bars().buckets("Orders", days))
}
```

### Table Widgets (`TableData`)

Use `q.data::<M>(ctx).rows_typed((Col1, Col2, ...), filter, ColumnSort::desc(Col), limit)` (or untyped `.rows(&["id", ...], filter, Sort::desc("…"), limit)`):

```rust
#[backroom::widget(
    roles("admin", "support"),
    reads(Ticket::id, Ticket::subject, Ticket::priority, Ticket::status, Ticket::created_at),
    size(4, 2)
)]
pub async fn latest_open_tickets(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let clause = field(Ticket::status).is_in([TicketStatus::Open, TicketStatus::InProgress]);
    let rows = q.data::<Ticket>(ctx)
        .rows_typed(
            (Ticket::id, Ticket::subject, Ticket::priority, Ticket::status, Ticket::created_at),
            Some(clause),
            ColumnSort::desc(Ticket::created_at),
            10,
        )
        .await?;

    let table_rows = rows.iter().map(|row| {
        cells![
            row.key(),
            row.get(Ticket::subject),
            row.value(Ticket::priority).cloned(),
            row.value(Ticket::status).cloned(),
            row.value(Ticket::created_at).cloned()
        ]
    });
    Ok(TableData::new()
        .record("Ticket", "tickets")
        .text("Subject")
        .text("Priority")
        .text("Status")
        .instant("Created")
        .rows(table_rows))
}
```

## Live resource lists

Use `.resource_list(ResourceList::new("low", "products").label("Needs restock").view("restock").per_page(5))` on a dashboard, page or page tab. Each list follows the board's other items and fills a row. Its search, sortable headers and pager read the resource's ordinary list endpoint under the viewer's live permissions. **View all** opens the full list.

Give each list an id unique on that board. The second argument is the resource slug. The heading defaults to its plural label and page size defaults to five (1–50). Use `.sort("-placed_on")` for descending order, repeat `.filter("status", "eq", "pending")` for literal field conditions, and set `.columns(["number", "total"])` to override the view or resource defaults. The card ignores personal column preferences. It has its own search and page, independent of other cards and board filters.

The panel checks names, declared capabilities and operators at boot. An unavailable view, sort or condition hides the entire list for that viewer. The card shows only readable columns. If none of the columns set with `ResourceList::columns` are readable, the card is omitted. If it inherits its columns from a view and none are readable, it uses the resource defaults. Put access restrictions in the resource policy and scope. The viewer can change filters on the full list.

## Dashboard Layout

Wire widgets and metrics in `BackroomPanel::dashboard`. Every `.on_dashboard()` metric or registered widget must either be placed explicitly or included with `.rest()` (otherwise boot fails naming the unplaced item):

```rust
BackroomPanel::new("admin")
    .dashboard(|d| {
        d.columns(4)
            .filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
            .filter(BoardFilter::enum_of::<OrderStatus>("status", "Status"))
            .widget(widgets::open_urgent_tickets)
            .widget(widgets::recent_revenue).span(2)
            .widget(widgets::daily_orders).span(4)
            .widget(widgets::latest_open_tickets).span(4)
            .rest()
    })
```

- Use `.span(n)` / `.span(Full)` and `.rows(n)` to size cards on the 4-column grid.
- `BackroomPanel::dashboard_title("Operations")` renames the dashboard: its heading, navigation entry, breadcrumb, tab title and ⌘K entry (1–40 characters after trimming; boot refuses a blank or longer one). `/schema` carries it as `dashboard.title` only when set, and `backroom:lang:export` seeds it into the catalog.
- Call `.filter(...)` once per board filter.

## Widgets and the dashboard

Use `.resource_list(ResourceList::new("low", "products").label("Needs restock").view("restock").per_page(5))` on a dashboard, page or page tab. Each list follows the board's other items and fills a row. Its search, sortable headers and pager read the resource's ordinary list endpoint under the viewer's live permissions. **View all** opens the full list.

A widget is an `async fn` that returns a typed card (`ValueCard`, `ChartData`, `ProgressCard`, `TableData`, or `KeyValueData`); nothing is preformatted, so the SPA, MCP, and the CLI each format numbers and times for their reader:

```rust
/// Revenue per day, refunds excluded.
#[backroom::widget(roles("admin", "ops"),
                   reads(Order::placed_on, Order::total_cents, Order::status),
                   ranges(Days(14), Days(30), Mtd), poll = "60s", size(2, 2))]
pub async fn order_revenue(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let paid = field(Order::status).ne(OrderStatus::Refunded);
    let period = q.period().expect("a ranged widget always has a period");
    let days = q.data::<Order>(ctx)
        .aggregate_buckets(BucketOp::Sum, Order::total_cents, Order::placed_on, Bucketing::Daily, period, Some(paid))
        .await?;
    Ok(ChartData::area().buckets("Revenue", days).format(Format::currency("EUR").minor_units()))
}
```

**Widgets read through the kernel.** `reads(..)` declares the columns a widget reads, and `q.data::<Order>(ctx)` is the only path to them: every count, aggregate, bucket, and row runs inside the actor's list scope, touches only declared columns (anything else is an item error), and hands out rows projected to the declared columns the actor may read. The widget is shown only to actors who may list each resource and read every declared column, so an `ops` service scoped to one tenant never sees revenue across tenants. Agents and services see a widget as people with their roles do, unless it is `human_only`. One that declares no reads is kept to people, since backroom can't tell what its code queries; say `unscoped` when it reads no resource data at all (runtime health, an external service) and agents may see it. A widget that queries a model directly bypasses the actor's scope: that is the author's responsibility, so prefer the scoped reader.

Tables take typed cells: `TableData::new().instant("When").actor("Actor").text("Event").badge("Outcome", TONES).rows(events.iter().map(|e| cells![e.created_at, ActorRef::new(e.actor_kind, &e.actor_id), e.event, e.outcome.as_str()]))`. Actor cells show names in the SPA only (never to MCP or the CLI), and `.record("Order", "orders")` cells show the record's title and link only when the reader may list or open it.

The dashboard lays cards out on a grid of up to 4 columns (by the container's width), with a fixed row height; every card's size is known before its data, so nothing moves while it loads. Sizes default from the card's shape. Order and sizes are optional:

```rust
BackroomPanel::new("demo")
    .dashboard(|d| d
        .columns(4)
        .poll(secs(60))
        .governance()
        .metric::<Order>("revenue")
        .widget(widgets::order_revenue)
        .metric::<Order>("revenue_per_week").span(2)
        .widget(widgets::recent_audit_events).span(Full)
        .rest())
```

Packing is dense, so a small card fills a hole left by a wide one (visual order can then differ from tab order; `.flow(Flow::Rows)` turns it off). `.columns(5)` or `6` widens the dashboard page. Placing an item twice, an unknown metric, a span wider than the columns, or leaving a widget or `.on_dashboard()` metric unplaced without `.rest()` is a boot error naming the item.

In the SPA, every chart has a keyboard (Tab, then the arrow keys read each point aloud), a legend of toggle buttons when it has several series, and a Table view with the exact values; colour is never the only cue (series 7 and 8 are dashed or hatched). Pages don't jump while they load: a reply within 50 ms paints at once, slower ones fade in placeholders of exactly the final size, old rows dim while new ones load, and cards declared with `poll` refresh silently from one timer that pauses in hidden tabs.

Agents read dashboards with the MCP `widgets` tool (and `metrics`), both returning `{ "items": [ItemResult] }` with an output schema and one plain line per item; the CLI has `backroom widgets [ID…] [--range 30d]`.

## Record widgets and record links

`#[backroom::widget(record(Product::id, Product::stock), ..)]` makes a widget for one record. It receives `Picked<'_, Product>`, holding only the declared columns. Add it with `o.widget(f)`: it shows as a strip on the record's Details, at `GET /resources/{slug}/records/{id}/widgets`, on MCP and in `backroom get --widgets`.

`o.link("View in shop", shop_page, (Product::page_url,)).primary()` adds a record link, built per record and per viewer from the columns it declares. Use `.row_only()` or `.detail_only()` to place it, and `.name(..)` to name it. Replies carry it as `links[key]["@name"]`. The record header's primary slot holds the primary link. A viewer who can't read every declared column gets no link, and its target is checked like a field link's.

## Board filters, caching, and stats

A dashboard or page can declare **board filters**: a date range and selects, shown as one bar under the header and kept in the URL (`?filter[period]=7d&filter[status]=paid,refunded`), the API's own form:

```rust
.dashboard(|d| d
    .filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
    .filter(BoardFilter::enum_of::<OrderStatus>("status", "Status").multiple())
    .metric::<Order>("orders_placed")
    .widget(widgets::latest_orders))
```

A widget lists the filters it reads, `#[backroom::widget(.., filters("period", "status"))]`, and gets their values from `q.filters()`: `period(name)` (the resolved `[start, end)`), `value(name)`, `values(name)` and `values_as::<T>(name)`. A metric binds them: `.filter_by("status", Order::status)` adds `status IN (…)` to every read, and `.dates_from("period")` makes the filter's range the metric's period (its range select goes away, and the card shows the dates). Filters only narrow what an item reads; every read is still inside the actor's scope. A filter no item reads, a widget naming a filter its board lacks, or an option that isn't a value of the bound column is a boot error. An absent filter takes its default; an empty one (`filter[status]=`, or `null` in MCP) is cleared. The SPA refetches only the items that read a changed filter. Agents pass `filters` (and get the board's `filters` back) on the MCP `widgets` and `pages_get` tools.

**Caching.** `cache_for = "2m"` on a widget (or `.cache_for(Duration::from_secs(120))` on a metric) caches its value on boards for 5 s to 24 h, in the app's default cache store, under `backroom:item:{hash}` keys. A cached value is only served to the caller it was computed for (kind, id, roles, token, read-only, surface, locale, and the day, range and filter values), and only to callers whose reads aren't row-scoped and who aren't viewing as someone: anyone else computes live. Its card shows "Updated 3 min ago · Refresh"; Refresh (`?fresh=1`, or `"fresh": true` in MCP) computes it again. A cached item polls no faster than its `cache_for`. Boot refuses a cache when the default store discards values. Two things are yours: when several apps share a cache store, give each its own cache `prefix`; and a deploy that changes what a widget computes (but not its reads, filters or capacity) needs a cache clear to drop old values sooner than `cache_for`.

**Stats cards.** `stats = 5` declares a stats card: a widget returning `StatsData::new().stat("Orders today", ValueCard::count(12)...)`, full width, four cells a row on wide boards and two on narrow ones, each cell a value card under its own title. A chart can carry up to four header figures (`ChartData::stat("Today", value, format)`), and a table column can show signed changes (`TableData::delta("Change", Format::percent(), Polarity::HigherIsBetter)`, "▲ 4 %").

## Scatter charts

A scatter plots points on two number axes, up to 1,000 in all, one series each for up to eight groups:

```rust
#[backroom::widget(roles("admin", "ops"), reads(Product::name, Product::price, Product::stock), size(2, 2))]
async fn price_stock(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let rows = q.data::<Product>(ctx).rows(&["name", "price", "stock"], None, Sort::asc("price"), 50).await?;
    let points = rows.iter().filter_map(|row| {
        Some(ScatterPoint::new(row.get(Product::price)?, row.get(Product::stock)?).label(row.get(Product::name)?))
    });
    Ok(ChartData::scatter()
        .with_series(Series::points("Products", points))
        .x_format(Format::currency("EUR"))
        .x_label("Price")
        .y_label("In stock"))
}
```

`format(..)` sets the y axis's format and `x_format(..)` the x axis's (a plain number without it). A chart has one to eight series, so a scatter with nothing to plot sends one series with no points. A scatter has no categories, stacking, totals, tones or comparison, and can't be a sparkline; header stats work. In the SPA the points are dots (series 7 and 8 are rings), the tip names the point's label and both values, the keyboard walks the points, and the Table view lists every point. MCP and the CLI print the first 20 points as `label: (x, y)`, then how many more there are.

## Reports

A table widget can be a small report: totals, a chart of its own columns, sorting, and a CSV download.

```rust
#[backroom::widget(roles("admin", "ops"), ranges(Days(30), Days(90)), max_rows = 90,
                   reads(Order::placed_on, Order::total_cents, Order::quantity, Order::status))]
async fn orders_report(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let (rows, revenue_total, order_count, receipt_bytes) = daily_rows(ctx, &q).await?; // your own query: one row per day
    Ok(TableData::new()
        .column_key("day", "Day", CellKind::Date)
        .column_key("revenue", "Revenue", CellKind::Number { format: Format::currency("EUR").minor_units() })
        .column_key("orders", "Orders", CellKind::Number { format: Format::number() })
        .column_key("receipts", "Receipts", CellKind::Number { format: Format::bytes() })
        .rows(rows)
        .totals(cells![Value::Null, revenue_total, order_count, receipt_bytes])
        .chart(TablePlot::bars("day", "revenue").right_y("orders").picker(["revenue", "units"]))
        .sortable()
        .export_csv())
}
```

- **Totals** are one row in a sticky footer (and the CSV's last line). They go through the same masking as the rows.
- **The chart** names columns by key (`column_key`, or the key derived from the label). It draws above the table, with one series on a right axis, each series in its own format. The picker lets the viewer plot another number column; the toggles collapse either half. `ChartData::with_table()` (and `Metric::with_table()`) shows a chart's table under it instead.
- **Sorting** happens in the browser, over the fetched rows, exactly (big integers and decimals compare as digits). A table holds at most `max_rows` rows (50 by default, up to 500).
- **CSV.** `?format=csv` on `/widgets/{id}`, `/pages/{page}/items/{item}` and record widgets downloads the table under the `Export` permission of every resource it reads. The SPA shows a download button; the CLI has `--format csv`.
- **Cells and formats.** `.link("Site")` takes `LinkCell::new(label, href)` cells: links to the panel open in the app, other links in a new tab. `Format::bytes()` reads `1.5 KiB`, `Format::compact()` reads `12.3K`. `KeyValueData::code(label, text)` shows preformatted text with a copy button.
- **A link to the whole list.** `.more("View all orders", "/admin/resources/orders")` puts a link in the card's header, to the list the rows were taken from. It takes the same hrefs as a link cell.
- **Polling is cheap.** Single-item routes answer a matching `If-None-Match` with `304`, so a poll that finds nothing new sends no body.

## Analytics: the panel's clock, hours, distinct counts, and text groups

`.timezone(TimeZone::get("Europe/Amsterdam")?)` puts the panel on a clock: "today", date presets, periods and every date bucket follow it (UTC by default; the zone needs an IANA name). A `Timestamp` column is bucketed by its local day or hour, across daylight-saving changes. A `Date` column and a civil `DateTime` column are read as local wall time and never shifted. Each item's `period` says which zone it was computed on, and the SPA labels hours in it.

```rust
metrics![
    // Hours of today on the panel's clock (hourly windows span 31 days at most).
    Metric::trend("Views today", PageView::created_at).hourly().ranges([Range::Today, Range::Days(2)]),
    Metric::count_distinct("Visitors", PageView::user_id).over(PageView::created_at),
    Metric::trend("Weekly visitors", PageView::created_at).distinct_of(PageView::user_id).weekly(),
    // Text columns group exactly (`Foo`, `foo` and `föo` are three groups) and name their top values.
    Metric::partition("Top paths", PageView::path).top(8),
    Metric::trend("Referrers", PageView::created_at).split_by(PageView::referrer).top(5).stacked_bars(),
]
```

On MySQL, a text column to group by or count distinctly needs the `utf8mb4` character set ([Databases](deployment.md#databases)). A text partition or split needs `.top(n)`: the largest groups by value, then "Other" for the rest of a count or sum (an average or a distinct count has no exact rest, so it shows only the top), with null as "Empty". Day ranges go up to 730 days. A chart can start with series hidden (`ChartData::hide("Refunded")`, the legend still toggles) and draw the stack's total over stacked bars (`.show_total_line()`; hidden series count in it). A board widget can veto its own visibility per request with `can_view = path`, an `async fn(&AdminContext) -> backroom::Result<bool>` asked before any cached value is served.

**List widgets.** Widgets and metrics can sit above a resource's list, beside its metric cards. A synced one reads exactly the rows the list shows, with its filters, view, search and trash mode:

```rust
fn options(o: &mut Options<Self>) {
    o.list_widget(widgets::listed_orders).sync_list();
}
```

```rust
#[backroom::widget(roles("admin"), reads(Order::total_cents), stats = 2)]
pub async fn listed_orders(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<StatsData> {
    let listed = q.data::<Order>(ctx).within_list();
    let count = listed.count(None).await?;
    let revenue = listed.aggregate(AggregateOp::Sum, Order::total_cents, None).await?;
    Ok(StatsData::new()
        .stat("Orders", ValueCard::count(count))
        .stat("Revenue", ValueCard::new(revenue, Format::currency("EUR").minor_units())))
}
```

`Metric::sum(..).sync_list()` does the same for a metric card. The list's query goes through the list's own validation, so a refused filter is refused the same way, and a synced item is never served from the cache while any list predicate is active. Agents read them with the `{slug}_list_widgets` tool (the `{slug}_list` filter arguments apply), and the CLI with `backroom list orders --widgets --filter status=pending`.

**Per-person counts.** A relation aggregate can filter per caller: `f.count("my_open_orders", Order::product_id).filter_with(reads, shape, |ctx| Some(clause))`. The closure builds the caller's clause; `shape` declares its form with placeholder operands, and a clause of another form, or `None`, makes the field unavailable to that caller.

**Typed helpers.** `Scoped::rows_typed((Order::id, Order::total_cents), filter, ColumnSort::desc(Order::placed_on), 20)` is `rows` with checked names; `Clause::all_of(clauses)` folds with `&`; and `q.filters().date_clause("period", Order::placed_on)` and `in_clause("status", Order::status)` turn board filter values into clauses on the panel's clock.

## Explore (ad-hoc aggregates)

Every database-backed resource has an **Explore** tab beside its list: one count, sum, average, minimum, maximum or distinct count of the rows the list shows (its view, search, filters and trash mode), grouped by at most one date (by hour, day, week or month) and one other field. Everything is in the URL, so a link reproduces the chart and its table. Whoever may list a resource may explore it, agents and services included, unless the resource says otherwise:

```rust
fn options(o: &mut Options<Self>) {
    o.aggregates(|a| {
        a.dimensions((Order::status, Order::ship_country_id, Order::placed_on)) // default: every eligible filterable field
            .measures((Order::total_cents, Order::customer_email))     // default: every eligible field (the key only distinct-counted); `count` is always there
            .roles(["admin", "ops"])                                   // default: anyone who may list
            .human_only()                                              // not for agents and services
            .per_hour(120)                                             // tighter than the panel's limit
            .timeout(Duration::from_secs(5))                           // 100 ms to 20 s; 5 s by default
    });
}
```

`o.aggregates_off()` turns it off; a hand-written `Resource` returns `AggregatesDef::new()…` (fields named as strings) or `AggregatesDef::off()` from `Resource::aggregates`, and a custom store is explored only when it declares it. A field is offered when the actor may read it and it is a plain stored column: dimensions must be `filterable` and an enum (at most 24 values), boolean, text or date; sums, averages, minimums and maximums take numbers, and a distinct count also takes a belongs-to key. Computed, `via`, redacted, write-only, JSON, file and many fields are never offered, and without declared `measures(..)` the record key is only distinct-counted. A resource a settings page edits (`Page::settings`) holds one record, so it is explored only when it declares `aggregates(..)`. The manifest lists exactly what an actor may use (`abilities.explore`), and naming anything else answers one `403` that never says why, so probing learns nothing the list doesn't already show. Shapes that can't work answer `422` and name the fix: at most 200 points per series (hours up to 8 days, days up to 200), a date grouping needs a range, a text field shows its top values (`top`, then "Other").

Explore costs the database what a report does, so every request is bounded:

- **Quota.** Each actor gets 1,000 requests an hour (agents and services 60), counted per clock hour in `backroom_quotas` and spent only by requests that reach the database (a revalidation included); over it, `429 quota_exceeded` with `Retry-After` to the end of the hour. Under view-as, the admin's own quota is spent. `BackroomPanel::explore(|e| e.per_hour(1_000, 60).concurrent(4))` sets the panel's limits; a resource's `per_hour` is a tighter cap on the same counter: it never raises the people's or the agents' limit, and boot logs a warning for each of the two it exceeds, naming which. The charge never joins an application's transaction, so a rollback doesn't refund it. On PostgreSQL and MySQL it is written on a connection of its own, so a call made inside your transaction needs one more free pool connection: with a pool of one it answers `405 unsupported`, and when no connection frees up within the resource's time budget it answers `429 rate_limited` with `Retry-After: 1`, both before anything is charged. On SQLite, whose one writer your transaction holds, an Explore call inside an open transaction answers `405 unsupported` before anything is charged; a transaction you `begin()` by hand and hold outside a `scope` is invisible to that check, and the charge then waits on SQLite's write lock.
- **Concurrency.** At most `concurrent` Explore requests run at once per panel and process, two per person and one per agent; another answers `429 rate_limited` with `Retry-After: 1` (the SPA retries it once).
- **Time.** A request ends at its resource's timeout with `422 too_slow`, and the database stops the statement too: `statement_timeout` on PostgreSQL, `max_execution_time` on MySQL; on SQLite the request stops waiting, which interrupts the statement. Inside an application's own transaction, a read that times out fails that transaction: on MySQL always (the request only stops waiting), and on PostgreSQL when the database didn't end the statement and the backstop (the budget plus a second) did. Roll it back and try again outside it. A statement timeout anywhere else in backroom now answers `422 too_slow` as well, never `500`.

Agents get a `{slug}_aggregate` tool (listed only where they may explore; its text reply lists the table under the chart, and its `panel_url` opens the same Explore tab), and the CLI `backroom aggregate orders --measure sum:total --by placed_at:week --by status --range 90d --filter status=paid` (`--format csv` for the table). `GET /resources/{slug}/aggregate?measure=…&by=…&range=…` answers the item a dashboard card shows; `format=csv` downloads its table. A `large_table()` is explored only through declared `dimensions(..)`, and refuses `range=all` unless the declaration says `.all_time()` (its dimensions are indexed); boot refuses one with neither a date dimension nor `.all_time()`, since it could answer nothing.
