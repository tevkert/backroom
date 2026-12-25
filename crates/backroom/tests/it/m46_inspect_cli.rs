//! `backroom:inspect`'s new flags: `--explain`, `--surfaces`, `--record`, `--surface`, and the
//! report on the actor's own surface.

use backroom::context::ActorKind;
use backroom::security::tokens;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::m46_fixtures::{app, seed};

/// Mints a token; returns its id.
async fn token_id(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) -> String {
    let request = crate::common::token_request(app, actor_id, kind, roles).await;
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .token
        .id
}

#[laravel::test(app = app)]
async fn each_usage_rule_exits_2_with_its_message(app: Application) {
    for (args, message) in [
        (
            "--all --actor human:admin --surface web",
            "`--surface`, `--record`, `--explain` and `--surfaces` go with a resource slug.",
        ),
        (
            "--extensions --explain",
            "`--surface`, `--record`, `--explain` and `--surfaces` go with a resource slug.",
        ),
        (
            "tickets --kind human --explain --surfaces",
            "Give one of `--explain` and `--surfaces`.",
        ),
        (
            "tickets --kind human --surfaces --surface web",
            "`--surfaces` decides on every surface: drop `--surface`.",
        ),
        (
            "tickets --kind human --record 1",
            "`--record` goes with `--explain` or `--surfaces`.",
        ),
        (
            "tickets --kind human --explain --surface system",
            "--surface: `system` isn't `web`, `api`, `mcp`, `cli` or `app`",
        ),
    ] {
        let run = app.command(&format!("backroom:inspect {args}")).await;
        assert_eq!(run.exit_code(), 2, "`{args}`: {}", run.error_output());
        assert!(run.error_output().contains(message), "`{args}`: {}", run.error_output());
    }
}

#[laravel::test(app = app)]
async fn inspect_reports_on_the_actors_own_surface(app: Application) {
    app.command("backroom:inspect tickets --kind human --role ops")
        .await
        .assert_successful()
        .assert_output_contains("tickets as human [\"ops\"] on web\n");
    app.command("backroom:inspect tickets --kind agent --role admin --mode standard")
        .await
        .assert_successful()
        .assert_output_contains("tickets as agent [\"admin\"] (standard) on mcp\n");
    let person = token_id(&app, "user:5", ActorKind::Human, &["ops"]).await;
    app.command(&format!("backroom:inspect tickets --token {person}"))
        .await
        .assert_successful()
        .assert_output_contains("tickets as human [\"ops\"] on api\n");
    // The hook lets `ops` update in the panel only; `--surface cli` gives the old answer.
    let operations = |args: &str| {
        let app = &app;
        let args = args.to_owned();
        async move {
            let run = app.command(&format!("backroom:inspect tickets {args} --json")).await;
            run.assert_successful();
            let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
            report
        }
    };
    let web = operations("--kind human --role ops").await;
    assert_eq!(web["surface"], "web");
    assert_eq!(web["operations"]["update"], "allow", "{web}");
    let cli = operations("--kind human --role ops --surface cli").await;
    assert_eq!(cli["surface"], "cli");
    assert_eq!(cli["operations"]["update"], "deny", "{cli}");
}

/// The Rust entry points follow the same rule as the command.
#[laravel::test(app = app)]
async fn the_rust_api_reports_on_the_actors_own_surface(app: Application) {
    let (live, hypothetical) = app
        .scope(async || {
            let rt = crate::m46_fixtures::runtime().await;
            let ops = backroom::context::Actor::human("user:5").roles(["ops"]);
            let live = backroom::inspect::inspect(&rt, "tickets", ops.clone()).await?;
            let hypothetical = backroom::inspect::inspect_hypothetical(&rt, "tickets", ops).await?;
            Ok::<_, laravel::Error>((live, hypothetical))
        })
        .await
        .expect("reports");
    for report in [live, hypothetical] {
        assert_eq!(report["surface"], "web", "{report}");
        assert_eq!(report["operations"]["update"], "allow", "{report}");
    }
}

#[laravel::test(app = app)]
async fn explain_and_surfaces_print_the_contracts_json(app: Application) {
    let keys = seed(&app, &[("One", "open", "a", None)]).await;
    for (args, def) in [
        ("--kind human --role clerk --explain".to_owned(), "ExplainReport"),
        (
            format!("--kind human --role clerk --explain --record {}", keys[0]),
            "ExplainReport",
        ),
        (
            "--kind agent --role admin --mode standard --explain --surface mcp".to_owned(),
            "ExplainReport",
        ),
        ("--kind human --role ops --surfaces".to_owned(), "SurfacesReport"),
    ] {
        let run = app.command(&format!("backroom:inspect tickets {args} --json")).await;
        run.assert_successful();
        let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
        backroom_test_support::wire::assert_wire_value(def, &report);
    }
    let person = token_id(&app, "user:5", ActorKind::Human, &["clerk"]).await;
    let run = app
        .command(&format!(
            "backroom:inspect tickets --token {person} --explain --record {} --json",
            keys[0]
        ))
        .await;
    run.assert_successful();
    let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    assert_eq!(report["surface"], "api", "{report}");
    assert_eq!(report["actor"]["hypothetical"], false, "{report}");
}

#[laravel::test(app = app)]
async fn an_inactive_token_has_nothing_to_explain(app: Application) {
    let id = token_id(&app, "agent:gone", ActorKind::Agent, &["admin"]).await;
    let revoked = id.clone();
    app.scope(async move || tokens::revoke_trusted(&revoked).await)
        .await
        .expect("revoked");
    app.command(&format!("backroom:inspect tickets --token {id} --explain"))
        .await
        .assert_exit_code(3)
        .assert_output_contains("is revoked");
}

/// The text reports, checked in as `tests/golden/m46-*.txt` (`UPDATE_GOLDEN=1` rewrites them).
#[laravel::test(app = app)]
async fn the_text_reports_read_as_checked_in(app: Application) {
    for (file, args) in [
        ("m46-explain.txt", "--kind human --role ops --explain --surface api"),
        ("m46-surfaces.txt", "--kind human --role ops --surfaces"),
    ] {
        let run = app.command(&format!("backroom:inspect tickets {args}")).await;
        run.assert_successful();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(file);
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, run.output()).expect("golden written");
            continue;
        }
        let golden = std::fs::read_to_string(&path).expect("golden");
        assert_eq!(run.output(), golden, "{file} (rerun with UPDATE_GOLDEN=1 to accept)");
    }
}
