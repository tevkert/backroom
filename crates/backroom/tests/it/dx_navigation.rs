//! DX polish on the wire: navigation weights on resources, pages and nav links (`nav_order`, only
//! when not `0`), and the dashboard title (`dashboard.title`, only when set, trimmed, and in the
//! language catalog).

use crate::common;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Two resources in one group: shelves (`shelfs`) move up, bins keep the default.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m28b_tags")]
    #[derive(Admin)]
    pub struct Shelf {
        pub id: i64,
        pub slug: String,
    }

    #[backroom::resource]
    impl ModelResource for Shelf {
        fn options(o: &mut Options<Self>) {
            o.group("Stock").nav_order(-10);
        }
    }

    #[model(table = "dx_employees")]
    #[derive(Admin)]
    pub struct Bin {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Bin {
        fn options(o: &mut Options<Self>) {
            o.group("Stock");
        }
    }

    #[backroom::widget(roles("admin"))]
    pub async fn tile(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }
}

struct Rack {
    store: ModelStore<common::Article>,
}

impl Rack {
    fn fields() -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
        ]
    }

    fn new() -> Self {
        Self {
            store: ModelStore::read_only(Self::fields()),
        }
    }
}

impl Resource for Rack {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "racks"
    }
    fn label(&self) -> &'static str {
        "Rack"
    }
    fn plural_label(&self) -> &'static str {
        "Racks"
    }
    fn group(&self) -> Option<&'static str> {
        Some("Stock")
    }
    fn nav_order(&self) -> i32 {
        5
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(fx::MODULE)
        .resource(Rack::new())
        .page(
            Page::new("counts", "Counts")
                .group("Stock")
                .nav_order(-20)
                .widget(fx::tile),
        )
        .page(Page::new("audit", "Audit").group("Stock").widget(fx::tile))
        .nav(NavLink::path("Horizon", "/horizon").group("Stock").nav_order(7))
        .nav(NavLink::path("Docs", "/docs").group("Stock"))
}

fn app() -> Application {
    common::configure_with(panel().dashboard_title("  Operations  ")).create()
}

fn plain_app() -> Application {
    common::configure_with(panel()).create()
}

async fn schema(app: &Application) -> Value {
    let token = common::token(app, "user:admin", ActorKind::Human, &["admin"]).await;
    let response = app.get("/api/admin/v2/schema").token(&token).await;
    response.assert_ok();
    response.json()
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .expect("a list")
        .iter()
        .find(|item| item[key] == value)
        .unwrap_or_else(|| panic!("no {key} {value} in {list}"))
}

#[laravel::test(app = app)]
async fn nav_weights_are_on_the_wire_only_when_set(app: Application) {
    let schema = schema(&app).await;
    assert_eq!(find(&schema["resources"], "slug", "shelfs")["nav_order"], json!(-10));
    assert_eq!(find(&schema["resources"], "slug", "racks")["nav_order"], json!(5));
    assert!(find(&schema["resources"], "slug", "bins").get("nav_order").is_none());
    assert!(
        find(&schema["resources"], "slug", "articles")
            .get("nav_order")
            .is_none()
    );
    assert_eq!(find(&schema["pages"], "id", "counts")["nav_order"], json!(-20));
    assert!(find(&schema["pages"], "id", "audit").get("nav_order").is_none());
    assert_eq!(find(&schema["nav"], "label", "Horizon")["nav_order"], json!(7));
    assert!(find(&schema["nav"], "label", "Docs").get("nav_order").is_none());
}

#[laravel::test(app = app)]
async fn the_dashboard_title_is_trimmed_on_the_wire_and_in_the_catalog(app: Application) {
    let schema = schema(&app).await;
    assert_eq!(schema["dashboard"]["title"], "Operations");
    let texts = common::lang_export(&app, "de").await;
    assert_eq!(texts["Operations"], "", "{texts}");
}

#[laravel::test(app = plain_app)]
async fn a_panel_without_a_dashboard_title_keeps_its_manifest(app: Application) {
    let schema = schema(&app).await;
    assert!(schema["dashboard"].get("title").is_none(), "{}", schema["dashboard"]);
}
