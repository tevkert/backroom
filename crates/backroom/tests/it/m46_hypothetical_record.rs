//! What a hypothetical actor gets on one record, written down from the rules rather than derived
//! from the code that decides it (the parity check runs that code, so it can't catch it deciding
//! wrongly for a hypothetical actor). A decision on the record is `conditional` once a rule's
//! placeholder or an `access` hook was consulted on the way, since another actor with the same
//! roles may get another answer; a failure is one for anyone; and a decision no placeholder or hook
//! took part in is what it is. Each row is one case: add a row for a new shape.

use backroom::context::Surface;
use backroom::inspect::{CheckKind, Verdict};
use laravel::testing::prelude::*;

use crate::common;
use crate::m46_fixtures::{app, seed};
use crate::m46_support::*;

use CheckKind::{AccessHook, Policy, RowScope, Store};
use Verdict::{Allowed, Conditional, Denied, Error};

/// A record of the case.
#[derive(Clone, Copy, Debug)]
enum Row {
    /// A ticket (a memo too: memos are the tickets without a hook) owned by someone else, on team
    /// `x`, which no team rule reaches.
    Owned,
    /// A ticket on the `open` team, which a writer reaches whoever it is.
    OpenTeam,
    /// A rack owned by someone else.
    Rack,
    /// A key no store holds a row for (the offline store fails on it).
    Missing,
    /// A key the offline store refuses.
    Refused,
    /// A key the offline store says isn't there.
    Gone,
}

/// `(slug, roles, record, subject, verdict, the deciding check's kind, what its detail says)`;
/// the kind is `None` for an allowed decision, and the detail part is checked when given (for a
/// hook, the call that decided).
type Case = (
    &'static str,
    &'static [&'static str],
    Row,
    &'static str,
    Verdict,
    Option<CheckKind>,
    Option<&'static str>,
);

const CASES: &[Case] = &[
    // A hooked resource: the hook is asked about every operation, so whatever it answered on the
    // record (allowed, refused, or a policy's refusal kept) is open.
    (
        "tickets",
        &["hooked"],
        Row::Owned,
        "get",
        Conditional,
        Some(AccessHook),
        Some("returned `Allow` for `Get` for a hypothetical actor"),
    ),
    (
        "tickets",
        &["nobody"],
        Row::Owned,
        "get",
        Conditional,
        Some(AccessHook),
        Some("returned `Deny` for `Get` for a hypothetical actor"),
    ),
    (
        "tickets",
        &["viewer"],
        Row::Owned,
        "update",
        Conditional,
        Some(AccessHook),
        Some("returned `Deny` for `Update` for a hypothetical actor"),
    ),
    (
        "tickets",
        &["vetoed"],
        Row::Owned,
        "delete",
        Conditional,
        Some(AccessHook),
        Some("returned `Deny` for `Delete` for a hypothetical actor"),
    ),
    // A record update asks about `Update` and then about reaching the row with `Get`: the `Get`
    // call decided.
    (
        "tickets",
        &["getless"],
        Row::Owned,
        "update",
        Conditional,
        Some(AccessHook),
        Some("returned `Deny` for `Get` for a hypothetical actor"),
    ),
    // A hook that fails, fails for anyone.
    (
        "tickets",
        &["getboom"],
        Row::Owned,
        "update",
        Error,
        Some(AccessHook),
        Some("`access` failed: the archive is down"),
    ),
    (
        "tickets",
        &["getboom"],
        Row::Owned,
        "get",
        Error,
        Some(AccessHook),
        Some("`access` failed: the archive is down"),
    ),
    (
        "tickets",
        &["boom"],
        Row::Owned,
        "update",
        Denied,
        Some(AccessHook),
        Some("`access` failed: the ledger is down"),
    ),
    // No hook: an owner rule's placeholder kept the row out, or a concrete rule decided.
    (
        "memos",
        &["writer"],
        Row::Owned,
        "get",
        Conditional,
        Some(RowScope),
        Some("needs a concrete actor"),
    ),
    ("memos", &["writer"], Row::OpenTeam, "get", Allowed, None, None),
    ("memos", &["clerk"], Row::Owned, "get", Denied, Some(RowScope), None),
    ("memos", &["nobody"], Row::Owned, "get", Denied, Some(Policy), None),
    // An owner-ruled update under a broader read: the write and the many field's writes are open.
    ("racks", &["editor"], Row::Rack, "get", Allowed, None, None),
    (
        "racks",
        &["editor"],
        Row::Rack,
        "update",
        Conditional,
        Some(RowScope),
        Some("needs a concrete actor"),
    ),
    (
        "racks",
        &["editor"],
        Row::Rack,
        "relation labels set",
        Conditional,
        Some(RowScope),
        Some("needs a concrete actor"),
    ),
    (
        "racks",
        &["editor"],
        Row::Rack,
        "relation labels attach",
        Conditional,
        Some(RowScope),
        Some("needs a concrete actor"),
    ),
    ("racks", &["editor"], Row::Missing, "get", Denied, Some(RowScope), None),
    // A store that fails, whether the failure comes back as an error, a refusal or a missing row.
    (
        "offline",
        &["anyone"],
        Row::Missing,
        "get",
        Error,
        Some(Store),
        Some("store offline"),
    ),
    (
        "offline",
        &["anyone"],
        Row::Missing,
        "update",
        Error,
        Some(Store),
        Some("store offline"),
    ),
    (
        "offline",
        &["anyone"],
        Row::Refused,
        "get",
        Denied,
        Some(Store),
        Some("store offline"),
    ),
    (
        "offline",
        &["anyone"],
        Row::Refused,
        "update",
        Denied,
        Some(Store),
        Some("store offline"),
    ),
    (
        "offline",
        &["anyone"],
        Row::Gone,
        "get",
        Denied,
        Some(Store),
        Some("Not found."),
    ),
    (
        "offline",
        &["anyone"],
        Row::Gone,
        "delete",
        Denied,
        Some(Store),
        Some("Not found."),
    ),
    // A hooked resource's relation writes on a record.
    (
        "shelves",
        &["sorter"],
        Row::Rack,
        "relation labels set",
        Conditional,
        Some(AccessHook),
        None,
    ),
];

#[laravel::test(app = app)]
async fn a_hypothetical_actor_on_a_record_gets_what_the_rules_say(app: Application) {
    let tickets = seed(
        &app,
        &[("Owned", "open", "x", Some("user:7")), ("Open", "open", "open", None)],
    )
    .await;
    let rack = app
        .scope(async || {
            let row = laravel::db::Values::new()
                .set("title", "north".to_owned())
                .set("author_id", Some("7".to_owned()));
            common::insert_rows("m46_shelves", vec![row]).await?;
            let keys: Vec<i64> = laravel::db::table("m46_shelves")
                .order_by("id")
                .pluck::<i64>("id")
                .await?;
            Ok::<_, laravel::Error>(keys[0].to_string())
        })
        .await
        .expect("rack");
    let mut wrong = Vec::new();
    for (slug, roles, row, subject, verdict, kind, says) in CASES {
        let key = match row {
            Row::Owned => tickets[0].clone(),
            Row::OpenTeam => tickets[1].clone(),
            Row::Rack => rack.clone(),
            Row::Missing => "999999".to_owned(),
            Row::Refused => "refused".to_owned(),
            Row::Gone => "gone".to_owned(),
        };
        let report = explain(&app, slug, human(roles), true, Surface::Web, Some(&key)).await;
        let found = decision(&report, subject);
        let deciding = found.reason.map(|_| reason(found).kind);
        let detail = found.reason.map(|_| reason(found).detail.as_str()).unwrap_or_default();
        if found.verdict != *verdict || deciding != *kind || says.is_some_and(|says| !detail.contains(says)) {
            wrong.push(format!(
                "{slug} {roles:?} {row:?} {subject}: expected {verdict:?} by {kind:?} saying {says:?}, got {:?} by {deciding:?}: {detail}",
                found.verdict
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
