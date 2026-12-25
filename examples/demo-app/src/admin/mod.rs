//! The backroom panel: content (articles, tags, categories), a shop (products, orders,
//! suppliers), people, system health, and four dashboard widgets.

mod archiving;
mod articles;
mod categories;
mod health;
mod notes;
mod operations;
mod order_lines;
mod orders;
mod page_views;
mod places;
mod price_files;
mod products;
mod refund_requests;
mod shop_settings;
mod suppliers;
mod tags;
mod users;
mod widgets;
mod xlsx;

use backroom::Banner;
use backroom::prelude::*;

pub use archiving::{Archivable, archive};
pub use articles::publish;
pub use health::{SystemHealthResource, in_scope, mark_started};
pub use orders::{export_slow, refund};
pub use products::{
    ReparseInput, RepriceInput, RescrapeInput, RestockInput, page_answers, reparse, reprice, rescrape, restock,
    stock_check,
};
pub use refund_requests::{DeclineInput, approve, decline, status_tones};
pub use suppliers::{reindex, rotate_key};

use crate::models::{Article, Order, OrderStatus, Product, ShopSettings, User};

/// A session user's panel identity: their `users.role`, and for a customer the `email` claim the
/// orders' `tenant` rule reads. An unknown user or an empty role gets no panel access.
async fn person(user_id: serde_json::Value) -> laravel::Result<Option<ResolvedHuman>> {
    let id = match &user_id {
        serde_json::Value::String(text) => text.parse::<i64>().ok(),
        other => other.as_i64(),
    };
    let Some(user) = (match id {
        Some(id) => User::find(id).await?,
        None => None,
    }) else {
        return Ok(None);
    };
    if user.role.trim().is_empty() {
        return Ok(None);
    }
    let human = ResolvedHuman::new([user.role.clone()]);
    Ok(Some(if user.role == "customer" {
        human.claim("email", user.email.as_str())
    } else {
        human
    }))
}

/// The banner admins see above every page. A real app would read it from its own store
/// (a maintenance window, a feature flag); a person may dismiss it, until its id changes.
async fn banner(ctx: &AdminContext) -> backroom::Result<Option<Banner>> {
    Ok(ctx.actor.has_role("admin").then(|| {
        // A banner is shown as sent, so it is written in the viewer's language here.
        let text = if ctx.locale() == "ru" {
            "Это демо backroom: все страницы работают на тестовых данных."
        } else {
            "This is the backroom demo: every page runs on seeded data."
        };
        Banner::new("demo-welcome", Tone::Neutral, text).link("README", "https://docs.rs/backroom")
    }))
}

/// Reads the label shown under the brand from `DEMO_ENV`, falling back to `APP_ENV` and `"local"`.
fn panel_environment() -> String {
    for key in ["DEMO_ENV", "APP_ENV"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    "local".to_owned()
}

/// Comma-separated remote disk names explicitly declared private (for example `local` when a
/// private Laravel Cloud Object Storage bucket replaces the default `local` disk).
fn private_remote_disks() -> Vec<String> {
    std::env::var("DEMO_PRIVATE_REMOTE_DISKS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The panel: humans get their `users.role` as their panel role (and a customer their email as
/// the `email` claim); `#[derive(Admin)]` models and resource files in this crate are
/// discovered.
///
/// The environment badge follows `DEMO_ENV` (or `APP_ENV`, defaulting to `"local"`). A real
/// production app would use `.environment_warning("production")` for the warning tone.
pub fn panel() -> BackroomPanel {
    let private_disks = private_remote_disks();
    let panel = BackroomPanel::new("demo")
        .brand("Backroom demo")
        .admin_roles(["admin"])
        .logout_path("/logout")
        .logo("/brand/logo.svg")
        // The demo's own stylesheet (sidebar and font stack), after the bundle.
        .stylesheet("/brand/theme.css")
        // A notice above every page, for admins.
        .banner(banner)
        .environment(panel_environment())
        .uploads(move |mut u| {
            for disk in private_disks {
                u = u.private_remote(disk);
            }
            u
        })
        // The demo's custom elements (`extensions/demo/`, plain ES modules with no build step).
        .extension(
            Extension::new("demo", laravel::embed!("extensions/demo"))
                .abi(1)
                .module("demo.js")
                .stylesheet("demo.css")
                .element("demo-stock")
                .element("demo-swatch")
                .element("demo-image")
                .element("demo-reason")
                .element("demo-status-strip")
                .element("demo-workbench")
                .element("demo-shipment")
                .element("demo-tracking")
                // Loaded only by a form that shows the "Pricing" panel.
                .lazy_module("pricing.js", ["demo-pricing"])
                // The articles' board and the supplier's review and identity card, loaded only
                // by the pages that show them.
                .lazy_module(
                    "screens.js",
                    ["demo-articles-board", "demo-supplier-review", "demo-supplier-form"],
                ),
        )
        // The Products record body: a React screen built by `examples/react-extension` into one
        // lazy module (no eager module, no stylesheet), loaded only when a product's page opens.
        .extension(
            Extension::new("catalog", laravel::embed!("extensions/catalog"))
                .abi(1)
                .lazy_module("product-sheet.js", ["catalog-product-sheet"]),
        )
        // The guide's shell elements, on every screen: the tour for everyone, the inbox for admins.
        .extension(guide().shell_element_for("guide-inbox", ["admin"]))
        // "today", date presets and every date bucket on the shop's clock.
        .timezone(laravel::time::tz::TimeZone::get("Europe/Amsterdam").expect("the zone database has Europe/Amsterdam"))
        .actor_resolver(person)
        .names_from(User::name)
        // The sidebar's groups in this order (unlisted ones follow, as declared).
        .menu_order(["Shop", "Content", "People", "Help"])
        // Russian beside the built-in English, and each person's own pick from `users.locale`.
        .language("ru")
        // In the program too, as in `app.rs`.
        .translations(laravel::embed!("lang"))
        .locale_from(User::locale)
        // Admins may view the panel as a person who isn't an admin (read-only, an hour at most).
        // And the customer portal as a customer (`view_as_from` on the portal's side).
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]).target_panels(["portal"]))
        // MCP clients and `backroom login` connect through the browser (OAuth 2.1 with PKCE),
        // with the defaults: up to full access, 30 days, 20 connected apps per person.
        .oauth(|o| o)
        .discover(env!("CARGO_CRATE_NAME"))
        .resource(SystemHealthResource)
        .nav(
            NavLink::list::<Order>("Unpaid orders", field(Order::status).eq(OrderStatus::Pending))
                .group("Shop")
                .icon("clock"),
        )
        .nav(
            NavLink::external("backroom docs", "https://docs.rs/backroom")
                .group("Help")
                .icon("book-open"),
        )
        // A path on this host, opened in a new tab (a path opens in this tab by default).
        .nav(
            NavLink::path("Sample feed (CSV)", "/samples/articles-feed.csv")
                .group("Help")
                .icon("file-text")
                .new_tab(),
        )
        // The moderator agent may send admins a notice (the MCP `notify` tool), 20 an hour.
        .agent_notifications(|n| n.from(["moderator"]).to(["admin"]).per_hour(20))
        // Each agent's hourly budgets: one that runs away is read-only until an admin
        // clears it on the Tokens page.
        .guardrails(|g| {
            g.mutations_per_hour(200)
                .targets_per_hour(2_000)
                .denied_burst(20, std::time::Duration::from_secs(600))
                .notify_roles(["admin"])
        })
        .dashboard(dashboard)
        // The shop's settings row as a page (admins edit, ops read), and an operations
        // page whose moderator view shows only the block the moderator may see.
        .page(
            // Only the store and checkout settings: runtime health lives under Operations.
            Page::settings::<ShopSettings>(1).action::<Product>("stock_check"),
        )
        // Each person's own `users` row, picked per request: admins change every field, ops people
        // their name and language (the users resource's write roles). Nobody else reads users, so
        // the page doesn't show for them.
        .page(
            Page::new("profile", "My profile")
                .group("Settings")
                .icon("user")
                .description("Your name, email and panel language.")
                .record_for::<User>(|ctx| ctx.actor.user_key::<i64>().map(|key| key.to_string())),
        )
        .page(
            Page::new("operations", "Operations")
                .group("Shop")
                .icon("activity")
                .description("Imports, runtime health, revenue and the latest orders.")
                .action::<Order>("@import_check")
                // The page's own actions, and a badge of the unpaid orders on its link.
                .standalone_action(operations::check_links)
                .standalone_action(operations::approve_all)
                .standalone_action(operations::hold_all)
                // A price list checked or imported from one inline form, and the spreadsheet export.
                .standalone_action(operations::check_file)
                .standalone_action(operations::import_file)
                .standalone_action(operations::export_spreadsheet)
                .badge_view::<Order>("unpaid", Tone::Warning)
                .filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
                .filter(BoardFilter::enum_of::<OrderStatus>("status", "Status").multiple())
                // The cached stats card and the chart with header figures, here too.
                .widget(widgets::shop_pulse)
                .widget(widgets::order_status_strip)
                .widget(widgets::operations_notes)
                .widget(widgets::runtime_health)
                .metric::<Order>("revenue")
                .span(2)
                .widget(widgets::article_activity)
                .widget(widgets::latest_orders)
                // Tabs under the shared blocks.
                .tab("orders", "Orders", |tab| {
                    tab.widget(widgets::orders_report)
                        .actions_inline(["approve_all", "hold_all"])
                        .section_id("order-actions")
                })
                .tab("prices", "Prices", |tab| {
                    tab.actions_inline(["check_file", "import_file"])
                        .section_id("price-actions")
                })
                .tab("system", "System", |tab| tab.widget(widgets::build_info).span(Full)),
        )
        // A page whose body is the demo's `demo-workbench` element, fed by the blocks below
        // (they show as the standard body until the module loads). The operations page's bulk
        // actions are registered again here, as `page.workbench`'s.
        .page(
            Page::new("workbench", "Order workbench")
                .group("Shop")
                .icon("layout-dashboard")
                .description("Orders at a glance, the shop's checkout switch, and the bulk actions.")
                .element("demo-workbench")
                .standalone_action(operations::approve_all)
                .standalone_action(operations::hold_all)
                .widget(widgets::order_status_strip)
                .span(2)
                .record::<ShopSettings>(1)
                .actions_inline(["approve_all", "hold_all"]),
        );
    // The assistant's drawer, with the `ai` feature only.
    #[cfg(feature = "ai")]
    let panel = panel.assistant(crate::assistant::drawer::configure);
    panel
}

/// The dashboard: governance tiles first, then cards interleaved from orders, articles, and the
/// widgets, with a few explicit sizes; `.rest()` adds what isn't placed. `DEMO_FLOW=rows` turns
/// dense packing off, and `DEMO_COLUMNS=6` shows six columns (and the wide page).
fn dashboard(d: DashboardBuilder) -> DashboardBuilder {
    let columns = std::env::var("DEMO_COLUMNS")
        .ok()
        .and_then(|columns| columns.parse().ok())
        .unwrap_or(4);
    let flow = if std::env::var("DEMO_FLOW").is_ok_and(|flow| flow == "rows") {
        Flow::Rows
    } else {
        Flow::Dense
    };
    d.columns(columns)
        .flow(flow)
        .poll(secs(60))
        // The period and statuses narrow the items that read them.
        .filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
        .filter(BoardFilter::enum_of::<OrderStatus>("status", "Status").multiple())
        // Suppliers, offered by a provider.
        .filter(
            BoardFilter::select("supplier", "Supplier")
                .options_with(widgets::supplier_choices)
                .multiple(),
        )
        .governance()
        .resource_list(
            ResourceList::new("restock", "products")
                .label("Needs restock")
                .view("restock"),
        )
        .widget(widgets::shop_pulse)
        .metric::<Order>("revenue")
        .widget(widgets::order_status_strip)
        .widget(widgets::pending_approvals)
        .metric::<Order>("orders_placed")
        .metric::<Article>("awaiting_review")
        .widget(widgets::slow_report)
        // A widget that writes the viewer's language.
        .widget(widgets::gift_orders)
        .widget(widgets::order_revenue)
        .metric::<Order>("daily_revenue")
        .span(2)
        .rows(2)
        .metric::<Order>("orders_by_status")
        .metric::<Order>("status_mix")
        // Every status stacked under a total line; read-only callers never see it.
        .widget(widgets::status_days)
        // Prices against stock, a point a product.
        .widget(widgets::price_stock)
        .metric::<Order>("orders_this_month")
        // On four columns everything below packs into full rows: the supplier figure beside the
        // status days, the latest orders with the health checks and the published chart, four
        // product figures in a row, then two charts and the audit table. Three columns (a
        // tablet) fill their holes by widening the cards beside them.
        .metric::<Order>("refunds_this_month")
        // Reads the supplier filter.
        .widget(widgets::supplier_products)
        .span(2)
        .widget(widgets::latest_orders)
        .widget(widgets::runtime_health)
        // `.rest()` adds the published chart here; the product figures follow it.
        .rest()
        .metric::<Product>("on_sale")
        .metric::<Product>("running_low")
        .metric::<Product>("units_in_stock")
        .metric::<Product>("average_price")
        .metric::<Order>("revenue_per_week")
        .span(2)
        .widget(widgets::article_activity)
        .widget(widgets::recent_audit_events)
        .span(Full)
}

/// The guide extension (`extensions/guide/`), on `main` and `portal`: its tour runs on
/// landmarks in the sidebar and in the top bar alike. Its tour visits the `orders` list, so boot
/// refuses a panel without one (`Extension::check`).
pub fn guide() -> Extension {
    Extension::new("guide", laravel::embed!("extensions/guide"))
        .abi(1)
        .module("guide.js")
        .stylesheet("guide.css")
        .shell_element("guide-tour")
        .check(|cx, problems| {
            if !cx.resources().contains(&"orders") {
                problems.push(
                    "guide",
                    format!("the tour visits `orders`, which panel `{}` doesn't have", cx.panel()),
                );
            }
        })
}
