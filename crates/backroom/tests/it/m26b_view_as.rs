//! Cross-panel view-as. An admin of `main`
//! views the session-only `portal` as one of its customers, read-only: the two-sided
//! declaration and its boot checks, the policy on both panels, the portal's requests as the
//! customer, the re-checks, the way back, Stop and stop-all, the sweep, and the audit on both
//! panels.

use crate::common::{self, User};
use crate::m18b_impersonation::{Member, People, audit_rows, key_of, rows, set_role};

use backroom::impersonation::ImpersonationRecord;
use backroom::prelude::*;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const MAIN: &str = "/admin/api/v2";
const PORTAL: &str = "/portal/api/v2";
const HEADER: &str = "x-backroom-identity";

// --- Fixture ------------------------------------------------------------------------------------

/// The portal's own resource: customers list, read and create notes.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    /// The portal's marker.
    pub struct Portal;

    impl backroom::PanelMarker for Portal {
        const ID: &'static str = "portal";
    }

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Note {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource<Portal> for Note {
        fn options(options: &mut Options<Self>) {
            options.label("Note").plural_label("Notes");
        }

        fn fields(fields: &mut Fields<Self>) {
            fields.only((Note::title, Note::status));
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["customer"], Ops::LIST | Ops::GET | Ops::CREATE)
        }
    }
}

/// The portal admits customers and portal admins (each person's `customer` / `portal_admin`
/// roles), nobody else.
fn portal_resolver(panel: BackroomPanel) -> BackroomPanel {
    resolver(panel, &["customer", "portal_admin"])
}

/// A panel admitting people with any of `admitted` roles, with those roles.
pub(crate) fn resolver(panel: BackroomPanel, admitted: &'static [&'static str]) -> BackroomPanel {
    panel.actor_resolver(move |user_id: Value| async move {
        let Some(id) = user_id.as_i64() else {
            return Ok(None);
        };
        let Some(user) = User::find(id).await? else {
            return Ok(None);
        };
        let roles: Vec<String> = user
            .role
            .split(',')
            .filter(|role| admitted.contains(role))
            .map(str::to_owned)
            .collect();
        Ok((!roles.is_empty()).then(|| ResolvedHuman::new(roles)))
    })
}

pub(crate) fn portal_panel() -> BackroomPanel {
    portal_resolver(
        BackroomPanel::new("portal")
            .id("portal")
            .brand("Customer portal")
            .web_path("/portal")
            .admin_roles(["portal_admin"])
            .view_as_from::<User>(["main"])
            .discover(fx::MODULE),
    )
}

/// `main`: the people resource, impersonators `admin` and `support`, and the portal as a target;
/// `check` declares `can_be_impersonated` answering it.
pub(crate) fn main_panel(check: Option<bool>) -> BackroomPanel {
    common::panel().resource(People::new()).impersonation::<User>(move |i| {
        let i = i
            .auth_key(User::id)
            .roles(["admin", "support"])
            .target_panels(["portal"]);
        match check {
            Some(answer) => i.can_be_impersonated(move |_, _| async move { Ok(answer) }),
            None => i,
        }
    })
}

fn app() -> Application {
    common::configure_panels(vec![main_panel(None), portal_panel()]).create()
}

fn ddl_app() -> Application {
    common::ddl_panels_app(vec![main_panel(None), portal_panel()])
}

fn app_check_yes() -> Application {
    common::configure_panels(vec![main_panel(Some(true)), portal_panel()]).create()
}

fn app_check_no() -> Application {
    common::configure_panels(vec![main_panel(Some(false)), portal_panel()]).create()
}

/// `main` → `portal` → `desk`: the portal, whose admins (`admin` there reads its people) view
/// the desk as one of its customers.
fn app_chain() -> Application {
    let portal = resolver(
        BackroomPanel::new("portal")
            .id("portal")
            .brand("Customer portal")
            .web_path("/portal")
            .admin_roles(["portal_admin"])
            .view_as_from::<User>(["main"])
            .discover(fx::MODULE),
        &["customer", "portal_admin", "admin"],
    )
    .resource(People::new())
    .impersonation::<User>(|i| i.auth_key(User::id).roles(["portal_admin"]).target_panels(["desk"]));
    let desk = portal_resolver(
        BackroomPanel::new("desk")
            .id("desk")
            .brand("Desk")
            .web_path("/desk")
            .admin_roles(["portal_admin"])
            .view_as_from::<User>(["portal"]),
    );
    common::configure_panels(vec![main_panel(None), portal, desk]).create()
}

/// The same panels after a redeploy that removed the edge on both sides.
fn app_without_edge() -> Application {
    let main = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin", "support"]));
    let portal = portal_resolver(
        BackroomPanel::new("portal")
            .id("portal")
            .brand("Customer portal")
            .web_path("/portal")
            .admin_roles(["portal_admin"])
            .discover(fx::MODULE),
    );
    common::configure_panels(vec![main, portal]).create()
}

/// One browser session: its cookies.
pub(crate) struct Session {
    pub(crate) login: TestResponse,
}

impl Session {
    pub(crate) async fn sign_in(app: &Application, user: &User) -> Self {
        let login = app.post(format!("/test-login/{}", user.id)).await;
        login.assert_ok();
        Self { login }
    }

    /// The identity `{base}/schema` reports now.
    pub(crate) async fn identity(&self, app: &Application, base: &str) -> String {
        let schema = app.get(format!("{base}/schema")).with_cookies_from(&self.login).await;
        schema.assert_ok();
        schema.json()["identity"].as_str().expect("an identity").to_owned()
    }

    fn get(&self, app: &Application, url: &str, identity: &str) -> laravel::testing::TestRequest {
        app.get(url).with_cookies_from(&self.login).header(HEADER, identity)
    }

    fn send(&self, request: laravel::testing::TestRequest, identity: &str) -> laravel::testing::TestRequest {
        request
            .with_cookies_from(&self.login)
            .header("sec-fetch-site", "same-origin")
            .header(HEADER, identity)
    }

    /// Starts viewing `panel` as `person` from `main`.
    pub(crate) async fn view_as_in(&self, app: &Application, person: &User, panel: Value) -> TestResponse {
        let own = self.identity(app, MAIN).await;
        self.send(app.post(format!("{MAIN}/impersonation")), &own)
            .json(json!({ "record_id": person.id.to_string(), "panel": panel }))
            .await
    }

    /// Starts viewing the portal as `person`; the view-as identity.
    pub(crate) async fn view_portal_as(&self, app: &Application, person: &User) -> String {
        let started = self.view_as_in(app, person, json!("portal")).await;
        started.assert_ok();
        started.json()["identity"].as_str().expect("an identity").to_owned()
    }

    async fn stop_portal(&self, app: &Application, identity: &str) -> TestResponse {
        self.send(app.delete(format!("{PORTAL}/impersonation")), identity).await
    }
}

/// People on the portal, noting the language each decision about them runs in.
struct Heard {
    store: ModelStore<User>,
    languages: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Resource for Heard {
    type Store = ModelStore<User>;

    fn slug(&self) -> &'static str {
        "heard"
    }
    fn label(&self) -> &'static str {
        "Heard"
    }
    fn plural_label(&self) -> &'static str {
        "Heard"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        self.languages.lock().expect("heard").push(laravel::lang::locale());
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// The portal, its page and its API, speaks the admin's language while they view it as someone,
/// from the moment it asks whether they still may.
#[laravel::test]
async fn a_viewed_panel_speaks_the_admins_language() {
    let languages = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let heard = Heard {
        store: ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
        languages: languages.clone(),
    };
    let judged = languages.clone();
    let main = common::panel()
        .resource(People::new())
        .impersonation::<User>(move |i| {
            i.auth_key(User::id)
                .roles(["admin"])
                .target_panels(["portal"])
                .can_be_impersonated(move |_, _| {
                    judged
                        .lock()
                        .expect("heard")
                        .push(format!("judged {}", laravel::lang::locale()));
                    async { Ok(true) }
                })
        })
        .language("ru")
        .locale_resolver(|_| async { Ok(Some("ru".to_owned())) });
    let app = common::configure_panels(vec![main, portal_panel().language("ru").resource(heard)]).create();
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "customer").await;
    let session = Session::sign_in(&app, &ada).await;
    let identity = session.view_portal_as(&app, &mia).await;
    for path in ["/portal", "/portal/api/v2/resources/heard"] {
        languages.lock().expect("heard").clear();
        session.get(&app, path, &identity).await.assert_ok();
        let heard = std::mem::take(&mut *languages.lock().expect("heard"));
        assert!(
            heard.iter().any(|locale| locale == "ru") && heard.iter().all(|locale| locale.ends_with("ru")),
            "{path}: {heard:?}"
        );
        assert!(heard.iter().any(|locale| locale == "judged ru"), "{path}: {heard:?}");
    }
}

async fn live_rows(app: &Application) -> i64 {
    rows(
        app,
        "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL",
    )
    .await
}

async fn records(app: &Application) -> Vec<ImpersonationRecord> {
    app.scope(async || ImpersonationRecord::query().get().await)
        .await
        .expect("rows")
}

/// The audit rows of `event` on `panel`.
async fn events_on(app: &Application, event: &str, panel: &'static str) -> Vec<Value> {
    let ids = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("panel").eq(panel))
                .pluck::<String>("id")
                .await
        })
        .await
        .expect("ids");
    audit_rows(app, event)
        .await
        .into_iter()
        .filter(|row| row["id"].as_str().is_some_and(|id| ids.iter().any(|known| known == id)))
        .collect()
}

/// Past a view's hour, still inside the session's lifetime.
async fn past_ttl() -> laravel::time::Timestamp {
    laravel::now()
        .timestamp()
        .checked_add(std::time::Duration::from_secs(90 * 60))
        .expect("later")
}

async fn later(hours: u64) -> laravel::time::Timestamp {
    laravel::now()
        .timestamp()
        .checked_add(std::time::Duration::from_secs(hours * 3600))
        .expect("later")
}

async fn boot_error(panels: Vec<BackroomPanel>) -> String {
    common::configure_panels(panels)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

// --- Boot --------------------------------------------------------------------------------------

/// Both sides declare the edge, for one user model, without tenancy.
#[tokio::test]
async fn boot_refuses_edges_that_dont_match() {
    let bare_portal = || {
        portal_resolver(
            BackroomPanel::new("portal")
                .id("portal")
                .web_path("/portal")
                .discover(fx::MODULE),
        )
    };
    let error = boot_error(vec![main_panel(None), bare_portal()]).await;
    assert!(error.contains("doesn't list `main` in `view_as_from`"), "{error}");

    let plain_main = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id));
    let error = boot_error(vec![plain_main, portal_panel()]).await;
    assert!(error.contains("doesn't list `portal` in `target_panels`"), "{error}");

    let nowhere = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).target_panels(["nowhere"]));
    let error = boot_error(vec![nowhere, portal_panel()]).await;
    assert!(error.contains("isn't a registered panel"), "{error}");

    let itself = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).target_panels(["portal", "main"]));
    let error = boot_error(vec![itself, portal_panel()]).await;
    assert!(error.contains("more than once, or the panel itself"), "{error}");

    let member_portal = portal_resolver(
        BackroomPanel::new("portal")
            .id("portal")
            .web_path("/portal")
            .view_as_from::<Member>(["main"])
            .discover(fx::MODULE),
    );
    let error = boot_error(vec![main_panel(None), member_portal]).await;
    assert!(error.contains("accepts view-as of"), "{error}");

    let to_ops = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).target_panels(["ops"]));
    let ops = portal_resolver(
        BackroomPanel::new("Ops")
            .id("ops")
            .web_path("/ops")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .view_as_from::<User>(["main"])
            .discover(crate::m26a_panels::tenant_fx::MODULE),
    );
    let error = boot_error(vec![to_ops, ops]).await;
    assert!(
        error.contains("doesn't support tenancy yet (`ops` declares it)"),
        "{error}"
    );
}

// --- Start -------------------------------------------------------------------------------------

/// A start answers the portal's view, leaves `main` alone, and is audited on both.
#[laravel::test(app = app)]
async fn a_start_views_the_portal_and_is_audited_on_both_panels(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let own = session.identity(&app, MAIN).await;

    let started = session.view_as_in(&app, &sam, json!("portal")).await;
    started.assert_ok();
    let reply = started.json();
    assert_eq!(reply["panel"], "portal");
    assert_eq!(reply["url"], "/portal");
    assert_eq!(reply["api_base"], PORTAL);
    let view = reply["identity"].as_str().expect("an identity").to_owned();

    let stored = records(&app).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].panel, "portal");
    assert_eq!(stored[0].source_panel.as_deref(), Some("main"));
    assert!(!stored[0].writes);
    assert_eq!(stored[0].target_id, format!("user:{}", sam.id));

    let on_main = events_on(&app, "impersonation.started", "main").await;
    assert_eq!(on_main.len(), 1);
    assert_eq!(on_main[0]["actor_id"], format!("user:{}", lena.id));
    assert_eq!(on_main[0]["resource_slug"], "people");
    assert_eq!(on_main[0]["subject_id"], sam.id.to_string());
    assert_eq!(on_main[0]["after"]["panel"], "portal");
    assert_eq!(on_main[0]["after"]["panel_name"], "Customer portal");
    let on_portal = events_on(&app, "impersonation.started", "portal").await;
    assert_eq!(on_portal.len(), 1);
    assert_eq!(on_portal[0]["actor_id"], format!("user:{}", lena.id));
    assert_eq!(on_portal[0]["resource_slug"], Value::Null);
    assert_eq!(on_portal[0]["record_id"], Value::Null);
    assert_eq!(on_portal[0]["after"]["from_panel"], "main");
    assert_eq!(on_portal[0]["after"]["from_panel_name"], "Test Ops");

    // `main` still runs as the admin, with the same identity.
    assert_eq!(session.identity(&app, MAIN).await, own);
    let schema = session.get(&app, &format!("{MAIN}/schema"), &own).await;
    assert_eq!(schema.json()["actor"]["id"], format!("user:{}", lena.id));

    // The portal runs as the customer, read-only, and says where the admin came from.
    let schema = session.get(&app, &format!("{PORTAL}/schema"), &view).await;
    schema.assert_ok();
    let body = schema.json();
    assert_eq!(body["identity"], view.as_str());
    assert_eq!(body["actor"]["id"], format!("user:{}", sam.id));
    assert_eq!(body["actor"]["impersonated_by"]["id"], format!("user:{}", lena.id));
    assert_eq!(body["actor"]["impersonation"]["read_only"], true);
    assert_eq!(body["actor"]["impersonation"]["from"]["panel"], "main");
    assert_eq!(body["actor"]["impersonation"]["from"]["url"], "/admin");
    let shell = app.get("/portal").with_cookies_from(&session.login).await;
    shell.assert_ok();
    assert!(shell.text().contains(&format!("\"identity\":\"{view}\"")));

    // One view of the portal per session.
    let again = session.view_as_in(&app, &sam, json!("portal")).await;
    again.assert_status(409);
    assert_eq!(key_of(&again), "impersonation.already");
    // The body's `panel`: a string naming a target, else `422` / `404`.
    session.view_as_in(&app, &sam, json!(7)).await.assert_status(422);
    session
        .view_as_in(&app, &sam, json!("nowhere"))
        .await
        .assert_status(404);
}

/// Each refusal, and `view_as_in` agreeing with start.
#[laravel::test(app = app)]
async fn the_policy_checks_both_panels(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sue = common::user(&app, "sue@example.com", "support").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let mo = common::user(&app, "mo@example.com", "moderator").await;
    let pat = common::user(&app, "pat@example.com", "portal_admin").await;
    let ace = common::user(&app, "ace@example.com", "admin,customer").await;
    let hid = common::user(&app, "hid@example.com", "customer").await;
    let id = hid.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("name", "Hidden"))
            .await
    })
    .await
    .expect("renamed");

    let session = Session::sign_in(&app, &lena).await;
    let own = session.identity(&app, MAIN).await;
    let offered = async |person: &User| {
        let record = session
            .get(&app, &format!("{MAIN}/resources/people/records/{}", person.id), &own)
            .await;
        record.assert_ok();
        record.json()["view_as_in"].clone()
    };
    // Not admitted by the portal, privileged on either panel, or the admin themself.
    for person in [&mo, &pat, &ace, &lena] {
        assert_eq!(offered(person).await, json!([]), "{}", person.role);
        let refused = session.view_as_in(&app, person, json!("portal")).await;
        refused.assert_status(403);
        assert_eq!(key_of(&refused), "impersonation.target_not_allowed", "{}", person.role);
    }
    // A row the admin can't see is `404`.
    let support = Session::sign_in(&app, &sue).await;
    support.view_as_in(&app, &hid, json!("portal")).await.assert_status(404);
    // Someone who may not impersonate.
    let customer = Session::sign_in(&app, &sam).await;
    let refused = customer.view_as_in(&app, &hid, json!("portal")).await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "impersonation.not_permitted");

    let entries = offered(&sam).await;
    assert_eq!(
        entries,
        json!([{ "panel": "portal", "name": "Customer portal", "url": "/portal", "minutes": 60 }])
    );
    session.view_as_in(&app, &sam, json!("portal")).await.assert_ok();
    // A record of another resource has no `view_as_in`.
    let article = session
        .get(&app, &format!("{MAIN}/resources/articles/records/1"), &own)
        .await;
    assert!(article.json().get("view_as_in").is_none());
}

/// The app's check narrows, and never widens past step 4.
#[laravel::test(app = app_check_yes)]
async fn a_permissive_check_never_admits_a_privileged_person(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let pat = common::user(&app, "pat@example.com", "portal_admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let refused = session.view_as_in(&app, &pat, json!("portal")).await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "impersonation.target_not_allowed");
    session.view_as_in(&app, &sam, json!("portal")).await.assert_ok();
}

/// An app check that says no refuses a customer.
#[laravel::test(app = app_check_no)]
async fn a_refusing_check_refuses_a_customer(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let refused = session.view_as_in(&app, &sam, json!("portal")).await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "impersonation.target_not_allowed");
}

// --- On the portal -----------------------------------------------------------------------------

/// The portal runs as the customer and refuses every change.
#[laravel::test(app = app)]
async fn the_portal_runs_as_the_customer_read_only(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;

    session
        .get(&app, &format!("{PORTAL}/resources/notes"), &view)
        .await
        .assert_ok();
    // A create the customer could make is refused as read-only.
    let created = session
        .send(app.post(format!("{PORTAL}/resources/notes")), &view)
        .json(json!({ "title": "Hello", "status": "draft" }))
        .await;
    created.assert_status(403);
    assert_eq!(key_of(&created), "impersonation.read_only");
    // No tokens while viewing as someone.
    let schema = session.get(&app, &format!("{PORTAL}/schema"), &view).await;
    assert_eq!(schema.json()["actor"]["can_manage_tokens"], false);
    // A request without the identity is refused.
    app.get(format!("{PORTAL}/resources/notes"))
        .with_cookies_from(&session.login)
        .await
        .assert_status(409);
    // The display language is the browser's to choose.
    session
        .send(app.post(format!("{PORTAL}/locale")), &view)
        .json(json!({ "locale": null }))
        .await
        .assert_successful();
    // A request-guard user of either model leaves the browser's view alone.
    let member = Member::find(lena.id).await.expect("query").expect("the same row");
    session
        .get(&app, &format!("{PORTAL}/schema"), &view)
        .acting_as(&member)
        .await;
    session
        .get(&app, &format!("{PORTAL}/schema"), &view)
        .acting_as(&sam)
        .await;
    assert_eq!(live_rows(&app).await, 1, "the browser's view goes on");
    session
        .get(&app, &format!("{PORTAL}/resources/notes"), &view)
        .await
        .assert_ok();
}

/// Each re-check ends the view on the next portal request, audited on both panels,
/// and the reply says where to go back to.
#[laravel::test(app = app)]
async fn re_checks_end_the_view_and_send_the_admin_back(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let notes = format!("{PORTAL}/resources/notes");

    // The person is no longer a customer, then becomes a portal admin, then the admin loses
    // their role on `main`.
    for (reason, change) in [
        ("target_unavailable", ("sam", "moderator")),
        ("target_not_allowed", ("sam", "customer,portal_admin")),
        ("admin_lost_access", ("lena", "moderator")),
    ] {
        set_role(&app, &sam, "customer").await;
        set_role(&app, &lena, "admin").await;
        let session = Session::sign_in(&app, &lena).await;
        let view = session.view_portal_as(&app, &sam).await;
        set_role(&app, if change.0 == "sam" { &sam } else { &lena }, change.1).await;
        let refused = session.get(&app, &notes, &view).await;
        refused.assert_status(409);
        assert_eq!(refused.json()["error"]["return"], "/admin", "{reason}");
        let ended: Vec<Value> = audit_rows(&app, "impersonation.ended")
            .await
            .into_iter()
            .filter(|row| row["after"]["reason"] == reason)
            .collect();
        assert_eq!(ended.len(), 2, "{reason}: one event on each panel");
    }

    // The time limit.
    set_role(&app, &lena, "admin").await;
    set_role(&app, &sam, "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let refused = backroom::testing::travel_to(later(2).await, session.get(&app, &notes, &view).into_future()).await;
    refused.assert_status(409);
    assert_eq!(refused.json()["error"]["return"], "/admin");
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'ttl'"
        )
        .await,
        1
    );
}

/// A different login in the same session ends the row, and is never sent to `main`.
#[laravel::test(app = app)]
async fn a_changed_login_gets_the_portals_own_answer(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let stored = format!("user:{}", ada.id);
    app.scope(async move || {
        laravel::db::table("backroom_impersonations")
            .filter(laravel::db::col("live_key").is_not_null())
            .update(
                laravel::db::Values::new()
                    .set("login_id", stored.clone())
                    .set("impersonator_id", stored),
            )
            .await
    })
    .await
    .expect("updated");
    let refused = session.get(&app, &format!("{PORTAL}/resources/notes"), &view).await;
    refused.assert_status(401);
    assert_eq!(live_rows(&app).await, 0);
    let ended = audit_rows(&app, "impersonation.ended").await;
    assert_eq!(ended.len(), 2);
    assert!(ended.iter().all(|row| row["after"]["reason"] == "login_changed"));
}

// --- The way back ------------------------------------------------------------------------------

/// After the view ends, the portal's screens and shell send the admin back to
/// `main`, within the time limit.
#[laravel::test(app = app)]
async fn an_ended_view_finds_its_way_back(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;

    // Swept: the old screen's next request goes back, not to a sign-out.
    let runtime = app
        .scope(async || backroom::panel_named("portal").await)
        .await
        .expect("runtime");
    let ended = backroom::testing::travel_to(
        later(2).await,
        app.scope(async move || backroom::impersonation::sweep(&runtime, 500).await),
    )
    .await
    .expect("swept");
    assert_eq!(ended, 1);
    let refused = session.get(&app, &format!("{PORTAL}/schema"), &view).await;
    refused.assert_status(409);
    assert_eq!(refused.json()["error"]["return"], "/admin");

    // The shell sends the admin back while the end is recent.
    let shell = app.get("/portal").with_cookies_from(&session.login).await;
    shell.assert_status(302);
    assert_eq!(shell.header("location"), Some("/admin"));
    // Not once it is old.
    let shell = backroom::testing::travel_to(
        later(5).await,
        app.get("/portal").with_cookies_from(&session.login).into_future(),
    )
    .await;
    shell.assert_status(403);
    // A screen built for no view of this session gets the portal's own answer.
    session
        .get(&app, &format!("{PORTAL}/schema"), "0000000000000000")
        .await
        .assert_status(401);
}

// --- Stop --------------------------------------------------------------------------------------

/// Stop on the portal, a second Stop, a stale Stop, and `main`'s own Stop.
#[laravel::test(app = app)]
async fn stop_on_the_portal_returns_to_main(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;

    // `main`'s own Stop leaves the portal's view live.
    let own = session.identity(&app, MAIN).await;
    session
        .send(app.delete(format!("{MAIN}/impersonation")), &own)
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 1);
    // Another screen's identity can't stop it.
    session.stop_portal(&app, "0000000000000000").await.assert_status(409);
    assert_eq!(live_rows(&app).await, 1);

    let stopped = session.stop_portal(&app, &view).await;
    stopped.assert_ok();
    assert_eq!(stopped.json(), json!({ "identity": null, "return": "/admin" }));
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(events_on(&app, "impersonation.stopped", "main").await.len(), 1);
    assert_eq!(events_on(&app, "impersonation.stopped", "portal").await.len(), 1);
    // A second Stop still finds the way back, and ends nothing more.
    let again = session.stop_portal(&app, &view).await;
    again.assert_ok();
    assert_eq!(again.json(), json!({ "identity": null, "return": "/admin" }));
    assert_eq!(audit_rows(&app, "impersonation.stopped").await.len(), 2);
}

/// Stop after the time limit ends with `ttl`; Stop after the person was deleted still
/// stops.
#[laravel::test(app = app)]
async fn stop_ends_an_expired_view_with_ttl(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let stopped = backroom::testing::travel_to(later(2).await, session.stop_portal(&app, &view)).await;
    stopped.assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'ttl'"
        )
        .await,
        1
    );

    let view = session.view_portal_as(&app, &sam).await;
    let id = sam.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    session.stop_portal(&app, &view).await.assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'stopped'"
        )
        .await,
        1
    );
}

/// Stop-all from `main` ends the session's views on every panel.
#[laravel::test(app = app)]
async fn stop_all_ends_every_view_of_the_session(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let session = Session::sign_in(&app, &lena).await;
    session.view_portal_as(&app, &sam).await;
    // And an own view of `main`, in the same session.
    let own = session.identity(&app, MAIN).await;
    session
        .send(app.post(format!("{MAIN}/impersonation")), &own)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 2);
    let viewing = session.identity(&app, MAIN).await;
    session
        .send(app.delete(format!("{MAIN}/impersonation")), &viewing)
        .json(json!({ "all": true }))
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 0);
}

/// Two cross starts at once leave one live row; a failed audit insert leaves none.
#[laravel::test(app = ddl_app)]
async fn concurrent_starts_and_a_failed_audit(app: Application) {
    common::migrated(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let kim = common::user(&app, "kim@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let (a, b) = futures::join!(
        session.view_as_in(&app, &sam, json!("portal")),
        session.view_as_in(&app, &kim, json!("portal"))
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(live_rows(&app).await, 1);
    assert_eq!(audit_rows(&app, "impersonation.started").await.len(), 2);

    let other = Session::sign_in(&app, &lena).await;
    app.scope(async || {
        laravel::db::default_connection()?
            .query("ALTER TABLE backroom_audit_logs RENAME TO m26b_audit_away")
            .statement()
            .await
    })
    .await
    .expect("renamed");
    let failed = other.view_as_in(&app, &kim, json!("portal")).await;
    assert!(failed.status().is_server_error(), "{}", failed.status());
    assert_eq!(live_rows(&app).await, 1);
}

// --- Sweep -------------------------------------------------------------------------------------

/// The sweep ends an expired cross row with `ttl` and an event on both panels.
#[laravel::test(app = app)]
async fn the_sweep_ends_expired_views(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    session.view_portal_as(&app, &sam).await;
    for panel in ["main", "portal"] {
        let runtime = app
            .scope(async move || backroom::panel_named(panel).await)
            .await
            .expect("runtime");
        backroom::testing::travel_to(
            later(2).await,
            app.scope(async move || backroom::impersonation::sweep(&runtime, 500).await),
        )
        .await
        .expect("swept");
    }
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(events_on(&app, "impersonation.ended", "main").await.len(), 1);
    assert_eq!(events_on(&app, "impersonation.ended", "portal").await.len(), 1);
}

/// After a redeploy removed the edge, a leftover live row is never served and the
/// sweep ends it with `admin_lost_access`.
#[laravel::test(app = app_without_edge)]
async fn a_removed_edge_ends_leftover_views(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    // The session's hash, as a start before the redeploy stored it.
    let own = session.identity(&app, MAIN).await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    session
        .send(app.post(format!("{MAIN}/impersonation")), &own)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_ok();
    let sql = format!(
        "UPDATE backroom_impersonations SET panel = 'portal', source_panel = 'main', \
         live_key = REPLACE(live_key, 'main:', 'portal:'), target_id = 'user:{sam}', target_key = '{sam}', \
         login_id = 'user:{lena}', impersonator_id = 'user:{lena}'",
        sam = sam.id,
        lena = lena.id
    );
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("moved");
    // The portal (no verifier now) never runs as the customer.
    let shell = app.get("/portal").with_cookies_from(&session.login).await;
    shell.assert_status(403);
    // `main`'s requests run as the admin.
    let schema = session.get(&app, &format!("{MAIN}/schema"), &own).await;
    assert_eq!(schema.json()["actor"]["id"], format!("user:{}", lena.id));
    app.command("backroom:impersonations:sweep").await.assert_successful();
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'admin_lost_access'"
        )
        .await,
        1
    );
    // The way back outlives the edge: `main`'s user model verifies the session.
    let shell = app.get("/portal").with_cookies_from(&session.login).await;
    shell.assert_status(302);
    assert_eq!(shell.header("location"), Some("/admin"));
}

/// The migration's column exists, empty for impersonations within one panel.
#[laravel::test(app = app)]
async fn existing_rows_have_no_source_panel(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let session = Session::sign_in(&app, &lena).await;
    let own = session.identity(&app, MAIN).await;
    session
        .send(app.post(format!("{MAIN}/impersonation")), &own)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE source_panel IS NULL"
        )
        .await,
        1
    );
}

// --- Regressions -------------------------------------------------------------------------------

/// A different login on the session never follows a view that ended back to
/// `main`, even when the view ends on the same request for its time limit.
#[laravel::test(app = app)]
async fn a_different_login_never_follows_an_ended_view_back(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let stored = format!("user:{}", ada.id);
    app.scope(async move || {
        laravel::db::table("backroom_impersonations")
            .filter(laravel::db::col("live_key").is_not_null())
            .update(
                laravel::db::Values::new()
                    .set("login_id", stored.clone())
                    .set("impersonator_id", stored),
            )
            .await
    })
    .await
    .expect("updated");
    let refused = backroom::testing::travel_to(
        later(2).await,
        session
            .get(&app, &format!("{PORTAL}/resources/notes"), &view)
            .into_future(),
    )
    .await;
    refused.assert_status(401);
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'ttl'"
        )
        .await,
        1
    );
    // The shell gives the portal's own answer too.
    app.get("/portal")
        .with_cookies_from(&session.login)
        .await
        .assert_status(403);
}

/// A screen of an older view, while a newer one is live, and its `/schema`,
/// find the way back instead of reloading into the newer view.
#[laravel::test(app = app)]
async fn a_stale_screen_finds_its_way_back_while_a_newer_view_is_live(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let kim = common::user(&app, "kim@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let old = session.view_portal_as(&app, &sam).await;
    session.stop_portal(&app, &old).await.assert_ok();
    let new = session.view_portal_as(&app, &kim).await;
    for path in ["/resources/notes", "/schema"] {
        let back = session.get(&app, &format!("{PORTAL}{path}"), &old).await;
        back.assert_status(409);
        assert_eq!(back.json()["error"]["return"], "/admin", "{path}");
    }
    let current = session.get(&app, &format!("{PORTAL}/schema"), &new).await;
    current.assert_ok();
    assert_eq!(current.json()["identity"], new.as_str());
    // A schema sent with no identity is discovery, as before.
    app.get(format!("{PORTAL}/schema"))
        .with_cookies_from(&session.login)
        .await
        .assert_ok();
}

/// Signing out from the portal's view ends the session's views on `main` too.
#[laravel::test(app = app)]
async fn signing_out_from_the_view_ends_the_sessions_views_on_main(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let own = session.identity(&app, MAIN).await;
    session
        .send(app.post(format!("{MAIN}/impersonation")), &own)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 2);
    let stopped = session
        .send(app.delete(format!("{PORTAL}/impersonation")), &view)
        .json(json!({ "all": true }))
        .await;
    stopped.assert_ok();
    assert_eq!(stopped.json()["return"], "/admin");
    assert_eq!(live_rows(&app).await, 0);
}

/// Stop by a login that was deleted still ends the view, with an audit row.
#[laravel::test(app = app)]
async fn stop_by_a_deleted_login_ends_the_view(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let id = lena.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    session.stop_portal(&app, &view).await.assert_status(401);
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(events_on(&app, "impersonation.ended", "portal").await.len(), 1);
}

/// A swept view, on a portal that admits the admin too, still finds its
/// way back from its old screen and its `/schema`; the shell, which admits them, renders.
#[laravel::test(app = app)]
async fn a_swept_view_finds_its_way_back_when_the_portal_admits_the_admin(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin,customer").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let runtime = app
        .scope(async || backroom::panel_named("portal").await)
        .await
        .expect("runtime");
    backroom::testing::travel_to(
        later(2).await,
        app.scope(async move || backroom::impersonation::sweep(&runtime, 500).await),
    )
    .await
    .expect("swept");
    for path in ["/schema", "/resources/notes"] {
        let back = session.get(&app, &format!("{PORTAL}{path}"), &view).await;
        back.assert_status(409);
        assert_eq!(back.json()["error"]["return"], "/admin", "{path}");
    }
    let own = app
        .get(format!("{PORTAL}/schema"))
        .with_cookies_from(&session.login)
        .await;
    own.assert_ok();
    assert_eq!(own.json()["actor"]["id"], format!("user:{}", lena.id));
    app.get("/portal").with_cookies_from(&session.login).await.assert_ok();
}

/// When neither panel admits the login any more, the shell answers `403`,
/// never a redirect that would loop.
#[laravel::test(app = app)]
async fn the_shell_never_sends_back_a_login_the_source_refuses(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    session.view_portal_as(&app, &sam).await;
    set_role(&app, &lena, "moderator").await;
    app.get("/portal")
        .with_cookies_from(&session.login)
        .await
        .assert_status(403);
    assert_eq!(live_rows(&app).await, 0);
    app.get("/portal")
        .with_cookies_from(&session.login)
        .await
        .assert_status(403);
}

/// An Inertia visit to a panel page is told to load it as a page, whoever asks and before their
/// session is read, and the ordinary request that follows answers as it always did.
#[laravel::test(app = app)]
async fn an_inertia_visit_becomes_a_page_load(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let admitted = Session::sign_in(&app, &lena).await;
    let refused = Session::sign_in(&app, &mia).await;
    let ended = Session::sign_in(&app, &lena).await;
    let view = ended.view_portal_as(&app, &sam).await;
    ended.stop_portal(&app, &view).await.assert_ok();

    let visit = async |session: Option<&Session>, path: &str, inertia: bool| {
        let mut request = app.get(path);
        if let Some(session) = session {
            request = request.with_cookies_from(&session.login);
        }
        if inertia {
            request = request
                .header("x-inertia", "true")
                .header("x-requested-with", "XMLHttpRequest");
        }
        request.await
    };
    for (who, session, path, then) in [
        ("admitted", Some(&admitted), "/admin", 200),
        (
            "admitted",
            Some(&admitted),
            "/admin/resources/articles?q=a%20b&page=2",
            200,
        ),
        ("a guest", None, "/admin/resources/articles?q=a%20b", 401),
        ("refused", Some(&refused), "/portal", 403),
        ("an ended view", Some(&ended), "/portal", 302),
    ] {
        let reply = visit(session, path, true).await;
        assert_eq!(reply.status(), 409, "{who} {path}: {}", reply.text());
        assert_eq!(reply.header("x-inertia-location"), Some(path), "{who}");
        assert_eq!(reply.header("cache-control"), Some("private, no-store"), "{who}");
        assert_eq!(reply.text(), "", "{who}");
        let page = visit(session, path, false).await;
        assert_eq!(page.status(), then, "{who} {path}: {}", page.text());
        assert_eq!(page.header("x-inertia-location"), None, "{who}");
    }
    // The API isn't a page.
    visit(Some(&admitted), &format!("{MAIN}/schema"), true)
        .await
        .assert_ok();
}

// --- More regressions --------------------------------------------------------------------------

/// Signing out from a panel that both is viewed and views others ends its own
/// views too, not only those of the panel an earlier view came from.
#[laravel::test(app = app_chain)]
async fn signing_out_ends_the_views_the_panel_itself_started(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin,portal_admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let kim = common::user(&app, "kim@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    session.stop_portal(&app, &view).await.assert_ok();
    let own = session.identity(&app, PORTAL).await;
    session
        .send(app.post(format!("{PORTAL}/impersonation")), &own)
        .json(json!({ "record_id": kim.id.to_string(), "panel": "desk" }))
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 1);
    session
        .send(app.delete(format!("{PORTAL}/impersonation")), &own)
        .json(json!({ "all": true }))
        .await
        .assert_ok();
    assert_eq!(live_rows(&app).await, 0);
}

/// Stop from an older view's screen, while a newer view is live, goes back and
/// leaves the newer view as it is; a request of the older screen that ends the newer view on its
/// way in still goes back too.
#[laravel::test(app = app)]
async fn an_older_screen_goes_back_whatever_the_newer_view_does(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let kim = common::user(&app, "kim@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let old = session.view_portal_as(&app, &sam).await;
    session.stop_portal(&app, &old).await.assert_ok();
    session.view_portal_as(&app, &kim).await;
    let stopped = session.stop_portal(&app, &old).await;
    stopped.assert_ok();
    assert_eq!(stopped.json()["return"], "/admin");
    assert_eq!(live_rows(&app).await, 1);
    let back = backroom::testing::travel_to(
        past_ttl().await,
        session
            .get(&app, &format!("{PORTAL}/resources/notes"), &old)
            .into_future(),
    )
    .await;
    back.assert_status(409);
    assert_eq!(back.json()["error"]["return"], "/admin");
    assert_eq!(live_rows(&app).await, 0);
}

/// An old screen finds its way back however many views came after it.
#[laravel::test(app = app)]
async fn the_way_back_looks_past_any_number_of_newer_views(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let old = session.view_portal_as(&app, &sam).await;
    session.stop_portal(&app, &old).await.assert_ok();
    let row = records(&app).await.pop().expect("the row");
    // 150 later views of the same session and login, all ended.
    let later_rows: Vec<laravel::db::Values> = (1..=150_u64)
        .map(|n| {
            let started = row
                .started_at
                .checked_add(std::time::Duration::from_secs(60 * n))
                .expect("later");
            laravel::db::Values::new()
                .set("id", laravel::str::uuid7().to_string())
                .set("panel", "portal")
                .set("session_hash", row.session_hash.clone())
                .set("login_id", row.login_id.clone())
                .set("impersonator_id", row.impersonator_id.clone())
                .set("target_id", row.target_id.clone())
                .set("target_key", row.target_key.clone())
                .set("writes", false)
                .set("started_at", started)
                .set("expires_at", started)
                .set("ended_at", started)
                .set("end_reason", "stopped")
                .set("source_panel", "main")
        })
        .collect();
    app.scope(async move || common::insert_rows("backroom_impersonations", later_rows).await)
        .await
        .expect("inserted");
    let back = session.get(&app, &format!("{PORTAL}/schema"), &old).await;
    back.assert_status(409);
    assert_eq!(back.json()["error"]["return"], "/admin");
}

/// Discovery across a view's end. `/schema` sent without an identity, after the session's view
/// of the portal expired, ends the view and answers `409 identity_changed` with no way back;
/// sent again, it gets the portal's own answer (`401` here: the admin isn't one of its people). Sent with the ended view's identity it names the
/// way back, and `error.return` is `null` once the panel the view came from is gone.
#[laravel::test(app = app)]
async fn discovery_across_a_views_end(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    let schema = format!("{PORTAL}/schema");

    let bare = backroom::testing::travel_to(
        past_ttl().await,
        app.get(schema.clone()).with_cookies_from(&session.login).into_future(),
    )
    .await;
    bare.assert_status(409);
    assert_eq!(bare.json()["error"]["code"], "identity_changed");
    assert!(bare.json()["error"].get("return").is_none(), "{}", bare.json());
    assert_eq!(live_rows(&app).await, 0);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'ttl'"
        )
        .await,
        1
    );
    let again = app.get(schema.clone()).with_cookies_from(&session.login).await;
    // Lena isn't one of the portal's people: its own answer.
    again.assert_status(401);
    let back = session.get(&app, &schema, &view).await;
    back.assert_status(409);
    assert_eq!(back.json()["error"]["return"], "/admin");

    // The source panel gone: a view of a panel no longer registered still answers, without a path.
    let other = session.view_portal_as(&app, &sam).await;
    app.scope(async || {
        laravel::db::table("backroom_impersonations")
            .filter(laravel::db::col("live_key").is_not_null())
            .update(laravel::db::Values::new().set("source_panel", "gone"))
            .await
    })
    .await
    .expect("updated");
    let gone = session.get(&app, &schema, &other).await;
    gone.assert_status(409);
    assert_eq!(gone.json()["error"]["code"], "identity_changed");
    assert_eq!(
        gone.json()["error"].get("return"),
        Some(&Value::Null),
        "{}",
        gone.json()
    );
}

/// A `409` names the way back only for a screen of a view that ended; any other
/// screen just starts over (no `error.return`).
#[laravel::test(app = app)]
async fn only_an_ended_views_screen_is_told_the_way_back(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    session.view_portal_as(&app, &sam).await;
    let other = backroom::testing::travel_to(
        past_ttl().await,
        session
            .get(&app, &format!("{PORTAL}/resources/notes"), "0123456789abcdef")
            .into_future(),
    )
    .await;
    other.assert_status(409);
    assert!(other.json()["error"].get("return").is_none(), "{}", other.json());
    session.view_portal_as(&app, &sam).await;
    let mismatch = session.stop_portal(&app, "0123456789abcdef").await;
    mismatch.assert_status(409);
    assert!(mismatch.json()["error"].get("return").is_none(), "{}", mismatch.json());
}

/// The usual panels on a scratch database: the test's DDL commits on MySQL.
fn app_scratch() -> Application {
    common::configure_panels_on(vec![main_panel(None), portal_panel()], &common::scratch().leave()).create()
}

/// Stop that can't write its audit events leaves the view live and answers `503`.
#[laravel::test(app = app_scratch)]
async fn stop_without_its_audit_answers_busy(app: Application) {
    app.command("migrate").await.assert_successful();
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "customer").await;
    let session = Session::sign_in(&app, &lena).await;
    let view = session.view_portal_as(&app, &sam).await;
    app.scope(async || {
        laravel::db::default_connection()?
            .query("ALTER TABLE backroom_audit_logs RENAME TO m26b_audit_away")
            .statement()
            .await
    })
    .await
    .expect("renamed");
    session.stop_portal(&app, &view).await.assert_status(503);
    assert_eq!(live_rows(&app).await, 1);
}
