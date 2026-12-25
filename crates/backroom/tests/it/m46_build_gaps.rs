//! Why a store doesn't create, update or delete, as the resource's build decided it: one reason
//! per column (or the connection), while what the build decides stays as it was.

use backroom::context::Surface;
use backroom::model_resource::{Blocker, infer};
use laravel::testing::prelude::*;

use crate::m46_fixtures::{Coded, Hidden, Memo, Opaque, Report, Ticket, Untitled, app, runtime};
use crate::m46_support::*;

use backroom::inspect::Verdict::{Allowed, Denied};

#[test]
fn a_model_is_creatable_exactly_when_nothing_blocks_it() {
    for inferred in [
        infer::<Ticket>(),
        infer::<Memo>(),
        infer::<Untitled>(),
        infer::<Coded>(),
        infer::<Hidden>(),
        infer::<Opaque>(),
        infer::<Report>(),
    ] {
        let inferred = inferred.expect("inferred");
        assert_eq!(
            inferred.creatable,
            inferred.create_blockers.is_empty(),
            "{}: {:?}",
            inferred.slug,
            inferred.create_blockers
        );
    }
    let opaque = infer::<Opaque>().expect("inferred");
    assert!(!opaque.creatable);
    assert_eq!(opaque.create_blockers.len(), 1, "{:?}", opaque.create_blockers);
    assert_eq!(opaque.create_blockers[0].column, "code");
    assert_eq!(opaque.create_blockers[0].blocker, Blocker::Unsupported);
    // The patches' blockers are the build's, not the model's.
    assert!(infer::<Untitled>().expect("inferred").creatable);
    let report = infer::<Report>().expect("inferred");
    assert!(report.named_connection);
    assert_eq!(report.connection, Some("analytics"));
    assert!(!infer::<Ticket>().expect("inferred").named_connection);
}

#[laravel::test(app = app)]
async fn each_build_time_gap_names_its_column(app: Application) {
    for (slug, why) in [
        (
            "untitled",
            "required column `title` has no writable field, default or server value (the resource file removed its field)",
        ),
        (
            "coded",
            "required column `code` has no writable field, default or server value (its field is read-only)",
        ),
        (
            "hidden",
            "required column `code` has no writable field, default or server value (its field is hidden on create)",
        ),
        (
            "skipped",
            "required column `code` has no writable field, default or server value (its type isn't editable)",
        ),
    ] {
        let report = explain(&app, slug, human(&["admin"]), true, Surface::Web, None).await;
        let text = format!("create is off: {why}");
        assert_decided(&report, "create", Denied, Some(("store", Denied, &text)));
        assert_decided(&report, "duplicate", Denied, Some(("store", Denied, &text)));
        assert_decided(&report, "update", Allowed, None);
    }
    let report = explain(&app, "reports", human(&["admin"]), true, Surface::Web, None).await;
    for subject in ["create", "update", "delete"] {
        assert_decided(
            &report,
            subject,
            Denied,
            Some((
                "store",
                Denied,
                "writes are off: the model is on the named connection `analytics`",
            )),
        );
    }
}

#[laravel::test(app = app)]
async fn the_gaps_change_nothing_the_build_decides(app: Application) {
    let (creates, tools) = app
        .scope(async || {
            let rt = runtime().await;
            let ctx = rt.context(agent(&["admin"]), Surface::Mcp, "test");
            let mut creates = Vec::new();
            for slug in ["untitled", "coded", "hidden", "skipped", "reports", "tickets"] {
                let res = rt.resource(slug).expect("resource").as_ref();
                creates.push((slug, backroom::security::enforce::abilities(res, &ctx).await.create));
            }
            let tools = backroom::testing::explain::tools(&rt, &ctx).await;
            Ok::<_, laravel::Error>((creates, tools))
        })
        .await
        .expect("abilities");
    assert_eq!(
        creates,
        [
            ("untitled", false),
            ("coded", false),
            ("hidden", false),
            ("skipped", false),
            ("reports", false),
            ("tickets", true),
        ]
    );
    for slug in ["untitled", "coded", "hidden", "skipped", "reports"] {
        assert!(!tools.contains(&format!("{slug}_create")), "{slug}: {tools:?}");
    }
    assert!(tools.contains(&"tickets_create".to_owned()), "{tools:?}");
}
