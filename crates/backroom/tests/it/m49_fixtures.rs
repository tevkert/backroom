//! Headless panels: the panels and resources these tests share. `ops` has no web path, only a
//! Bearer API and MCP; `main` is the usual web panel (`common::panel()`) beside it.

use crate::common;

use backroom::Minted;
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub const OPS_API: &str = "/api/ops/v2";
pub const OPS_MCP: &str = "/api/ops/mcp";
pub const MAIN_API: &str = "/api/admin/v2";

/// The models, resources and actions both panels discover.
pub mod fixture {
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, join_row, model};
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "m15_tickets")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        pub title: String,
        pub team: String,
        pub parent: Option<i64>,
        pub site: String,
        pub secret: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    fn outside(_: &AdminContext, parcel: Picked<'_, Parcel>) -> Option<Link> {
        Some(Link::external(format!(
            "https://track.example.com/{}",
            parcel.get(Parcel::title)?
        )))
    }

    fn team_list(_: &AdminContext, parcel: Picked<'_, Parcel>) -> Option<Link> {
        Some(Link::list::<Parcel>(field(Parcel::team).eq(parcel.get(Parcel::team)?)))
    }

    fn parent_record(_: &AdminContext, parcel: Picked<'_, Parcel>) -> Option<Link> {
        Some(Link::record::<Parcel>(parcel.get(Parcel::parent)??))
    }

    #[backroom::resource]
    impl ModelResource for Parcel {
        fn options(o: &mut Options<Self>) {
            o.slug("parcels");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Parcel::id);
            f.field(Parcel::title).link(outside, Parcel::title);
            f.field(Parcel::team).filterable(true).link(team_list, Parcel::team);
            f.field(Parcel::parent).link(parent_record, Parcel::parent);
            f.field(Parcel::site);
            f.field(Parcel::secret);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![
                ship, ship_later, scrap, peek, review, track, wiki, intake, inbound, export
            ]
        }
    }

    /// Ships one parcel: a record link and the record it ran on.
    #[backroom::action(mutating, roles("admin"))]
    async fn ship(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        let key = parcel.key();
        Ok(ActionResponse::message("Shipped.")
            .visit("parcels", key)
            .open(Link::record::<Parcel>(key)))
    }

    /// Ships one parcel in the background: a list link.
    #[backroom::action(mutating, roles("admin"), queued)]
    async fn ship_later(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        let _ = parcel.key();
        Ok(ActionResponse::message("Shipped later.").open(Link::list::<Parcel>(field(Parcel::team).eq("ops"))))
    }

    /// Scraps parcels: destructive.
    #[backroom::action(destructive, roles("admin"))]
    async fn scrap(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(format!("{} scrapped", parcels.keys().len())))
    }

    /// Looks at a parcel: read-only.
    #[backroom::action(read_only, roles("admin"))]
    async fn peek(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(format!("Parcel {}", parcel.key())))
    }

    /// Reviews a parcel once an admin approves: an organizational approval.
    #[backroom::action(mutating, roles("admin"), approval(by("admin")))]
    async fn review(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        let key = parcel.key();
        Ok(ActionResponse::message("Reviewed.")
            .visit("parcels", key)
            .open(Link::record::<Parcel>(key)))
    }

    /// An external link.
    #[backroom::action(read_only, roles("admin"))]
    async fn track(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Tracking.")
            .open(Link::external(format!("https://track.example.com/{}", parcel.key()))))
    }

    /// An app path.
    #[backroom::action(read_only, roles("admin"))]
    async fn wiki(parcel: One<Parcel>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Wiki.").open(Link::path(format!("/wiki/{}", parcel.key()))))
    }

    /// Replaces the parcels with a CSV the caller uploaded: destructive.
    #[backroom::action(
        destructive,
        roles("admin"),
        standalone(Parcel),
        uploads(file = ActionUpload::new(Accept::text(["csv"])))
    )]
    async fn intake(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
        let bytes = file.bytes(ctx).await?;
        Ok(ActionResponse::message(format!("{} bytes", bytes.len())))
    }

    /// Reads a CSV the caller uploaded, once an admin approves.
    #[backroom::action(
        mutating,
        roles("admin"),
        standalone(Parcel),
        approval(by("admin")),
        uploads(file = ActionUpload::new(Accept::text(["csv"])))
    )]
    async fn inbound(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
        let bytes = file.bytes(ctx).await?;
        Ok(ActionResponse::message(format!("{} bytes", bytes.len())))
    }

    /// The parcels as a file to download.
    #[backroom::action(read_only, roles("admin"), standalone(Parcel))]
    async fn export(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
        let staged = ctx
            .stage_artifact("parcels.csv", "text/csv", b"title\n".to_vec())
            .await?;
        Ok(ActionResponse::message("Exported.").artifact(staged))
    }

    /// A page action that can't be undone.
    #[backroom::action(standalone, destructive, roles("admin"))]
    pub async fn reset() -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Reset."))
    }

    /// Orders that move to trash: a soft delete.
    #[model(table = "m13_orders")]
    #[derive(Admin)]
    pub struct Bin {
        pub id: i64,
        pub number: String,
        pub status: String,
        pub vendor_id: Option<i64>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Bin {
        fn options(o: &mut Options<Self>) {
            o.slug("bins");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Bin::id);
            f.field(Bin::number);
            f.field(Bin::status);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// A mark, linked from racks and hoppers.
    #[model(table = "m16_marks")]
    #[derive(Admin)]
    pub struct Mark {
        pub id: i64,
        pub name: String,
        pub team: String,
        pub shared: bool,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Mark {
        fn options(o: &mut Options<Self>) {
            o.slug("marks");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Mark::id);
            f.field(Mark::name);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// A rack whose `marks` join row holds data (`slot`), with no approval rule: under `Standard`, an
    /// agent's detach from `marks` needs its owner's confirmation, one from `tags` doesn't.
    #[model(table = "m16_racks")]
    #[derive(Admin)]
    pub struct Rack {
        pub id: i64,
        pub title: String,
        #[belongs_to_many]
        pub marks: BelongsToMany<Mark, Racking>,
        /// A join table that holds only the two keys.
        #[belongs_to_many(table = "mark_tray", foreign_join_key = "tray_id")]
        pub tags: BelongsToMany<Mark>,
    }

    #[join_row(table = "mark_rack")]
    pub struct Racking {
        #[default]
        pub slot: i32,
    }

    #[backroom::resource]
    impl ModelResource for Rack {
        fn options(o: &mut Options<Self>) {
            o.slug("racks");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Rack::id);
            f.field(Rack::title);
            f.many(Rack::marks).write_roles(["admin"]).no_approval();
            f.many(Rack::tags).write_roles(["admin"]).no_approval();
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// A hopper whose detach waits for an admin (an organizational approval).
    #[model(table = "m16_hoppers")]
    #[derive(Admin)]
    pub struct Hopper {
        pub id: i64,
        pub title: String,
        #[belongs_to_many]
        pub marks: BelongsToMany<Mark, Slotting>,
    }

    #[join_row(table = "hopper_mark")]
    pub struct Slotting {
        #[default]
        pub slot: i32,
    }

    #[backroom::resource]
    impl ModelResource for Hopper {
        fn options(o: &mut Options<Self>) {
            o.slug("hoppers");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Hopper::id);
            f.field(Hopper::title);
            f.many(Hopper::marks)
                .write_roles(["admin"])
                .approval(ApprovalRule::by(["admin"]));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

pub use fixture::Parcel;

/// The headless panel `ops`: its own Bearer API and MCP, no web path.
pub fn ops() -> BackroomPanel {
    BackroomPanel::new("Operations")
        .id("ops")
        .no_web()
        .api(OPS_API)
        .mcp(OPS_MCP)
        .admin_roles(["admin"])
        .discover(fixture::MODULE)
        .page(Page::new("desk", "Desk").standalone_action(fixture::reset))
}

/// Marks 1 and 2 on rack 1 and on hopper 1.
pub async fn seed_marks(app: &Application) {
    use laravel::db::Values;
    app.scope(async || {
        let mark = |id: i64, name: &str| {
            Values::new()
                .set("id", id)
                .set("name", name.to_owned())
                .set("team", "a".to_owned())
                .set("shared", false)
                .set("deleted_at", None::<laravel::time::Timestamp>)
        };
        common::insert_rows("m16_marks", vec![mark(1, "a1"), mark(2, "a2")]).await?;
        let titled = |title: &str| Values::new().set("id", 1_i64).set("title", title.to_owned());
        common::insert_rows("m16_racks", vec![titled("Rack")]).await?;
        common::insert_rows("m16_hoppers", vec![titled("Hopper")]).await?;
        common::sync_ids(&["m16_marks", "m16_racks", "m16_hoppers"]).await?;
        let link = |parent: &str, mark: i64| Values::new().set(parent, 1_i64).set("mark_id", mark);
        common::insert_rows("mark_rack", vec![link("rack_id", 1), link("rack_id", 2)]).await?;
        common::insert_rows("hopper_mark", vec![link("hopper_id", 1), link("hopper_id", 2)]).await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("marks seeded");
}

/// `ops` with a web path `web` (the same panel before or after a redeploy).
pub fn ops_at(web: &str) -> BackroomPanel {
    ops().web_path(web)
}

/// The web panel `main`, discovering the same resources.
pub fn main() -> BackroomPanel {
    common::panel().discover(fixture::MODULE)
}

/// The app: `main` (web) and `ops` (headless).
pub fn mixed() -> Application {
    common::configure_panels(vec![main(), ops()]).create()
}

/// The app with `ops` alone.
pub fn alone() -> Application {
    common::configure_panels(vec![ops()]).create()
}

/// A Bearer token on `panel` for a person with `roles` (a `users` row too).
pub async fn token_on(app: &Application, panel: &'static str, actor_id: &str, roles: &[&str]) -> String {
    common::ensure_token_user(app, actor_id, ActorKind::Human, roles).await;
    let request = MintRequest::new(format!("{actor_id} on {panel}"), ActorKind::Human)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    app.scope(async move || tokens::mint_trusted_on(panel, "test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// An agent's token on `panel` with `roles`.
pub async fn agent_on(app: &Application, panel: &'static str, actor_id: &str, roles: &[&str]) -> String {
    let request = common::token_request(app, actor_id, ActorKind::Agent, roles).await;
    app.scope(async move || tokens::mint_trusted_on(panel, "test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// A delegated token on `panel` for person `user` (an admin) in `mode`.
pub async fn delegated(app: &Application, panel: &'static str, user: i64, label: &str, mode: AccessMode) -> Minted {
    let token = Token::delegated(user, label).roles(["admin"]).mode(mode);
    app.scope(async move || backroom::panel_named(panel).await?.mint(token).await)
        .await
        .expect("minted")
}

/// A parcel row.
pub async fn parcel(app: &Application, title: &str, team: &str, parent: Option<i64>) -> i64 {
    let (title, team) = (title.to_owned(), team.to_owned());
    app.scope(async move || {
        laravel::model::create!(Parcel {
            title: title.as_str(),
            team: team.as_str(),
            parent: parent,
            site: "s1",
            secret: "k1",
        })
        .await
    })
    .await
    .expect("parcel created")
    .id
}

/// `POST {api}/resources/parcels/actions/{action}` on `target`.
pub async fn run(app: &Application, api: &str, raw: &str, action: &str, target: i64) -> laravel::testing::TestResponse {
    app.post(format!("{api}/resources/parcels/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": [target.to_string()] }))
        .await
}

/// `count(*)` of `table`.
pub async fn rows(app: &Application, table: &str) -> i64 {
    common::count_sql(app, format!("SELECT COUNT(*) FROM {table}")).await
}

/// The MCP tools `raw` may use on `path`.
pub async fn mcp_tools(app: &Application, path: &str, raw: &str) -> Vec<Value> {
    let response = app
        .post(path)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(response.status(), 200, "{}", response.text());
    response.json()["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Calls MCP tool `name` on `path`; its structured result (or the error envelope).
pub async fn mcp_call(app: &Application, path: &str, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post(path)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(response.status(), 200, "{}", response.text());
    let result = response.json()["result"].clone();
    if let Some(structured) = result.get("structuredContent").filter(|value| !value.is_null()) {
        return structured.clone();
    }
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// The tool named `name` among `tools`.
pub fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools.iter().find(|tool| tool["name"] == name).unwrap_or_else(|| {
        panic!(
            "no tool {name} among {:?}",
            tools.iter().map(|t| &t["name"]).collect::<Vec<_>>()
        )
    })
}

/// A multipart upload form: `resource`, `field`, then the file `name`.
pub fn upload_form(resource: &str, field: &str, name: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    const BOUNDARY: &str = "m49-boundary";
    let mut body = Vec::new();
    for (key, value) in [("resource", resource), ("field", field)] {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}
