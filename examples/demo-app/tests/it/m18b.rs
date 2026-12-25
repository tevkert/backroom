//! The demo's impersonation: admins view the panel as someone who isn't an admin. Lena (an admin)
//! may view as Mia (a moderator) but not as Ada (an admin); while she does, changes are off.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/admin/api/v2";
const HEADER: &str = "x-backroom-identity";

fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

async fn user_id(app: &Application, email: &'static str) -> i64 {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq(email))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("seeded user")
    .id
}

/// A browser signed in through the login form, and the identity its screen was built for.
struct Browser {
    session: laravel::testing::TestResponse,
    identity: String,
}

impl Browser {
    async fn sign_in(app: &Application, email: &str) -> Self {
        let form = app.get("/login").await;
        let session = app
            .post("/login")
            .with_cookies_from(&form)
            .form(json!({ "_token": form_token(&form.text()), "email": email, "password": "password" }))
            .await;
        session.assert_redirect();
        let mut browser = Self {
            session,
            identity: String::new(),
        };
        browser.schema(app).await;
        browser
    }

    /// `/schema` now, which also says the identity it was built for.
    async fn schema(&mut self, app: &Application) -> Value {
        let schema = app.get(format!("{API}/schema")).with_cookies_from(&self.session).await;
        schema.assert_ok();
        let body = schema.json();
        self.identity = body["identity"].as_str().expect("an identity").to_owned();
        body
    }

    fn send(&self, request: laravel::testing::TestRequest) -> laravel::testing::TestRequest {
        request
            .with_cookies_from(&self.session)
            .header("sec-fetch-site", "same-origin")
            .header("accept", "application/json")
            .header(HEADER, &self.identity)
    }
}

#[laravel::test(app = crate::common::create)]
async fn lena_views_the_panel_as_mia_but_not_as_ada(app: Application) {
    let mia = user_id(&app, "mia@example.com").await;
    let ada = user_id(&app, "admin@example.com").await;
    let mut lena = Browser::sign_in(&app, "lena@example.com").await;
    let schema = lena.schema(&app).await;
    assert_eq!(schema["actor"]["can_impersonate"], true);
    let users = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "users")
        .expect("users");
    assert_eq!(users["view_as"], json!({ "read_only": true }));

    // The list says whom: Mia, never Ada.
    let list = lena.send(app.get(format!("{API}/resources/users"))).await;
    list.assert_ok();
    let viewable: Vec<String> = list.json()["impersonatable"]
        .as_array()
        .expect("impersonatable")
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    assert!(viewable.contains(&mia.to_string()), "{viewable:?}");
    assert!(!viewable.contains(&ada.to_string()), "{viewable:?}");

    let refused = lena
        .send(app.post(format!("{API}/impersonation")))
        .json(json!({ "record_id": ada.to_string() }))
        .await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "impersonation.target_not_allowed");

    let started = lena
        .send(app.post(format!("{API}/impersonation")))
        .json(json!({ "record_id": mia.to_string() }))
        .await;
    started.assert_ok();
    let before = lena.identity.clone();
    lena.identity = started.json()["identity"].as_str().expect("identity").to_owned();
    assert_ne!(lena.identity, before);

    // The panel is Mia's, read-only, and says who is looking.
    let schema = lena.schema(&app).await;
    assert_eq!(schema["actor"]["display_name"], "Mia Moreau");
    assert_eq!(schema["actor"]["impersonated_by"]["name"], "Lena Lambert");
    assert_eq!(schema["actor"]["impersonation"]["read_only"], true);
    assert_eq!(schema["actor"]["can_manage_tokens"], false);
    let article = lena.send(app.get(format!("{API}/resources/articles?per_page=1"))).await;
    article.assert_ok();
    let id = article.json()["data"][0]["id"].clone();
    let changed = lena
        .send(app.patch(format!("{API}/resources/articles/records/{id}")))
        .json(json!({ "title": "Changed while viewing" }))
        .await;
    changed.assert_status(403);
    assert_eq!(changed.json()["error"]["key"], "impersonation.read_only");
    // A screen built before the start is refused.
    app.get(format!("{API}/resources/articles"))
        .with_cookies_from(&lena.session)
        .header(HEADER, &before)
        .await
        .assert_status(409);

    // Stop: Lena is herself again, and the audit names both.
    let stopped = lena.send(app.delete(format!("{API}/impersonation"))).await;
    stopped.assert_ok();
    assert_eq!(stopped.json()["identity"], before.as_str());
    lena.identity = before;
    assert_eq!(lena.schema(&app).await["actor"]["display_name"], "Lena Lambert");
    let lena_id = user_id(&app, "lena@example.com").await;
    let audit = lena
        .send(app.get(format!("{API}/audit?impersonator=user:{lena_id}")))
        .await;
    audit.assert_ok();
    let body = audit.json();
    let events: Vec<&str> = body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["event"].as_str())
        .filter(|event| event.starts_with("impersonation."))
        .collect();
    assert_eq!(events, ["impersonation.stopped", "impersonation.started"], "{body}");
}
