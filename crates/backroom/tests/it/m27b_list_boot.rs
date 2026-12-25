//! List widget boot errors: each test boots a panel whose
//! one resource declares a bad list widget and asserts boot's message. Each case lives in its own
//! module, which its panel discovers alone.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// A 52-character slug: `{slug}_list` fits MCP's 64, `{slug}_list_widgets` (65) doesn't.
const LONG_SLUG: &str = "m27b_boot_list_widget_tools_with_a_very_long_slug_xx";

macro_rules! case {
    ($module:ident, $table:literal, |$o:ident| $options:block) => {
        #[allow(dead_code, reason = "each case places some of the widgets")]
        mod $module {
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = $table)]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn options($o: &mut Options<Self>) $options
            }

            #[backroom::widget(roles("admin"), reads(Row::id))]
            pub async fn count(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
                Ok(ValueCard::count(1))
            }

            /// Reads no column of `Row`.
            #[backroom::widget(roles("admin"))]
            pub async fn blind(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
                Ok(ValueCard::count(2))
            }

            #[backroom::widget(roles("admin"), reads(Row::id), filters("period"))]
            pub async fn filtered(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
                Ok(ValueCard::count(3))
            }

            /// A record widget (`{slug}_widgets`).
            #[backroom::widget(record(Row::title), roles("admin"))]
            pub async fn tile(_: &AdminContext, _: Picked<'_, Row>, _: WidgetQuery) -> backroom::Result<ValueCard> {
                Ok(ValueCard::count(4))
            }
        }
    };
}

case!(good, "m27b_boot_good", |o| {
    o.list_widget(count).sync_list();
    o.list_widget(blind);
});
case!(twice, "m27b_boot_twice", |o| {
    o.list_widget(count);
    o.list_widget(count).sync_list();
});
case!(blind_sync, "m27b_boot_blind", |o| {
    o.list_widget(blind).sync_list();
});
case!(boarded, "m27b_boot_boarded", |o| {
    o.list_widget(filtered);
});
case!(long, "m27b_boot_long", |o| {
    o.slug(super::LONG_SLUG);
    o.list_widget(count);
});
// `tally_list_widgets` from the list widget, and from `tally_list`'s record widgets.
case!(tally, "m27b_boot_tally", |o| {
    o.slug("tally");
    o.list_widget(count);
});
case!(tally_list, "m27b_boot_tally_list", |o| {
    o.slug("tally_list");
    o.widget(tile);
});

fn application(modules: &[&'static str]) -> ApplicationBuilder {
    let mut panel = BackroomPanel::new("m27b-boot").admin_roles(["admin"]);
    for module in modules {
        panel = panel.discover(*module);
    }
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn assert_refused(modules: &[&'static str], expected: &[&str]) {
    let error = application(modules)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    for part in expected {
        assert!(error.contains(part), "expected `{part}` in: {error}");
    }
}

#[laravel::test]
async fn good_list_widgets_boot() {
    application(&[concat!(module_path!(), "::good")])
        .create()
        .boot()
        .await
        .expect("boots");
}

#[laravel::test]
async fn an_id_is_used_once_per_list() {
    assert_refused(
        &[concat!(module_path!(), "::twice")],
        &["list widget `", ".count`", "used twice"],
    )
    .await;
}

#[laravel::test]
async fn a_synced_widget_reads_the_resources_model() {
    assert_refused(
        &[concat!(module_path!(), "::blind_sync")],
        &[".blind`", "doesn't read the resource's model"],
    )
    .await;
}

#[laravel::test]
async fn a_list_widget_reads_no_board_filters() {
    assert_refused(
        &[concat!(module_path!(), "::boarded")],
        &[".filtered`", "a list has none"],
    )
    .await;
}

#[laravel::test]
async fn the_list_widgets_tool_name_fits_mcp() {
    assert_refused(
        &[concat!(module_path!(), "::long")],
        &[&format!("`{LONG_SLUG}_list_widgets`"), "over 64 characters"],
    )
    .await;
}

#[laravel::test]
async fn the_list_widgets_tool_name_collides_like_any_tool() {
    assert_refused(
        &[
            concat!(module_path!(), "::tally"),
            concat!(module_path!(), "::tally_list"),
        ],
        &["`tally_list_widgets`", "collides"],
    )
    .await;
}
