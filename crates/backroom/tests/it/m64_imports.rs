//! End-to-end import checks, saved tickets and versioned downloads.
use crate::{
    common,
    m39_fixtures::{self as fx, API, admin, checked_on, clerk, commit_on, fake_local, id},
};
use backroom::{
    import::{ImportFormat, ImportModes},
    prelude::*,
    testing::import_scan,
};
use laravel::testing::MakesConsoleRequests;
use laravel::{
    db::{Values, col},
    model::{BelongsTo, model},
    testing::prelude::*,
};
use serde_json::{Value, json};

#[model(table = "m28b_cities")]
#[derive(Admin)]
pub struct City {
    pub id: i64,
    pub name: String,
    pub country_id: i64,
}

#[backroom::resource]
impl ModelResource for City {
    fn fields(f: &mut Fields<Self>) {
        f.field(City::name)
            .read_roles(["admin", "clerk", "get_only", "list_only"]);
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["clerk"], Ops::READ, field(City::country_id).eq(1))
            .allow(["lister", "list_only"], Ops::LIST)
            .allow(["get_only"], Ops::GET)
    }
}

#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct Delivery {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
}

#[backroom::resource]
impl ModelResource for Delivery {
    fn options(o: &mut Options<Self>) {
        o.slug("deliveries");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT)
                .alias(Delivery::id, ["ID", "Order #"])
                .alias(Delivery::city_id, ["Product"])
                .resolve(Delivery::city_id, City::name)
                .alias("city_id.name", ["Product SKU"])
                .chunk(10);
        });
    }
    fn fields(f: &mut Fields<Self>) {
        let roles = ["admin", "clerk", "lister", "get_only", "list_only"];
        f.field(Delivery::id);
        f.field(Delivery::r#ref);
        f.field(Delivery::country_id);
        f.field(Delivery::city_id).read_roles(roles).write_roles(roles);
    }
    async fn before_save(_: &AdminContext, _: &mut Save<'_, Self>) -> backroom::BackroomResult<()> {
        Ok(())
    }
    fn policy() -> Policy<Self> {
        Policy::admins().allow(
            ["clerk", "lister", "get_only", "list_only", "blind"],
            Ops::READ | Ops::WRITE,
        )
    }
}

#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct Regional {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
}
#[backroom::resource]
impl ModelResource for Regional {
    fn options(o: &mut Options<Self>) {
        o.slug("regional");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPDATE)
                .resolve(Regional::city_id, City::name)
                .approval_above(3, ["admin", "review"]);
        });
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Regional::city_id)
            .scoped_by(Regional::country_id, City::country_id);
    }
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["review"], Ops::READ)
    }
}
fn app() -> Application {
    common::configure_with(fx::panel().discover(module_path!())).create()
}

async fn cities(app: &Application) {
    app.scope(async || {
        common::insert_rows(
            "m28b_cities",
            [
                (17, "Oak", 1),
                (18, "17", 1),
                (19, "Twin", 1),
                (20, "Twin", 2),
                (21, "Été", 1),
            ]
            .into_iter()
            .map(|(id, name, country)| {
                Values::new()
                    .set("id", id as i64)
                    .set("name", name.to_owned())
                    .set("country_id", country as i64)
            })
            .collect(),
        )
        .await
    })
    .await
    .unwrap();
}

async fn check(app: &Application, user: &str, file: &str) -> Value {
    checked_on(
        app,
        user,
        "deliveries",
        "orders.csv",
        file.as_bytes(),
        json!({"mode":"create"}),
    )
    .await
}

async fn download(app: &Application, user: &str, path: &str) -> String {
    let response = app.get(format!("{API}/resources/{path}")).token(user).await;
    assert_eq!(response.status(), 200, "{}", response.text());
    response.text()
}

#[laravel::test(app=app)]
async fn templates(app: Application) {
    let admin = admin(&app).await;
    let lister = common::token(&app, "user:2", ActorKind::Human, &["lister"]).await;
    let template = app
        .get(format!("{API}/resources/deliveries/import-template?mode=create"))
        .token(&admin)
        .await;
    assert_eq!(template.header("content-type"), Some("text/csv; charset=utf-8"));
    assert_eq!(template.header("cache-control"), Some("no-store"));
    assert!(
        template
            .header("content-disposition")
            .unwrap()
            .contains("deliveries-create.csv")
    );
    let create = template.text();
    assert_eq!(create, "ref,country_id,Product SKU\n");
    for mode in ["update", "upsert"] {
        assert_eq!(
            download(&app, &admin, &format!("deliveries/import-template?mode={mode}")).await,
            "ID,_version,ref,country_id,Product SKU\n"
        );
    }
    assert_eq!(
        download(&app, &lister, "deliveries/import-template?mode=create").await,
        "ref,country_id,Product\n"
    );
    assert!(
        download(&app, &admin, "regional/import-template?mode=update")
            .await
            .contains("city_id.name")
    );
    for params in ["", "mode=bad", "mode=create&mode=update"] {
        assert_eq!(
            app.get(format!("{API}/resources/deliveries/import-template?{params}"))
                .token(&admin)
                .await
                .status(),
            422
        );
    }
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert!(schema.to_string().contains("csv_template_modes"), "{schema}");
    let spec = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    spec.assert_successful();
    let doc: Value = serde_json::from_str(spec.output()).unwrap();
    let paths = &doc["paths"];
    let template = &paths["/resources/regional/import-template"]["get"];
    assert_eq!(
        template["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "mode")
            .unwrap()["schema"]["enum"],
        json!(["create", "update"])
    );
    assert!(template["responses"]["200"]["content"]["text/csv"].is_object());
    assert!(paths.get("/resources/by_code/import-template").is_none());
    let readonly = app
        .command("backroom:openapi --surface api --kind human --role admin --read-only")
        .await;
    readonly.assert_successful();
    let doc: Value = serde_json::from_str(readonly.output()).unwrap();
    assert!(doc["paths"].get("/resources/deliveries/import-template").is_none());
    let _disk = fake_local(&app).await;
    cities(&app).await;
    let run = check(&app, &admin, &format!("{create}one,1,Oak\n")).await;
    assert_eq!(run["result"]["data"]["would_create"], 1, "{run}");
}

#[laravel::test(app=app)]
async fn aliases(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let raw = check(&app, &user, "ref,Product\nold,17\n").await;
    let run = commit_on(&app, &user, "deliveries", id(&raw)).await;
    assert_eq!(run["result"]["data"]["created"], 1, "{run}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m28b_deliveries WHERE city_id=17").await,
        1
    );
    let lookup = check(&app, &user, "ref, pRoDuCt sKu \nnew,17\nbad,Missing\ntwin,Twin\n").await;
    let report = &lookup["result"]["data"];
    assert_eq!(report["would_create"], 1, "{lookup}");
    assert_eq!(report["mappings"][1]["lookup"], "name");
    for (i, code) in ["not_found", "ambiguous"].into_iter().enumerate() {
        assert_eq!(report["sample_errors"][i]["field"], "city_id.name");
        assert_eq!(report["sample_errors"][i]["code"], code);
    }
    let artifact = app
        .get(format!("{API}/runs/{}/artifact", id(&lookup)))
        .token(&user)
        .await
        .text();
    assert!(
        artifact.contains(" pRoDuCt sKu ") && artifact.contains("city_id.name,not_found"),
        "{artifact}"
    );
    let run = commit_on(&app, &user, "deliveries", id(&lookup)).await;
    assert_eq!(run["result"]["data"]["created"], 1, "{run}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m28b_deliveries WHERE city_id=18").await,
        1
    );
    let mapped = checked_on(
        &app,
        &user,
        "deliveries",
        "orders.jsonl",
        br#"{"ref":"a","Product":"Missing"}"#,
        json!({"mode":"create","columns":{"Product":"city_id.name"}}),
    )
    .await;
    assert_eq!(
        mapped["result"]["data"]["sample_errors"][0]["field"], "city_id.name",
        "{mapped}"
    );
    for (name, file) in [
        ("a.csv", "ref,Product,Product SKU\nx,17,17\n"),
        ("a.jsonl", r#"{"ref":"x","Product":17,"city_id.name":"Oak"}"#),
    ] {
        let duplicate = checked_on(
            &app,
            &user,
            "deliveries",
            name,
            file.as_bytes(),
            json!({"mode":"create"}),
        )
        .await;
        assert_eq!(duplicate["status"], "failed", "{duplicate}");
    }
}

#[laravel::test(app=app)]
async fn resolver_scope(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let scoped = checked_on(
        &app,
        &user,
        "regional",
        "a.csv",
        b"ref,country_id,city_id.name\na,1,Twin\nb,2,Twin\nc,,Twin\n",
        json!({"mode":"create"}),
    )
    .await;
    assert_eq!(scoped["result"]["data"]["would_create"], 2, "{scoped}");
    assert_eq!(scoped["result"]["data"]["sample_errors"][0]["code"], "not_found");
    let done = commit_on(&app, &user, "regional", id(&scoped)).await;
    assert_eq!(done["result"]["data"]["created"], 2, "{done}");
    for role in ["list_only", "get_only"] {
        let actor = common::token(&app, &format!("user:{role}"), ActorKind::Human, &[role]).await;
        assert_eq!(
            download(&app, &actor, "deliveries/import-template?mode=create").await,
            "ref,country_id,Product\n"
        );
        let denied = check(&app, &actor, "ref,Product SKU\nX,Oak\n").await;
        assert_eq!(
            denied["result"]["data"]["sample_errors"][0]["code"], "not_found",
            "{denied}"
        );
    }
    let clerk = clerk(&app).await;
    let check = check(&app, &clerk, "ref,Product SKU\na,Twin\n").await;
    assert_eq!(check["result"]["data"]["would_create"], 1, "{check}");
}

#[laravel::test(app=app)]
async fn resolver_collation(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let run = check(
        &app,
        &user,
        "ref,Product SKU\na,Oak\nb,oak\nc,Oak \nd,Été\ne,Ete\nf,E\u{301}te\u{301}\n",
    )
    .await;
    assert_eq!(run["result"]["data"]["would_create"], 2, "{run}");
    assert_eq!(run["result"]["data"]["invalid"], 4);
}

#[laravel::test(app=app)]
async fn resolver_ticket(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let mut file = String::new();
    for i in 0..768 {
        let row = if i % 3 == 2 {
            json!({"ref":i.to_string(),"city_id":18})
        } else {
            json!({"ref":i.to_string(),"Product SKU":if i==3{"Oak"}else{"17"}})
        };
        file.push_str(&format!("{row}\n"));
    }
    let run = checked_on(
        &app,
        &user,
        "deliveries",
        "a.jsonl",
        file.as_bytes(),
        json!({"mode":"create"}),
    )
    .await;
    assert_eq!(run["result"]["data"]["would_create"], 768, "{run}");
    app.scope(async || {
        laravel::db::table("m28b_cities")
            .filter(col("id").eq(17_i64))
            .update(Values::new().set("name", "Changed"))
            .await
    })
    .await
    .unwrap();
    let done = commit_on(&app, &user, "deliveries", id(&run)).await;
    assert_eq!(done["status"], "succeeded", "{done}");
    let report = &done["result"]["data"];
    assert_eq!(report["created"], 766, "{done}");
    assert_eq!(report["rejected"], 2);
    assert_eq!(report["outcomes"]["rejected"][0]["id"], "row:4");
    assert_eq!(report["outcomes"]["rejected"][1]["id"], "row:5");
    let artifact = app
        .get(format!("{API}/runs/{}/artifact", id(&done)))
        .token(&user)
        .await
        .text();
    assert_eq!(artifact.matches("record_changed").count(), 2, "{artifact}");
}

#[laravel::test(app=app)]
async fn versioned_upsert_miss(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    let check = fx::checked(
        &app,
        &user,
        "a.csv",
        b"number,status,quantity,region,_version\nA,open,1,n,v1\nB,open,1,n,\n",
        json!({"mode":"upsert"}),
    )
    .await;
    assert_eq!(
        check["result"]["data"]["sample_errors"][0]["code"], "record_changed",
        "{check}"
    );
    let done = fx::commit(&app, &user, id(&check)).await;
    assert_eq!(done["result"]["data"]["created"], 1, "{done}");
    assert_eq!(done["result"]["data"]["rejected"], 1);
}

#[laravel::test(app=app)]
async fn round_trip(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    fx::seed(&app, &[("A", "open", 1, "n"), ("B", "open", 2, "n")]).await;
    let plain = download(&app, &user, "orders/export?fields=number,status").await;
    assert_eq!(
        plain,
        download(&app, &user, "orders/export?fields=number,status&with_version=0").await
    );
    let csv = download(&app, &user, "orders/export?fields=number,status&with_version=1").await;
    assert!(csv.starts_with("number,status,_version\n"), "{csv}");
    let jsonl = download(
        &app,
        &user,
        "orders/export?format=jsonl&fields=number,status&with_version=1",
    )
    .await;
    let one: Value = serde_json::from_str(jsonl.lines().next().unwrap()).unwrap();
    assert_eq!(
        one["_version"],
        csv.lines().nth(1).unwrap().split(',').next_back().unwrap()
    );
    for flag in ["yes", "1&with_version=1"] {
        assert_eq!(
            app.get(format!("{API}/resources/orders/export?with_version={flag}"))
                .token(&user)
                .await
                .status(),
            422
        );
    }
    let edit = csv.replace("B,open", "B,closed");
    let check = fx::checked(&app, &user, "a.csv", edit.as_bytes(), json!({"mode":"update"})).await;
    assert_eq!(check["result"]["data"]["unchanged"], 1, "{check}");
    app.scope(async || {
        laravel::db::table("m39_orders")
            .filter(col("number").eq("A"))
            .update(Values::new().set("quantity", 3_i64))
            .await
    })
    .await
    .unwrap();
    let stale = fx::checked(&app, &user, "b.jsonl", jsonl.as_bytes(), json!({"mode":"update"})).await;
    assert_eq!(
        stale["result"]["data"]["sample_errors"][0]["code"], "record_changed",
        "{stale}"
    );
    let done = fx::commit(&app, &user, id(&check)).await;
    assert_eq!(done["result"]["data"]["rejected"], 1, "{done}");
    assert_eq!(done["result"]["data"]["updated"], 1);
    assert_eq!(done["result"]["data"]["failed"], 0);
    assert_eq!(
        done["progress"]["skipped"], 1,
        "rejected rows count as skipped, not failed: {done}"
    );
    assert_eq!(
        done["progress"]["failed"], 0,
        "unexpected failure count stays 0: {done}"
    );
}

/// An import checks its values before it sees that a row changes nothing, so a row whose required
/// text was already blank is reported, in either format.
#[laravel::test(app=app)]
async fn a_blank_required_text_is_reported_in_a_round_trip(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    fx::seed(&app, &[("A", "", 1, "n"), ("B", "open", 2, "n")]).await;
    for (file, format) in [("a.csv", "csv"), ("a.jsonl", "jsonl")] {
        let text = download(
            &app,
            &user,
            &format!("orders/export?format={format}&fields=number,status"),
        )
        .await;
        let check = fx::checked(&app, &user, file, text.as_bytes(), json!({"mode":"update"})).await;
        let data = &check["result"]["data"];
        assert_eq!(
            (&data["unchanged"], &data["invalid"]),
            (&json!(1), &json!(1)),
            "{format}: {check}"
        );
        assert_eq!(data["sample_errors"][0]["field"], "status", "{format}: {check}");
    }
}

#[laravel::test]
async fn resolver_fixed_width() {
    use laravel::db::Driver;
    let scratch = common::scratch();
    let app = common::configure_on(fx::panel().discover(module_path!()), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    let fixed = app
        .scope(async || {
            let db = laravel::db::default_connection().unwrap();
            let change = match common::driver() {
                Driver::Postgres => db.query("ALTER TABLE m28b_cities ALTER COLUMN name TYPE CHAR(40)"),
                Driver::MySql | Driver::MariaDb => db.query("ALTER TABLE m28b_cities MODIFY name CHAR(40) NOT NULL"),
                _ => return false,
            };
            change.statement().await.unwrap();
            true
        })
        .await;
    cities(&app).await;
    let run = check(&app, &user, "ref,Product SKU\na,Oak\nb,Oak  \nc,oak\n").await;
    assert_eq!(
        run["result"]["data"]["would_create"],
        if fixed { 2 } else { 1 },
        "{run}"
    );
    scratch.drop(app).await;
}

#[laravel::test(app=app)]
async fn resolver_keyset(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m28b_cities",
            (1_i64..=270)
                .map(|id| {
                    Values::new()
                        .set("id", id)
                        .set("name", if id < 270 { "Twin" } else { "Last" })
                        .set("country_id", 1_i64)
                })
                .collect(),
        )
        .await
    })
    .await
    .unwrap();
    let run = check(&app, &user, "ref,Product SKU\na,Twin\nb,Last\nc,Last\n").await;
    assert_eq!(run["result"]["data"]["would_create"], 2, "{run}");
    assert_eq!(run["result"]["data"]["sample_errors"][0]["code"], "ambiguous");
}

#[laravel::test(app=app)]
async fn approval_lookups(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let check = checked_on(
        &app,
        &user,
        "regional",
        "a.csv",
        b"ref,country_id,city_id.name\na,1,Oak\nb,1,Oak\nc,1,Oak\nd,1,Oak\n",
        json!({"mode":"create"}),
    )
    .await;
    let reply = fx::request_commit(&app, &user, "regional", id(&check)).await;
    let body = reply.json();
    let approval = body["approval_id"].as_str().unwrap_or_else(|| panic!("{body}"));
    let reviewer = common::token(&app, "user:reviewer", ActorKind::Human, &["admin"]).await;
    let url = format!("{API}/approvals/{approval}");
    let shown = app.get(&url).token(&reviewer).await.json();
    assert_eq!(
        shown["data"]["diff_preview"]["import"]["lookups"],
        json!([{"field":"city_id","lookup":"name"}]),
        "{shown}"
    );
    assert_eq!(shown["data"]["input"], json!({"check":id(&check)}));
    assert!(!shown.to_string().contains("Oak"));
    let limited = common::token(&app, "user:restricted", ActorKind::Human, &["review"]).await;
    let restricted = app.get(&url).token(&limited).await;
    restricted.assert_ok();
    assert!(
        restricted.json()["data"]["diff_preview"]["import"]
            .get("lookups")
            .is_none(),
        "{}",
        restricted.text()
    );
    app.scope(async || {
        laravel::db::table("m28b_cities")
            .filter(col("id").eq(17_i64))
            .update(Values::new().set("name", "Fir"))
            .await
    })
    .await
    .unwrap();
    let reply = app
        .post(format!("{url}/approve"))
        .token(&reviewer)
        .json(json!({}))
        .await;
    let done = fx::run(&app, &user, reply.json()["data"]["run_id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["data"]["rejected"], 4, "{done}");
}

#[laravel::test]
async fn resolver_retry() {
    use backroom::testing::{ImportPoint, at_import_points};
    use std::sync::Arc;
    let scratch = common::scratch();
    let app = common::configure_on(fx::panel().discover(module_path!()), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let run = check(&app, &user, "ref,Product SKU\na,Oak\n").await;
    let done = at_import_points(
        vec![
            (
                ImportPoint::Row,
                Arc::new(|| Box::pin(async { Err(backroom::BackroomError::Busy) })),
            ),
            (
                ImportPoint::ChunkRetry,
                Arc::new(|| {
                    Box::pin(async {
                        laravel::db::table("m28b_cities")
                            .filter(col("id").eq(17_i64))
                            .update(Values::new().set("name", "Fir"))
                            .await?;
                        Ok(())
                    })
                }),
            ),
        ],
        commit_on(&app, &user, "deliveries", id(&run)),
    )
    .await;
    assert_eq!(done["result"]["data"]["rejected"], 1, "{done}");
    assert_eq!(
        done["result"]["data"]["outcomes"]["rejected"][0]["reason_code"],
        "record_changed"
    );
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m28b_deliveries").await, 0);
    scratch.drop(app).await;
}

#[laravel::test(app=app)]
async fn resolver_stored_controller(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m28b_deliveries",
            (1_i64..=3)
                .map(|id| {
                    Values::new()
                        .set("id", id)
                        .set("ref", id.to_string())
                        .set("country_id", 1_i64)
                })
                .collect(),
        )
        .await
    })
    .await
    .unwrap();
    for (slug, operand, expected) in [
        ("regional", "Twin", "record_changed"),
        ("deliveries", "Oak", "not_found"),
    ] {
        let deleted = if slug == "regional" { 1_i64 } else { 2 };
        let file = format!("id,city_id.name\n{deleted},{operand}\n3,{operand}\n");
        let run = checked_on(&app, &user, slug, "a.csv", file.as_bytes(), json!({"mode":"update"})).await;
        assert_eq!(run["result"]["data"]["would_update"], 2, "{run}");
        app.scope(async || {
            laravel::db::table("m28b_deliveries")
                .filter(col("id").eq(deleted))
                .delete()
                .await
        })
        .await
        .unwrap();
        let done = commit_on(&app, &user, slug, id(&run)).await;
        assert_eq!(done["result"]["data"]["updated"], 1, "{done}");
        let artifact = app
            .get(format!("{API}/runs/{}/artifact", id(&done)))
            .token(&user)
            .await
            .text();
        assert!(artifact.contains(expected), "{artifact}");
    }
}

#[laravel::test]
async fn resolver_preflight() {
    let scratch = common::scratch();
    let app = common::configure_on(fx::panel().discover(module_path!()), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let run = check(&app, &user, "ref,Product SKU\na,Oak\n").await;
    assert!(!run.to_string().contains("import_mapping"));
    let key = id(&run).to_owned();
    app.scope(async move || {
        let record = || laravel::db::table("backroom_runs").filter(col("id").eq(key.clone()));
        let mut input: Value =
            serde_json::from_str(&record().value::<String>("input_json").await.unwrap().unwrap()).unwrap();
        assert_eq!(input["import_mapping"]["blocks"].as_str().unwrap().len(), 32);
        input["import_mapping"]["signature"] = json!("0".repeat(64));
        record()
            .update(Values::new().set("input_json", input.to_string()))
            .await
            .unwrap();
    })
    .await;
    for command in ["backroom:preflight --strict --json", "backroom:preflight --strict"] {
        let reply = app.command(command).await;
        assert_eq!(reply.exit_code(), 3, "{} {}", reply.output(), reply.error_output());
        assert!(
            reply.output().contains("mapping") && reply.output().contains("settings_changed"),
            "{}",
            reply.output()
        );
        assert!(!reply.output().contains("Product SKU") && !reply.output().contains("city_id"));
    }
    let reply = fx::request_commit(&app, &user, "deliveries", id(&run)).await;
    assert_eq!(reply.status(), 422, "{}", reply.text());
    scratch.drop(app).await;
}

#[laravel::test(app=app)]
async fn lookup_json_types_and_names(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let input = br#"{"ref":"first","Product SKU":17}
{"ref":"second","Product SKU":"17"}
{"ref":"third","Product":17}
{"ref":"fourth","city_id.name":null}
{"ref":"ignored","REF":"A"}
{"ref":"bad","city_id.missing":"Oak"}
"#;
    let run = checked_on(&app, &user, "deliveries", "a.jsonl", input, json!({"mode":"create"})).await;
    let data = &run["result"]["data"];
    assert_eq!(data["would_create"], 3, "{run}");
    assert_eq!(data["codec_errors"], 3);
    assert_eq!(data["sample_errors"][0]["field"], "city_id.name");
    let done = commit_on(&app, &user, "deliveries", id(&run)).await;
    assert_eq!(done["result"]["data"]["created"], 3, "{done}");
    let file = app
        .get(format!("{API}/runs/{}/artifact", id(&done)))
        .token(&user)
        .await
        .text();
    let row: Value = serde_json::from_str(file.lines().next().unwrap()).unwrap();
    assert_eq!(row["_error"]["field"], "city_id.name");
    assert_eq!(row["Product SKU"], 17);
    let hidden = common::token(&app, "user:other", ActorKind::Human, &["lister"]).await;
    let check = check(&app, &hidden, "ref,Product SKU\nb,Oak\n").await;
    assert_eq!(check["status"], "failed", "{check}");
    assert!(!check.to_string().contains("city_id.name"));
}

#[laravel::test(app=app)]
async fn versioned_upsert_deleted_after_check(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    fx::seed(&app, &[("A", "open", 1, "n")]).await;
    let csv = download(
        &app,
        &user,
        "orders/export?fields=number,status,quantity,region&with_version=1",
    )
    .await;
    let edited = csv.replace(",open,", ",closed,");
    let checked = fx::checked(&app, &user, "a.csv", edited.as_bytes(), json!({"mode":"upsert"})).await;
    assert_eq!(checked["result"]["data"]["would_update"], 1, "{checked}");
    app.scope(async || {
        laravel::db::table("m39_orders")
            .filter(col("number").eq("A"))
            .delete()
            .await
    })
    .await
    .unwrap();
    let done = fx::commit(&app, &user, id(&checked)).await;
    assert_eq!(
        done["result"]["data"]["outcomes"]["rejected"][0]["reason_code"], "record_changed",
        "{done}"
    );
    assert_eq!(fx::order_count(&app).await, 0);
    let create = fx::checked(&app, &user, "a.csv", csv.as_bytes(), json!({"mode":"create"})).await;
    assert_eq!(create["result"]["data"]["would_create"], 1, "{create}");
}

#[laravel::test(app=app)]
async fn resolver_read_loss(app: Application) {
    let _disk = fake_local(&app).await;
    let user = common::token(&app, "user:changed", ActorKind::Human, &["clerk", "lister"]).await;
    cities(&app).await;
    let run = checked_on(
        &app,
        &user,
        "deliveries",
        "a.jsonl",
        b"{\"ref\":\"a\",\"Product SKU\":\"Oak\"}\n{\"ref\":\"b\"}\n",
        json!({"mode":"create"}),
    )
    .await;
    assert_eq!(run["result"]["data"]["would_create"], 2, "{run}");
    common::register_token_user_in(&app, "user:changed", &["lister"]).await;
    let done = commit_on(&app, &user, "deliveries", id(&run)).await;
    assert_eq!(done["result"]["data"]["created"], 1, "{done}");
    assert_eq!(
        done["result"]["data"]["outcomes"]["rejected"][0]["reason_code"],
        "record_changed"
    );
    let file = app
        .get(format!("{API}/runs/{}/artifact", id(&done)))
        .token(&user)
        .await
        .text();
    assert!(file.contains("record_changed") && !file.contains("Oak"), "{file}");
}

#[laravel::test(app=app)]
async fn resolver_repeated_controller(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m28b_deliveries",
            vec![
                Values::new()
                    .set("id", 1_i64)
                    .set("ref", "before")
                    .set("country_id", 1_i64),
            ],
        )
        .await
    })
    .await
    .unwrap();
    let run = checked_on(
        &app,
        &user,
        "regional",
        "a.jsonl",
        br#"{"id":1,"country_id":2,"city_id.name":"Twin"}
{"id":1,"ref":"implicit","city_id.name":"Twin"}
{"id":1,"ref":"explicit","country_id":2,"city_id.name":"Twin"}"#,
        json!({"mode":"update"}),
    )
    .await;
    assert_eq!(run["result"]["data"]["would_update"], 2, "{run}");
    assert_eq!(run["result"]["data"]["sample_errors"][0]["code"], "record_changed");
    let done = commit_on(&app, &user, "regional", id(&run)).await;
    assert_eq!(done["result"]["data"]["updated"], 2, "{done}");
    assert_eq!(done["result"]["data"]["outcomes"]["rejected"][0]["id"], "row:2");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM m28b_deliveries WHERE country_id=2 AND city_id=20"
        )
        .await,
        1
    );
}

#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct ByCode {
    pub id: i64,
    pub r#ref: String,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
}
#[backroom::resource]
impl ModelResource for ByCode {
    fn options(o: &mut Options<Self>) {
        o.slug("by_code");
        o.import(|i| {
            i.formats(backroom::import::ImportFormats::JSONL)
                .resolve(Self::city_id, City::id)
                .max_errors(2);
        });
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[laravel::test(app=app)]
async fn resolver_typed_jsonl_and_stop_limit(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let response = app
        .get(format!("{API}/resources/by_code/import-template?mode=create"))
        .token(&user)
        .await;
    response.assert_status(422);
    let run = checked_on(
        &app,
        &user,
        "by_code",
        "a.jsonl",
        br#"{"ref":"a","city_id.id":17}
{"ref":"b","city_id.id":"17"}
{"ref":"c","city_id.id":18}
{"ref":"d","city_id.id":"bad"}"#,
        json!({"mode":"create"}),
    )
    .await;
    assert_eq!(run["result"]["data"]["would_create"], 3, "{run}");
    assert_eq!(run["result"]["data"]["codec_errors"], 1);
    app.scope(async || {
        laravel::db::table("m28b_cities")
            .filter(col("id").eq(17_i64))
            .delete()
            .await
    })
    .await
    .unwrap();
    let done = commit_on(&app, &user, "by_code", id(&run)).await;
    let summary = &done["result"]["data"];
    assert_eq!(summary["stopped"], "max_errors", "{done}");
    assert_eq!(summary["rejected"], 2);
    assert_eq!(summary["not_attempted"], 2);
    assert_eq!(summary["outcomes"]["rejected"][0]["reason_code"], "record_changed");
}

#[laravel::test(app=app)]
async fn resolver_refused_jsonl_slot(app: Application) {
    let _disk = fake_local(&app).await;
    let user = common::token(&app, "user:2", ActorKind::Human, &["lister"]).await;
    let run = checked_on(
        &app,
        &user,
        "deliveries",
        "a.jsonl",
        br#"{"ref":"hidden","Product SKU":"Oak"}
{"ref":"valid","city_id":null}"#,
        json!({"mode":"create"}),
    )
    .await;
    let report = &run["result"]["data"];
    assert_eq!(report["would_create"], 1, "{run}");
    assert_eq!(report["codec_errors"], 1, "{run}");
    let done = commit_on(&app, &user, "deliveries", id(&run)).await;
    let summary = &done["result"]["data"];
    assert_eq!(summary["created"], 1, "{done}");
    assert_eq!(summary["rejected"], 1, "{done}");
    assert_eq!(summary["outcomes"]["rejected"][0]["id"], "row:1");
}

#[laravel::test(app=app)]
async fn refused_csv_destinations(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let ctx = rt.context(Actor::human("user:blind").roles(["blind"]), Surface::Api, "csv");
    let columns = Default::default();
    for other in ["city_id", "nonexistent"] {
        for cells in [["Product", other], [other, "Product"]] {
            let error = import_scan(
                &rt,
                &ctx,
                "deliveries",
                ImportFormat::Csv,
                &columns,
                cells.join(",").as_bytes(),
            )
            .await
            .unwrap_err();
            let errors = error.fields().unwrap();
            assert_eq!(errors.len(), 2);
            for name in cells {
                assert_eq!(errors[name].len(), 1);
                assert_eq!(errors[name][0].key().unwrap().key, "import.not_a_field");
            }
        }
    }
    let error = import_scan(&rt, &ctx, "deliveries", ImportFormat::Csv, &columns, b"Product,Product")
        .await
        .unwrap_err();
    assert_eq!(
        error.fields().unwrap()["Product"][1].key().unwrap().key,
        "import.duplicate_header"
    );
}

#[laravel::test(app=app)]
async fn refused_jsonl_destinations(app: Application) {
    let _disk = fake_local(&app).await;
    let user = common::token(&app, "user:blind", ActorKind::Human, &["blind"]).await;
    for other in ["city_id", "nonexistent"] {
        let file = format!(
            r#"{{"Product":1,"{other}":2}}
{{"{other}":2}}
{{"ref":"valid"}}"#
        );
        let run = checked_on(
            &app,
            &user,
            "deliveries",
            "a.jsonl",
            file.as_bytes(),
            json!({"mode":"create"}),
        )
        .await;
        let report = &run["result"]["data"];
        assert_eq!(report["would_create"], 1, "{run}");
        assert_eq!(report["codec_errors"], 2, "{run}");
        for (index, key) in ["Product", other].into_iter().enumerate() {
            let error = &report["sample_errors"][index];
            assert_eq!(error["field"], key, "{report}");
            assert_eq!(error["message"], "Not a field you can import.");
        }
    }
}

#[laravel::test(app=app)]
async fn refused_column_maps(app: Application) {
    let _disk = fake_local(&app).await;
    let user = common::token(&app, "user:blind", ActorKind::Human, &["blind"]).await;
    // The request and the report must agree for each pair, even when the
    // file actually contains the mapped keys.
    for (columns, file) in [
        (json!({"A":"city_id","B":"city_id"}), r#"{"A":1,"B":2}"#),
        (json!({"A":"zzz","B":"zzz"}), r#"{"A":1,"B":2}"#),
        (json!({"A":"city_id.name"}), r#"{"A":"Oak"}"#),
        (json!({"A":"zzz.name"}), r#"{"A":"Oak"}"#),
    ] {
        let run = checked_on(
            &app,
            &user,
            "deliveries",
            "a.jsonl",
            file.as_bytes(),
            json!({"mode":"create","columns":columns}),
        )
        .await;
        let report = &run["result"]["data"];
        assert_eq!(run["status"], "succeeded", "{run}");
        assert_eq!(report["codec_errors"], 1, "{run}");
        let error = &report["sample_errors"][0];
        assert_eq!(error["field"], "A", "{run}");
        assert_eq!(error["message"], "Not a field you can import.", "{run}");
    }
}

#[laravel::test(app=app)]
async fn duplicate_column_maps(app: Application) {
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let ctx = rt.context(Actor::human("user:1").roles(["admin"]), Surface::Api, "columns");
    let columns = std::collections::BTreeMap::from([("A".into(), "city_id".into()), ("B".into(), "city_id".into())]);
    for (format, name, file) in [
        (ImportFormat::Csv, "a.csv", "A,B\n1,2\n"),
        (ImportFormat::Jsonl, "a.jsonl", r#"{"A":1,"B":2}"#),
    ] {
        let run = checked_on(
            &app,
            &user,
            "deliveries",
            name,
            file.as_bytes(),
            json!({"mode":"create","columns":columns}),
        )
        .await;
        assert_eq!(run["error"]["code"], "validation_failed", "{run}");
        let error = import_scan(&rt, &ctx, "deliveries", format, &columns, file.as_bytes())
            .await
            .unwrap_err();
        assert_eq!(
            error.fields().unwrap()["B"][0].key().unwrap().key,
            "import.duplicate_header"
        );
    }
}

#[laravel::test(app=app)]
async fn resolver_locked_controller(app: Application) {
    use backroom::testing::{ImportPoint, WriteWork, at_import_points};
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m28b_deliveries",
            vec![
                Values::new()
                    .set("id", 1_i64)
                    .set("ref", "before")
                    .set("country_id", 1_i64)
                    .set("city_id", 17_i64),
            ],
        )
        .await
    })
    .await
    .unwrap();
    let run = checked_on(
        &app,
        &user,
        "regional",
        "a.csv",
        b"id,city_id.name\n1,Twin\n",
        json!({"mode":"update"}),
    )
    .await;
    assert_eq!(run["result"]["data"]["would_update"], 1, "{run}");
    // The chunk has selected the key for country 1. Change its controller
    // just before the write kernel acquires the row and reads it again.
    let change: WriteWork = std::sync::Arc::new(|| {
        Box::pin(async {
            laravel::db::table("m28b_deliveries")
                .filter(col("id").eq(1_i64))
                .update(Values::new().set("country_id", 2_i64))
                .await?;
            Ok(())
        })
    });
    let done = at_import_points(
        vec![(ImportPoint::Row, change)],
        commit_on(&app, &user, "regional", id(&run)),
    )
    .await;
    let summary = &done["result"]["data"];
    assert_eq!(
        summary["outcomes"]["rejected"][0]["reason_code"], "record_changed",
        "{done}"
    );
    assert_eq!(summary["updated"], 0);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM m28b_deliveries WHERE country_id=2 AND city_id=17"
        )
        .await,
        1
    );
}

#[laravel::test(app=app)]
async fn resolver_verification_deadline(app: Application) {
    use backroom::testing::{ImportCaps, import_pending_peak, lower_import_caps};
    let _disk = fake_local(&app).await;
    let user = admin(&app).await;
    cities(&app).await;
    let mut file = String::from("ref,Product SKU\n");
    for n in 0..21 {
        file.push_str(&format!("{n},Oak\n"));
    }
    let run = check(&app, &user, &file).await;
    assert_eq!(run["result"]["data"]["would_create"], 21, "{run}");
    let _caps = lower_import_caps(ImportCaps::new().commit_time(std::time::Duration::ZERO));
    let done = commit_on(&app, &user, "deliveries", id(&run)).await;
    assert_eq!(done["error"]["code"], "timed_out", "{done}");
    assert_eq!(done["status"], "failed");
    let public = &done["result"]["data"];
    assert_eq!(public["not_attempted"], 21, "{done}");
    assert_eq!(public.get("stopped"), Some(&Value::Null), "{done}");
    assert_eq!(public["created"], 0);
    assert_eq!(public["outcomes"]["not_attempted"][0], "row:1");
    assert_eq!(public["outcomes"]["not_attempted"][20], "row:21");
    assert_eq!(import_pending_peak(), 0, "no write chunk started");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m28b_deliveries").await, 0);
    let logs = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("resource.imported"))
                .filter(col("outcome").eq("error"))
                .pluck::<Option<Value>>("after")
                .await
        })
        .await
        .unwrap();
    assert_eq!(logs.len(), 1);
    let summary = logs[0].as_ref().unwrap();
    assert_eq!(summary["run"], id(&done));
    assert_eq!(summary["stopped"], "timed_out");
    assert_eq!(summary["created"], 0);
    assert_eq!(summary["not_attempted"], public["not_attempted"]);
}
