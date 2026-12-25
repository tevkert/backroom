use crate::common;
use backroom::ActorKind;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;
use openapi::Document;

const API: &str = "/api/admin/v2";
const ADMIN: &str = "--surface api --kind human --role admin";
const JSON: &str = "application/json";

fn app() -> Application {
    common::configure().create()
}

async fn export(app: &Application, args: &str) -> Value {
    let run = app.command(&format!("backroom:openapi {args}")).await;
    run.assert_successful();
    serde_json::from_str(run.output()).expect("stdout is JSON alone")
}

#[laravel::test(app=app)]
async fn discovery_matches_the_visible_fields_and_operation_gates(app: Application) {
    let raw = export(&app, ADMIN).await;
    assert_eq!(raw, export(&app, ADMIN).await);
    assert!(!raw.to_string().contains("/resources/locked"));
    let doc = Document::new(raw);
    doc.structure();
    let uri = format!("{API}/resources/articles");
    let list = doc.request("GET", &format!("{uri}?cursor=opaque"), &[], None, false);
    let row = &list["responses"]["200"]["content"][JSON]["schema"]["allOf"][1]["properties"]["data"]["items"];
    assert_eq!(row["additionalProperties"], true);
    assert!(row.get("required").is_none());
    assert!(row["properties"]["internal_notes"].is_object());
    assert!(row["properties"]["related_id"].is_object());
    doc.validate(row, &json!({"id":"9007199254740993","title":null,"extension":true}));
    let create = doc.request(
        "POST",
        &uri,
        &[],
        Some((JSON, &json!({"title":"first","status":"draft"}))),
        false,
    );
    assert_eq!(
        create["requestBody"]["content"][JSON]["schema"]["required"],
        json!(["title", "status"])
    );
    let patch = doc.request(
        "PATCH",
        &format!("{uri}/records/1"),
        &[],
        Some((JSON, &json!({"title":"second"}))),
        false,
    );
    assert!(
        patch["requestBody"]["content"][JSON]["schema"]
            .get("required")
            .is_none()
    );
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let reply = app.get(&uri).token(&token).await;
    reply.assert_ok();
    doc.reply(list, 200, JSON, reply.text().as_bytes());
    let agent = export(
        &app,
        "--surface api --kind agent --role moderator --claim marker=private-claim",
    )
    .await;
    for private in ["internal_notes", "private-claim", "/resources/locked"] {
        assert!(!agent.to_string().contains(private), "{private}");
    }
    assert!(!agent["paths"].to_string().contains("\"x-admin\""));
    let readonly = export(&app, &format!("{ADMIN} --read-only")).await;
    let paths = &readonly["paths"];
    assert!(paths["/resources/articles"]["get"].is_object());
    assert!(paths["/resources/articles"].get("post").is_none());
    let allowed = &doc.doc["paths"];
    for path in [
        "/resources/articles/records/{id}",
        "/resources/articles/records/{id}/dry-run",
    ] {
        for method in ["delete", "patch"] {
            assert!(allowed[path][method].is_object(), "{method} {path}");
            assert!(paths[path].get(method).is_none(), "{method} {path}");
        }
    }
    assert!(paths.get("/resources/articles/records/{id}/duplicate").is_none());
    assert!(agent["paths"]["/resources/articles"]["get"].is_object());
    assert!(allowed["/resources/articles/aggregate"]["get"].is_object());
    assert!(agent["paths"]["/resources/articles/aggregate"]["get"].is_object());
    for path in [
        "/metrics/articles",
        "/resources/articles/list-widgets",
        "/resources/articles/records/{id}/widgets",
    ] {
        assert!(allowed.get(path).is_none(), "{path}");
    }
    assert!(allowed["/audit"]["get"].is_object());
    assert!(allowed["/approvals"]["get"].is_object());
    let empty = export(&app, "--kind human --surface api").await;
    assert!(empty["paths"].get("/resources/articles").is_none());
    assert!(empty["paths"].get("/audit").is_none());
}

#[laravel::test(app=app)]
async fn rejected_arguments_and_failed_writes_preserve_the_destination(app: Application) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("openapi.json");
    std::fs::write(&file, b"original").unwrap();
    for args in [
        "--kind human",
        "--surface api",
        "--surface web --kind human",
        "--surface api --kind nobody",
        "--panel absent --surface api --kind agent",
        "--surface api --kind human --claim private-claim",
    ] {
        let run = app
            .command(&format!("backroom:openapi {args} --output {}", file.display()))
            .await;
        run.assert_exit_code(2);
        assert!(!run.output().contains("private-claim"));
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
    }
    app.command(&format!("backroom:openapi {ADMIN} --output {}", dir.path().display()))
        .await
        .assert_exit_code(1);
    #[cfg(unix)]
    {
        let link = dir.path().join("output-link");
        for target in [dir.path().to_owned(), dir.path().join("missing")] {
            std::os::unix::fs::symlink(&target, &link).unwrap();
            app.command(&format!("backroom:openapi {ADMIN} --output {}", link.display()))
                .await
                .assert_exit_code(1);
            assert_eq!(std::fs::read_link(&link).unwrap(), target);
            std::fs::remove_file(&link).unwrap();
        }
    }
    app.command(&format!("backroom:openapi {ADMIN} --output {}", file.display()))
        .await
        .assert_successful();
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(file).unwrap()).unwrap(),
        export(&app, ADMIN).await
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[laravel::test(app=app)]
async fn openapi_export_matches_both_live_media(app: Application) {
    common::article(&app, "Sample", "draft").await;
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let doc = Document::new(export(&app, ADMIN).await);
    for format in ["csv", "jsonl"] {
        let uri = format!("{API}/resources/articles/export?format={format}");
        let op = doc.request("GET", &uri, &[], None, false);
        let reply = app.get(&uri).token(&token).await;
        reply.assert_ok();
        assert!(reply.text().contains("Sample"));
        doc.reply(op, 200, reply.header("content-type").unwrap(), reply.text().as_bytes());
    }
}

#[cfg(unix)]
#[laravel::test(app=app)]
async fn openapi_output_preserves_permissions(app: Application) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("openapi.json");
    let command = format!("backroom:openapi {ADMIN} --output {}", file.display());
    app.command(&command).await.assert_successful();
    // Compare with a normal file created under the same umask without changing it for other tests.
    let reference = dir.path().join("reference");
    std::fs::write(&reference, b"").unwrap();
    assert_eq!(
        file.metadata().unwrap().permissions().mode() & 0o777,
        reference.metadata().unwrap().permissions().mode() & 0o777
    );
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    app.command(&command).await.assert_successful();
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
}

#[cfg(unix)]
#[laravel::test(app=app)]
async fn output_replaces_a_file_symlink_and_leaves_its_target_alone(app: Application) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("original");
    let link = dir.path().join("openapi.json");
    std::fs::write(&target, b"original").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    app.command(&format!("backroom:openapi {ADMIN} --output {}", link.display()))
        .await
        .assert_successful();
    assert!(link.symlink_metadata().unwrap().is_file());
    assert_eq!(std::fs::read(target).unwrap(), b"original");
}

mod widgets {
    use super::{ADMIN, common, export};
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::testing::prelude::*;

    #[model(table = "m27b_tickets")]
    #[derive(Admin)]
    pub struct Ticket {
        pub id: i64,
        pub title: String,
        pub points: i64,
    }

    #[backroom::resource]
    impl ModelResource for Ticket {
        fn fields(f: &mut Fields<Self>) {
            f.field(Ticket::points).read_roles(["admin"]);
        }

        fn options(o: &mut Options<Self>) {
            o.list_widget(totals);
            o.widget(score);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["reader"], Ops::READ)
        }

        fn metrics() -> Metrics<Self> {
            metrics![Metric::sum("Points", Ticket::points)]
        }
    }

    #[backroom::widget(roles("admin"))]
    async fn totals(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }

    #[backroom::widget(record(Ticket::points), roles("admin"))]
    async fn score(_: &AdminContext, _: Picked<'_, Ticket>, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }

    fn app() -> Application {
        common::configure_with(common::panel().discover(module_path!())).create()
    }

    #[laravel::test(app=app)]
    async fn visible_metrics_and_widgets_keep_their_collection_paths(app: Application) {
        for (actor, visible) in [(ADMIN, true), ("--surface api --kind human --role reader", false)] {
            let doc = export(&app, actor).await;
            let paths = &doc["paths"];
            assert!(paths["/resources/tickets"]["get"].is_object());
            assert!(paths["/resources/tickets/records/{id}"]["get"].is_object());
            for path in [
                "/metrics/tickets",
                "/resources/tickets/list-widgets",
                "/resources/tickets/records/{id}/widgets",
            ] {
                assert_eq!(paths.get(path).is_some(), visible, "{actor} {path}");
                if visible {
                    assert!(paths[path]["get"].is_object(), "{actor} {path}");
                }
            }
        }
    }
}
