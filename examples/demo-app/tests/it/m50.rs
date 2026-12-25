//! The demo under the JSON value budget: a dense body is refused with `413 too_large` on the
//! bearer API and in the browser session, the demo's Russian catalog translates it, and the order
//! is unchanged.

use app::models::{Order, User};
use backroom::{MAX_JSON_VALUES, Token};
use laravel::testing::prelude::*;

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn admin_user(app: &Application) -> User {
    app.scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
}

async fn first_order(app: &Application) -> Order {
    app.scope(async || Order::query().first().await)
        .await
        .expect("query")
        .expect("a seeded order")
}

/// `{"notes":"x","junk":[0,0,…]}`: 100,001 values.
fn over() -> String {
    format!(r#"{{"notes":"x","junk":[{}]}}"#, vec!["0"; 99_998].join(","))
}

#[laravel::test(app = seeded)]
async fn a_dense_body_is_refused_and_changes_nothing(app: Application) {
    let admin = admin_user(&app).await;
    let order = first_order(&app).await;
    let id = admin.id;
    let token = app
        .scope(async move || backroom::panel().await?.mint(Token::human(id).role("admin")).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned();

    let bearer = app
        .patch(format!("/api/admin/v2/resources/orders/records/{}", order.id))
        .token(&token)
        .header("content-type", "application/json")
        .body(over())
        .await;
    bearer.assert_status(413);
    let body = bearer.json();
    assert_eq!(body["error"]["code"], "too_large");
    assert_eq!(body["error"]["params"]["max"], MAX_JSON_VALUES);
    assert_eq!(
        body["error"]["message"],
        format!("The request holds more than {MAX_JSON_VALUES} JSON values.")
    );

    let session = app
        .patch(format!("/admin/api/v2/resources/orders/records/{}", order.id))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .header("accept-language", "ru")
        .header("content-type", "application/json")
        .body(over())
        .await;
    session.assert_status(413);
    // Refused before the request has a language: the screen translates it by its key.
    assert_eq!(session.json()["error"]["key"], "error.json_too_large");
    let russian = crate::m18a::catalog(&app).await;
    assert_eq!(
        russian["strings"]["error.json_too_large"],
        "В запросе больше {max} значений JSON."
    );

    assert_eq!(first_order(&app).await.updated_at, order.updated_at);
}
