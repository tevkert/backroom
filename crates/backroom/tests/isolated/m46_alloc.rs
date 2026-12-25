//! What an untraced policy decision allocates: the matching rules, the scopes it returns and the
//! list that holds them, and nothing an explanation would need. The same body records an
//! explanation's checks, so a list kept only for the explanation would show up here as one more
//! allocation.

use backroom::prelude::*;
use laravel::model::model;

#[model(table = "m46_probes")]
pub struct Probe {
    pub id: i64,
    pub team: String,
}

/// `work`'s result and how many allocations it made on this thread.
fn counted<R>(work: impl FnOnce() -> R) -> (R, u64) {
    let mut result = None;
    let info = allocation_counter::measure(|| result = Some(work()));
    (result.expect("ran"), info.count_total)
}

#[test]
fn an_untraced_decision_allocates_only_what_it_returns() {
    let policy = Policy::<Probe>::admins()
        .deny(["banned"], Ops::ALL)
        .allow(["viewer"], Ops::READ)
        .scope(["clerk"], Ops::READ, field(Probe::team).eq("a"))
        .scope(["lead"], Ops::READ, field(Probe::team).eq("b"));
    let admins = vec!["admin".to_owned()];
    let decide = |roles: &[&str]| {
        let actor = Actor::human("user:1").roles(roles.iter().copied());
        counted(|| policy.decide(&actor, &Op::List, &admins))
    };
    // No rule matches: nothing at all.
    let (access, made) = decide(&["nobody"]);
    assert!(matches!(access, Access::Deny), "{access:?}");
    assert_eq!(made, 0, "no rule matches");
    // `deny` and `allow`: the list of matching rules alone.
    let (access, made) = decide(&["banned"]);
    assert!(matches!(access, Access::Deny), "{access:?}");
    assert_eq!(made, 1, "a deny");
    let (access, made) = decide(&["viewer"]);
    assert!(matches!(access, Access::Allow), "{access:?}");
    assert_eq!(made, 1, "an allow");
    // One scope: the matching rules, the list of scopes, and the scope it returns.
    let (access, made) = decide(&["clerk"]);
    let (_, scope) = counted(|| access.clone());
    assert!(matches!(access, Access::Scope(_)), "{access:?}");
    assert_eq!(made, 2 + scope, "one scope");
    // Two scopes: the matching rules, and the scopes it returns with their list.
    let (access, made) = decide(&["clerk", "lead"]);
    let (_, scopes) = counted(|| access.clone());
    assert!(matches!(access, Access::Scope(_)), "{access:?}");
    assert_eq!(made, 1 + scopes, "two scopes");
}
