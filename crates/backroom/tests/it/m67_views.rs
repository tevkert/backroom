use crate::common;
use backroom::{prelude::*, security::enforce};
use laravel::{
    model::{create, model},
    testing::prelude::*,
};
use serde_json::json;

mod good {
    use super::*;
    pub const MODULE: &str = module_path!();
    #[model(table = "m28b_products")]
    #[derive(Admin)]
    pub struct Product {
        pub id: i64,
        pub name: String,
        pub supplier_id: Option<i64>,
    }

    #[backroom::resource]
    impl ModelResource for Product {
        fn fields(f: &mut Fields<Self>) {
            f.field(Product::supplier_id).read_roles(["admin"]);
            f.computed("caps", (Product::name,), |(name,): (String,)| name.to_uppercase());
        }
        fn views() -> Views<Self> {
            views![
                View::new("compact", "Compact").list_columns((Product::name, Product::supplier_id, "caps")),
                View::new("hidden", "Hidden").list_columns(Product::supplier_id),
                View::new("private", "Private").roles(["admin"]),
                View::new("dependent", "Dependent").reads((Product::supplier_id,))
            ]
        }
        fn policy() -> Policy<Self> {
            Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
        }
        fn actions() -> Actions<Self> {
            actions![check_names, private_names, Header]
        }
    }

    #[backroom::action(
        read_only,
        roles("admin", "clerk"),
        show(row, bulk, view("compact", "private", "dependent"))
    )]
    async fn check_names(records: Targets<Product>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(records.keys().len().to_string()))
    }
    #[backroom::action(read_only, roles("admin", "clerk"), show(row, view("private")))]
    async fn private_names(records: Targets<Product>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(records.keys().len().to_string()))
    }

    fn app() -> Application {
        common::configure_with(common::panel().discover(module_path!())).create()
    }

    #[laravel::test(app=app)]
    async fn projects_columns_and_action_views(app: Application) {
        for (id, role) in [("user:1", "admin"), ("user:2", "clerk")] {
            let token = common::token(&app, id, ActorKind::Human, &[role]).await;
            let schema = app.get("/api/admin/v2/schema").token(&token).await.assert_ok().json();
            let resource = &schema["resources"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["slug"] == "products")
                .unwrap();
            let views = resource["views"].as_array().unwrap();
            let actions = resource["actions"].as_array().unwrap();
            let check = actions.iter().find(|a| a["name"] == "check_names").unwrap();
            assert_eq!(actions.iter().any(|a| a["name"] == "private_names"), role == "admin");
            if role == "admin" {
                assert_eq!(views[0]["list_columns"], json!(["name", "supplier_id", "caps"]));
                assert_eq!(check["views"], json!(["compact", "private", "dependent"]));
            } else {
                assert_eq!(views.len(), 2);
                assert_eq!(views[0]["list_columns"], json!(["name", "caps"]));
                assert!(views[1].get("list_columns").is_none());
                assert_eq!(check["views"], json!(["compact"]));
            }
        }
        let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
        let inspect = app
            .scope(async || {
                backroom::inspect::inspect(
                    &runtime,
                    "products",
                    Actor::new("user:1", ActorKind::Human).roles(["admin"]),
                )
                .await
            })
            .await
            .unwrap();
        assert!(inspect.to_string().contains("list_columns"));
    }

    #[laravel::test(app=app)]
    async fn validated_view_places_row_actions_without_restricting_execution(app: Application) {
        let id = app
            .scope(async || {
                create!(Product {
                    name: "Toy",
                    supplier_id: None::<i64>
                })
                .await
            })
            .await
            .unwrap()
            .id;
        let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
        let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
        let ctx = runtime.context(
            Actor::new("user:1", ActorKind::Human).roles(["admin"]),
            Surface::Api,
            "test",
        );
        for (view, expected) in [("", false), ("compact", true), ("hidden", false)] {
            let reply = app
                .get(format!("/api/admin/v2/resources/products?with=row_actions&view={view}"))
                .token(&token)
                .await
                .assert_ok()
                .json();
            let mut request = enforce::ListRequest::default();
            request.with_row_actions = true;
            if !view.is_empty() {
                request.view = Some(view.to_owned());
            }
            let list = app
                .scope(async || enforce::list(&runtime, &ctx, "products", request).await)
                .await
                .unwrap();
            for actions in [&reply["row_actions"], &json!(list.row_actions)] {
                assert_eq!(
                    actions[id.to_string()].get("check_names").is_some(),
                    expected,
                    "{actions}"
                );
                assert!(actions[id.to_string()].get("private_names").is_none());
            }
        }
        let out = app
            .post("/api/admin/v2/resources/products/actions/check_names")
            .json(json!({"target_ids":[id],"input":{}}))
            .token(&token)
            .await;
        out.assert_status(200);

        // Only admins see the private view. The action itself also admits clerks.
        let clerk = common::token(&app, "user:2", ActorKind::Human, &["clerk"]).await;
        let ran = app
            .post("/api/admin/v2/resources/products/actions/private_names")
            .json(json!({"target_ids":[id],"input":{}}))
            .token(&clerk)
            .await;
        ran.assert_status(200);
        assert_eq!(ran.json()["message"], "1");
    }
}
mod bad {
    use super::*;
    pub const MODULE: &str = module_path!();
    #[model(table = "m28b_products")]
    #[derive(Admin)]
    pub struct Bad {
        pub id: i64,
        #[serde(skip)]
        pub name: Option<laravel::hash::PasswordHash>,
    }
    #[backroom::resource]
    impl ModelResource for Bad {
        fn fields(f: &mut Fields<Self>) {
            f.field(Bad::name).password();
        }
        fn views() -> Views<Self> {
            views![
                View::new("unknown", "Unknown").list_columns("missing"),
                View::new("duplicate", "Duplicate").list_columns((Bad::id, Bad::id)),
                View::new("secret", "Secret").list_columns(Bad::name),
                View::new("empty", "Empty").list_columns(Empty)
            ]
        }
        fn actions() -> Actions<Self> {
            actions![broken]
        }
    }
    #[backroom::action(read_only, roles("admin"), show(row, view("unregistered")))]
    async fn broken(records: Targets<Bad>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(records.keys().len().to_string()))
    }
    struct Empty;
    impl backroom::model_resource::IntoListColumns<Bad> for Empty {
        fn list_names(self) -> Vec<&'static str> {
            vec![]
        }
    }
}

#[laravel::test]
async fn refuses_invalid_view_columns_and_action_names() {
    let msg = common::configure_with(common::panel().discover(bad::MODULE))
        .create()
        .boot()
        .await
        .expect_err("bad declarations")
        .to_string();
    for word in [
        "unknown list column `missing`",
        "duplicate",
        "secret",
        "empty",
        "unregistered",
    ] {
        assert!(msg.contains(word), "{msg}");
    }
}

struct Header;
impl backroom::ModelAction<good::Product> for Header {}
impl Action for Header {
    type Input = NoInput;
    fn name(&self) -> &'static str {
        "header"
    }
    fn label(&self) -> &'static str {
        "Header"
    }
    fn description(&self) -> &'static str {
        "A standalone action"
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn target(&self) -> ActionTarget {
        ActionTarget::Standalone
    }
    fn placement_views(&self) -> &'static [&'static str] {
        &["compact"]
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        unreachable!()
    }
}

#[laravel::test]
async fn page_header_has_no_active_view() {
    for page in [
        Page::new("header", "Header").standalone_action(Header),
        Page::new("group", "Group").action_group_of::<good::Product>("Tools", ["header"]),
    ] {
        let panel = common::panel().discover(good::MODULE).page(page);
        let error = common::configure_with(panel)
            .create()
            .boot()
            .await
            .expect_err("view-scoped page action")
            .to_string();
        assert!(error.contains("cannot be restricted to a view"), "{error}");
    }
}
