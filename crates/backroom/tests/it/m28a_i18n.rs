//! `AdminContext::t` and `localized` widgets.

use crate::common;

use backroom::prelude::*;
use backroom::testing;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

/// A record widget may be `localized` too.
#[model(table = "m28a_members")]
#[derive(Admin)]
pub struct Shelf {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Shelf {
    fn options(o: &mut Options<Self>) {
        o.slug("shelves").widget(shelf_card);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::widget(record(Shelf::name), roles("admin"), localized)]
async fn shelf_card(ctx: &AdminContext, _: Picked<'_, Shelf>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1).label(ctx.t("Open tasks")))
}

/// Russian, where an app entry's translation is a kernel word (`Other`) and another's is a third
/// entry's English (`Closed`); and backroom's comparison phrase with its CLDR forms.
const RU: &str = r#"{
  "backroom.chart.vs_previous_days": {
    "one": "к предыдущему :count дню",
    "few": "к предыдущим :count дням",
    "many": "к предыдущим :count дням",
    "other": "к предыдущим :count дня"
  },
  "Open tasks": "Открытые задачи",
  "Closed": "Other",
  "Archive": "Closed",
  "Board": "Доска"
}"#;

/// Written in the viewer's language: the SPA shows its data as sent.
#[backroom::widget(roles("admin"), localized, ranges(Days(14), Days(21)), default_range(Days(14)))]
async fn open_tasks(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let compare = q.range().map(|range| range.compare_label_for(ctx)).unwrap_or_default();
    Ok(ValueCard::count(7)
        .label(ctx.t("Open tasks"))
        .compare_with(Num::Int(5), compare))
}

/// Labels whose translations are a kernel word and another entry's English.
#[backroom::widget(roles("admin"), localized)]
async fn shelves(ctx: &AdminContext, _: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new()
        .entry(ctx.t("Closed"), 1, None)
        .entry(ctx.t("Archive"), 2, None)
        .entry(ctx.t("Board"), 3, None)
        .entry(ctx.t("Untranslated"), 4, None))
}

/// Cached, so each language needs its own entry.
#[backroom::widget(roles("admin"), localized, cache_for = "5m")]
async fn cached_tasks(ctx: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(7).label(ctx.t("Open tasks")))
}

/// English for the SPA to look up, as before.
#[backroom::widget(roles("admin"))]
async fn plain(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1).label("Open tasks"))
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .language("ru")
            .translations(common::lang(&[("ru.json", RU)]))
            .dashboard(|d| {
                d.widget(open_tasks)
                    .widget(shelves)
                    .widget(plain)
                    .widget(cached_tasks)
                    .rest()
            }),
    )
    .create()
}

fn admin() -> Actor {
    Actor::human("user:admin").roles(["admin"])
}

/// The items `ids` in `locale`, as their JSON envelopes.
async fn items(app: &Application, locale: &str, asks: &[(&'static str, Option<&'static str>)]) -> Vec<Value> {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let (locale, asks) = (locale.to_owned(), asks.to_vec());
    app.scope(async move || {
        let ctx = testing::localized(rt.context(admin(), Surface::Web, "trace"), &locale);
        let mut out = Vec::new();
        for (id, range) in asks {
            let item = backroom::widget::resolve_one(&rt, &ctx, id, range).await?;
            out.push(serde_json::to_value(item).expect("an envelope"));
        }
        Ok::<_, BackroomError>(out)
    })
    .await
    .expect("resolved")
}

#[laravel::test(app = app)]
async fn a_localized_widget_writes_the_viewers_language_and_says_so(app: Application) {
    let asks = [
        ("open-tasks", None),
        ("open-tasks", Some("21d")),
        ("shelves", None),
        ("plain", None),
    ];
    let ru = items(&app, "ru", &asks).await;
    assert_eq!(ru[0]["localized"], true, "{}", ru[0]);
    assert_eq!(ru[0]["data"]["label"], "Открытые задачи");
    // backroom's comparison phrase, in the CLDR form of the count (14: many, 21: one).
    assert_eq!(ru[0]["data"]["compare"]["label"], "к предыдущим 14 дням");
    assert_eq!(ru[1]["data"]["compare"]["label"], "к предыдущему 21 дню");
    // Sent as written: the SPA looks nothing up, so a translation that is a kernel word or
    // another entry's English stays what the catalog says.
    let labels: Vec<&str> = ru[2]["data"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|entry| entry["label"].as_str())
        .collect();
    assert_eq!(labels, ["Other", "Closed", "Доска", "Untranslated"]);
    // An item that doesn't declare it carries no flag, and its English for the SPA.
    assert!(ru[3].get("localized").is_none(), "{}", ru[3]);
    assert_eq!(ru[3]["data"]["label"], "Open tasks");

    // English: the English, and the same flag.
    let en = items(&app, "en", &asks).await;
    assert_eq!(en[0]["localized"], true);
    assert_eq!(en[0]["data"]["label"], "Open tasks");
    assert_eq!(en[0]["data"]["compare"]["label"], "vs previous 14 days");
    assert_eq!(en[1]["data"]["compare"]["label"], "vs previous 21 days");
}

#[laravel::test(app = app)]
async fn a_context_without_a_catalog_returns_the_english(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        // Built by hand: no panel languages, so even `ru` reads English.
        let container = rt.container().clone();
        let by_hand = testing::localized(AdminContext::new(admin(), Surface::Web, container, "t"), "ru");
        assert_eq!(&*by_hand.t("Open tasks"), "Open tasks");
        assert_eq!(Range::Days(14).compare_label_for(&by_hand), "vs previous 14 days");
        // An unknown locale has no catalog either.
        let unknown = testing::localized(rt.context(admin(), Surface::Web, "t"), "de");
        assert_eq!(unknown.t("Open tasks").to_string(), "Open tasks");
        // The panel's context in Russian: a string entry, an object's label, and `Into<String>`.
        let ru = testing::localized(rt.context(admin(), Surface::Web, "t"), "ru");
        assert_eq!(ru.t("Open tasks").as_ref(), "Открытые задачи");
        let label: String = ru.t("Board").into();
        assert_eq!(label, "Доска");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("checked");
}

#[laravel::test(app = app)]
async fn a_localized_record_widget_says_so(app: Application) {
    let id = app
        .scope(async || {
            common::insert_rows("m28a_members", vec![Values::new().set("name", "Top")]).await?;
            laravel::db::table("m28a_members").max::<i64>("id").await
        })
        .await
        .expect("a shelf")
        .expect("an id");
    let raw = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let response = app
        .get(format!("{API}/resources/shelves/records/{id}/widgets/shelf-card"))
        .token(&raw)
        .await;
    response.assert_ok();
    let item = response.json()["data"].clone();
    assert_eq!(item["localized"], true, "{item}");
    assert_eq!(item["data"]["label"], "Open tasks", "a token reads English");
}

/// A cached localized widget keeps one entry per language, so a Russian
/// read never serves the English one and back.
#[laravel::test(app = app)]
async fn a_cached_localized_widget_caches_each_language_apart(app: Application) {
    let asks = [("cached-tasks", None)];
    let ru = items(&app, "ru", &asks).await;
    assert_eq!(ru[0]["data"]["label"], "Открытые задачи", "{}", ru[0]);
    let en = items(&app, "en", &asks).await;
    assert_eq!(en[0]["data"]["label"], "Open tasks", "{}", en[0]);
    assert_eq!(en[0]["cached"], false, "not the Russian entry: {}", en[0]);
    let again = items(&app, "ru", &asks).await;
    assert_eq!(again[0]["data"]["label"], "Открытые задачи", "{}", again[0]);
    assert_eq!(again[0]["cached"], true, "served from the Russian entry: {}", again[0]);
}
