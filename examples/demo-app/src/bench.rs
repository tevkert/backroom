//! The large-table benchmark. `demo:seed-large` adds a million orders and a million audit
//! rows to a seeded demo; `demo:bench` times the panel's default requests against them, in this
//! process (the time at the server, without a network), and prints `EXPLAIN` for each list's
//! slowest query. Run both on PostgreSQL or MySQL with `DEMO_LATENCY=false`, after `migrate` and
//! `db:seed`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use backroom::ActorKind;
use backroom::security::tokens::{self, MintRequest};
use laravel::console::{Console, command};
use laravel::db::{Driver, Values};
use laravel::model::row;
use laravel::numeric::Decimal;
use laravel::testing::MakesHttpRequests;
use laravel::time::{Timestamp, ToSpan};

use crate::models::{Order, OrderStatus, Product, User};

/// Rows per insert: well under every driver's bind limit.
const BATCH: u64 = 2_000;

/// Adds `--orders` orders (numbered `L-…`, over the last two years) and `--audit` audit rows (over
/// the last year), in batched inserts, then refreshes the planner's statistics.
#[command("demo:seed-large")]
pub async fn seed_large(
    /// How many orders to add.
    #[arg(long, default_value_t = 1_000_000)]
    orders: u64,
    /// How many audit rows to add.
    #[arg(long, default_value_t = 1_000_000)]
    audit: u64,
    console: &mut Console,
) -> laravel::Result<()> {
    let started = Instant::now();
    add_orders(orders).await?;
    console.info(format!("{orders} orders in {:.0?}", started.elapsed()));
    let started = Instant::now();
    add_audit_rows(audit).await?;
    console.info(format!("{audit} audit rows in {:.0?}", started.elapsed()));
    let connection = laravel::db::default_connection()?;
    match connection.driver() {
        Driver::Postgres => {
            connection.query("ANALYZE").unprepared().await?;
        }
        Driver::MySql | Driver::MariaDb => {
            connection
                .query("ANALYZE TABLE orders, backroom_audit_logs, backroom_runs, backroom_approvals, page_views")
                .unprepared()
                .await?;
        }
        Driver::Sqlite => {
            connection.query("ANALYZE").unprepared().await?;
        }
    }
    console.success("Seeded; statistics refreshed.");
    Ok(())
}

async fn add_orders(count: u64) -> laravel::Result<()> {
    let products: Vec<(i64, i64)> = Product::query()
        .filter(Product::active.eq(true))
        .order_by(Product::id)
        .get()
        .await?
        .into_iter()
        .filter_map(|product| {
            let cents = product.price.clone() * Decimal::from(100);
            cents.to_i64().map(|cents| (product.id, cents))
        })
        .collect();
    if products.is_empty() {
        return Err(laravel::Error::msg("no products on sale: run db:seed first"));
    }
    let first = Order::query().filter(Order::number.like("L-%")).count().await?;
    let today = laravel::now();
    let mut start = 0;
    while start < count {
        let end = (start + BATCH).min(count);
        let mut rows = Vec::new();
        for i in start..end {
            let n = first + i;
            let days_ago = i64::try_from(n % 730)?;
            let (product_id, price) = products[usize::try_from(n * 7919 % products.len() as u64)?];
            let quantity = i32::try_from(1 + n % 3)?;
            let status = match days_ago {
                0..=1 => OrderStatus::Pending,
                2..=5 => OrderStatus::Paid,
                _ if n.is_multiple_of(13) => OrderStatus::Refunded,
                _ => OrderStatus::Shipped,
            };
            let placed = today
                .checked_sub(days_ago.days())?
                .checked_sub(i64::try_from(n * 37 % 720)?.minutes())?;
            rows.push(row!(Order {
                id: laravel::str::uuid(),
                number: format!("L-{n}"),
                product_id,
                customer_email: format!("c{}@example.net", n % 5_000),
                quantity,
                total_cents: price * i64::from(quantity),
                status,
                placed_on: placed.date(),
                pickup_at: None,
                gift: n.is_multiple_of(6),
                created_at: placed.timestamp(),
                updated_at: placed.timestamp(),
            }));
        }
        Order::insert(rows).await?;
        start = end;
    }
    Ok(())
}

/// The audit events the rows cycle through, with the resource they name.
const EVENTS: [(&str, Option<&str>); 6] = [
    ("resource.updated", Some("orders")),
    ("resource.created", Some("orders")),
    ("resource.updated", Some("products")),
    ("action.ran", Some("orders")),
    ("resource.updated", Some("articles")),
    ("auth.signed_in", None),
];

async fn add_audit_rows(count: u64) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let mut start = 0;
    while start < count {
        let end = (start + BATCH).min(count);
        let rows = (start..end)
            .map(|i| audit_row(i, now))
            .collect::<laravel::Result<Vec<_>>>()?;
        laravel::db::table("backroom_audit_logs").insert(rows).await?;
        start = end;
    }
    Ok(())
}

fn audit_row(i: u64, now: Timestamp) -> laravel::Result<Values> {
    let (event, resource) = EVENTS[usize::try_from(i % EVENTS.len() as u64)?];
    let agent = i.is_multiple_of(5);
    let actor = if agent {
        format!("agent:{}", i % 7)
    } else {
        format!("{}", i % 30 + 1)
    };
    let seconds_ago = i64::try_from((i * 31) % 31_536_000)?;
    Ok(Values::new()
        .set("id", laravel::str::uuid().to_string())
        .set("trace_id", format!("bench-{i}"))
        .set("surface", if agent { "mcp" } else { "web" })
        .set("actor_id", actor)
        .set("actor_kind", if agent { "agent" } else { "human" })
        .set("event", event)
        .set("resource_slug", resource)
        .set("record_id", resource.map(|_| format!("{}", i % 50_000)))
        .set("subject_id", resource.map(|_| format!("{}", i % 50_000)))
        .set("outcome", if i.is_multiple_of(33) { "denied" } else { "ok" })
        .set("created_at", now.checked_sub(seconds_ago.seconds())?))
}

/// One query a request ran: how long the database took, and its SQL.
type Seen = Arc<Mutex<Vec<(Duration, String)>>>;

/// Times each default request five times after a warm-up and prints the median and the worst,
/// with each list's slowest query; `--explain` prints that query's plan too.
#[command("demo:bench")]
pub async fn bench(
    /// Timed runs per request.
    #[arg(long, default_value_t = 5)]
    runs: usize,
    /// Print `EXPLAIN` for each list's slowest query.
    #[arg(long)]
    explain: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if laravel::config().section::<crate::latency::Demo>().latency {
        return Err(laravel::Error::msg("run with DEMO_LATENCY=false"));
    }
    let admin = User::query()
        .filter(User::email.eq("admin@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no demo admin: run db:seed first"))?;
    let token = bench_token(admin.id, "admin").await?;
    // The scoped scenarios' people: a customer whose email the large seed's orders carry,
    // and the seeded writer.
    let customer = find_or_create_user("c42@example.net", "customer").await?;
    let customer = bench_token(customer.id, "customer").await?;
    let writer = User::query()
        .filter(User::email.eq("wren@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no demo writer: run db:seed first"))?;
    let writer = bench_token(writer.id, "writer").await?;

    let app = crate::configure().create();
    let seen: Seen = Arc::default();
    let listening = Arc::clone(&seen);
    app.scope(async move || -> laravel::Result<()> {
        laravel::db::listen(move |query| {
            if query.sql.trim_start().to_ascii_lowercase().starts_with("select") {
                listening
                    .lock()
                    .expect("seen")
                    .push((query.elapsed.into(), query.sql.clone()));
            }
        });
        Ok(())
    })
    .await?;

    let product = Product::query()
        .order_by(Product::id)
        .first()
        .await?
        .map(|product| product.id);
    let actor = format!("user:{}", admin.id);
    let mut requests: Vec<(&str, String)> = vec![
        (
            "orders: first page",
            "/resources/orders?per_page=50&count=false".to_owned(),
        ),
        ("orders: count (up to 100,000)", "/resources/orders/count".to_owned()),
        (
            "orders: page 2",
            "/resources/orders?page=2&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: the default view (unpaid)",
            "/resources/orders?view=unpaid&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: the view's count",
            "/resources/orders/count?view=unpaid".to_owned(),
        ),
        (
            "orders: an indexed filter (status)",
            "/resources/orders?filter[status]=paid&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: a customer's orders",
            "/resources/orders?filter[customer]=c42%40example.net&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: the last counted page",
            "/resources/orders?page=2000&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: past the counted window",
            "/resources/orders?page=2001&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: a search",
            "/resources/orders?q=L-4242&per_page=50&count=false".to_owned(),
        ),
        (
            "orders: an export (refunded, many chunks)",
            "/resources/orders/export?format=csv&filter[status]=refunded".to_owned(),
        ),
        (
            "orders: explore, status by week",
            "/resources/orders/aggregate?measure=count&by=placed_on:week&by=status&range=90d".to_owned(),
        ),
        (
            "orders: explore, a ranged sum",
            "/resources/orders/aggregate?measure=sum:total_cents&over=placed_on&range=90d".to_owned(),
        ),
        ("page views: first page", "/resources/page-views?count=false".to_owned()),
        (
            "page views: count (up to 10,000)",
            "/resources/page-views/count".to_owned(),
        ),
        (
            "page views: a deep offset",
            "/resources/page-views?page=1000&count=false".to_owned(),
        ),
        ("audit: newest", "/audit".to_owned()),
        ("audit: by actor", format!("/audit?actor={actor}")),
        ("audit: by resource", "/audit?resource=orders".to_owned()),
        ("approvals: inbox", "/inbox".to_owned()),
        ("approvals: list", "/approvals".to_owned()),
        ("runs: list", "/runs".to_owned()),
    ];
    if let Some(product) = product {
        requests.push(("record: a product", format!("/resources/products/records/{product}")));
        requests.push((
            "record: the product's orders",
            format!("/resources/orders?filter[product_id]={product}&per_page=10&count=false"),
        ));
    }
    let widgets = app.get(format!("{API}/widgets")).token(&token).await;
    let ids: Vec<String> = widgets.json()["data"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let widget_paths: Vec<String> = ids
        .iter()
        .map(|id| format!("/widgets/{}?fresh=1", url_encoded(id)))
        .collect();

    console.line(format!(
        "{:<44} {:>9} {:>9} {:>6}  slowest query",
        "request", "median", "worst", "status"
    ));
    let mut plans = Vec::new();
    // Scoped lists, as the people they are scoped to; each must find rows.
    let scoped: Vec<(&str, String, &String)> = vec![
        (
            "orders: a customer's own (tenant)",
            "/resources/orders?per_page=50&count=false".to_owned(),
            &customer,
        ),
        (
            "orders: a customer's own count",
            "/resources/orders/count".to_owned(),
            &customer,
        ),
        (
            "articles: a writer's own (owner)",
            "/resources/articles?per_page=50&count=false".to_owned(),
            &writer,
        ),
    ];
    let all = requests
        .iter()
        .map(|(name, path)| ((*name).to_owned(), path.clone(), &token, false))
        .chain(
            ids.iter()
                .zip(&widget_paths)
                .map(|(id, path)| (format!("widget: {id}"), path.clone(), &token, false)),
        )
        .chain(
            scoped
                .iter()
                .map(|(name, path, token)| ((*name).to_owned(), path.clone(), *token, true)),
        );
    for (name, path, token, must_find) in all {
        let url = format!("{API}{path}");
        let warm = app.get(&url).token(token).await;
        let status = warm.status().as_u16();
        if must_find {
            let body = warm.json();
            let found = body["data"].as_array().map_or(0, Vec::len) as u64 + body["total"].as_u64().unwrap_or(0);
            if status != 200 || found == 0 {
                return Err(laravel::Error::msg(format!(
                    "`{name}` found nothing ({status}): run demo:seed-large after db:seed"
                )));
            }
        }
        let mut times = Vec::new();
        let mut slowest: Option<(Duration, String)> = None;
        // The list's own query (on its table), whose plan `--explain` prints.
        let mut own: Option<(Duration, String)> = None;
        let table = table_of(&name);
        for _ in 0..runs {
            seen.lock().expect("seen").clear();
            let started = Instant::now();
            let _ = app.get(&url).token(token).await;
            times.push(started.elapsed());
            let queries = std::mem::take(&mut *seen.lock().expect("seen"));
            for (elapsed, sql) in queries {
                let on_table = table.is_some_and(|table| {
                    sql.contains(&format!("from \"{table}\"")) || sql.contains(&format!("from `{table}`"))
                });
                if on_table && own.as_ref().is_none_or(|(best, _)| elapsed > *best) {
                    own = Some((elapsed, sql.clone()));
                }
                if slowest.as_ref().is_none_or(|(best, _)| elapsed > *best) {
                    slowest = Some((elapsed, sql));
                }
            }
        }
        times.sort();
        let median = times[times.len() / 2];
        let worst = times[times.len() - 1];
        let query = slowest.as_ref().map_or(String::new(), |(elapsed, sql)| {
            format!("{elapsed:.1?} {}", one_line(sql, 90))
        });
        console.line(format!(
            "{name:<44} {:>9} {:>9} {status:>6}  {query}",
            format!("{:.1?}", median),
            format!("{:.1?}", worst)
        ));
        if explain && let Some((_, sql)) = own {
            plans.push((name, sql));
        }
    }
    for (name, sql) in plans {
        console.line(String::new());
        console.line(format!("== {name}"));
        console.line(one_line(&sql, 4_000));
        match plan(&sql).await {
            Ok(lines) => {
                for line in lines {
                    console.line(format!("   {line}"));
                }
            }
            Err(error) => console.line(format!("   (no plan: {error})")),
        }
    }
    Ok(())
}

const API: &str = "/api/admin/v2";

/// A read-only token for the session user `id` holding `role`.
async fn bench_token(id: i64, role: &str) -> laravel::Result<String> {
    let minted = tokens::mint_trusted(
        "bench",
        MintRequest::new(format!("bench {role}"), ActorKind::Human)
            .actor_id(format!("user:{id}"))
            .roles([role])
            .read_only(true),
    )
    .await
    .map_err(|error| laravel::Error::msg(error.to_string()))?;
    Ok(minted.secret.expose().to_owned())
}

/// The user with `email`, created with `role` when there is none.
async fn find_or_create_user(email: &str, role: &str) -> laravel::Result<User> {
    if let Some(user) = User::query().filter(User::email.eq(email)).first().await? {
        return Ok(user);
    }
    let password = laravel::hash::make("password").await?;
    laravel::model::create!(User {
        name: "Bench Customer",
        email,
        password,
        role,
    })
    .await
}

fn url_encoded(id: &str) -> String {
    id.replace(':', "%3A").replace('/', "%2F")
}

fn one_line(sql: &str, width: usize) -> String {
    let flat = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > width {
        format!("{}…", flat.chars().take(width).collect::<String>())
    } else {
        flat
    }
}

/// The table a list request reads, for its plan (widgets have none).
fn table_of(name: &str) -> Option<&'static str> {
    let prefix = name.split(':').next()?;
    match prefix {
        "orders" => Some("orders"),
        "articles" => Some("articles"),
        "record" if name.ends_with("orders") => Some("orders"),
        "page views" => Some("page_views"),
        "audit" => Some("backroom_audit_logs"),
        "approvals" => Some("backroom_approvals"),
        "runs" => Some("backroom_runs"),
        _ => None,
    }
}

/// The plan of `sql`, whose values are placeholders, on an on-demand connection to `DATABASE_URL`:
/// PostgreSQL's generic plan (run through `EXECUTE` in an unprepared `DO` block so `$1` stays an
/// unbound generic parameter); on MySQL each placeholder becomes `1`, which keeps the plan's shape
/// (the access paths and the sort).
async fn plan(sql: &str) -> laravel::Result<Vec<String>> {
    use laravel::config::database::ConnectionConfig;
    use laravel::db::AssertSqlSafe;
    let url = std::env::var("DATABASE_URL").map_err(|_| laravel::Error::msg("set DATABASE_URL"))?;
    let driver = laravel::db::default_connection()?.driver();
    let connection = laravel::db::manager().connect(ConnectionConfig::new(url))?;
    let rows = match driver {
        Driver::Postgres => {
            // Two dollar-quote tags of our own: the block's, and the query text's inside it.
            let (block, text) = ("$br_bench_do$", "$br_bench_plan$");
            if sql.contains(block) || sql.contains(text) {
                connection.close().await;
                return Err(laravel::Error::msg("the query contains the plan's own quote tags"));
            }
            let mut tx = connection.begin().await?;
            let explain = format!(
                "CREATE TEMP TABLE _br_bench_plan (n serial, line text) ON COMMIT DROP; \
                 DO {block} DECLARE r record; BEGIN \
                   FOR r IN EXECUTE {text}EXPLAIN (GENERIC_PLAN) {sql}{text} LOOP \
                     INSERT INTO _br_bench_plan (line) VALUES (r.\"QUERY PLAN\"); \
                   END LOOP; \
                 END {block};"
            );
            let result = async {
                tx.query(AssertSqlSafe(explain)).unprepared().await?;
                tx.query("SELECT line FROM _br_bench_plan ORDER BY n").select().await
            }
            .await;
            let _ = tx.rollback().await;
            result
        }
        Driver::MySql | Driver::MariaDb => {
            let explain = format!("EXPLAIN FORMAT=TREE {}", sql.replace('?', "1"));
            connection.query(AssertSqlSafe(explain)).select().await
        }
        Driver::Sqlite => {
            connection.close().await;
            return Err(laravel::Error::msg("plans are printed on PostgreSQL and MySQL"));
        }
    };
    connection.close().await;
    let text: Vec<String> = rows?
        .iter()
        .map(|row| row.try_get::<String>(0))
        .collect::<Result<_, _>>()?;
    Ok(text.iter().flat_map(|text| text.lines().map(str::to_owned)).collect())
}
