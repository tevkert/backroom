//! The showcase's own routes: `/` to the panel or the login page, and a minimal session login for its people.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Response};
use laravel::prelude::*;

use crate::models::User;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
}

pub fn web(route: &mut Router) {
    route.get("/", home);
    route.get("/login", show_login);
    route.post("/login", login);
    route.post("/logout", logout);
}

/// `/` sends a signed-in person to the panel and a guest straight to the login page.
pub async fn home(auth: Auth<User>) -> laravel::Result<Redirect> {
    let signed_in = match auth.check().await {
        Ok(signed_in) => signed_in,
        // The idle reset is rebuilding the tables, and ends every session with them.
        Err(_) if crate::reset::is_in_flight() => false,
        Err(error) => return Err(error),
    };
    Ok(Redirect::to(if signed_in { "/admin" } else { "/login" }))
}

#[laravel::auth::page(login)]
pub async fn show_login(request: Request) -> laravel::Result<Response> {
    let token = laravel::session::csrf_token()?;
    let failed = request
        .session()
        .ok()
        .and_then(|session| session.get::<serde_json::Value>("errors"))
        .and_then(|forms| forms["default"]["email"][0].as_str().map(escape))
        .map(|message| format!(r#"<p class="error" role="alert">{message}</p>"#))
        .unwrap_or_default();
    // The page's one inline style carries this request's nonce: the showcase's policy allows no
    // other inline style.
    let nonce = laravel::view::csp_nonce().unwrap_or_default();
    let accounts: String = PEOPLE
        .iter()
        .map(|(who, email)| {
            format!(
                r#"<li><span class="who">{who}</span><code>{email}</code><form method="post" action="/login"><input type="hidden" name="_token" value="{token}"><input type="hidden" name="email" value="{email}"><input type="hidden" name="password" value="password"><button type="submit" class="use" aria-label="Sign in as {who}">Sign in</button></form></li>"#,
                token = escape(&token),
            )
        })
        .collect();
    let page = LOGIN_PAGE
        .replace("{hints}", &crate::assets::hints(&escape(&nonce)))
        .replace("{nonce}", &escape(&nonce))
        .replace("{token}", &escape(&token))
        .replace("{error}", &failed)
        .replace("{accounts}", &accounts);
    Ok(([("content-type", "text/html; charset=utf-8")], page).into_response())
}

pub async fn login(auth: Auth<User>, session: Session, form: Valid<Login>) -> laravel::Result<Redirect> {
    auth.attempt(&form.email, &form.password).await?;
    Ok(Redirect::to(
        session
            .pull::<String>("url.intended")
            .unwrap_or_else(|| "/admin".to_owned()),
    ))
}

pub async fn logout(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;
    Ok(Redirect::to("/login"))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The seeded people, as the login page offers them (every password is `password`).
const PEOPLE: [(&str, &str); 4] = [
    ("Ada, admin", "ada@example.com"),
    ("Ben, sales", "ben@example.com"),
    ("Dina, dispatcher", "dina@example.com"),
    ("Sam, supervisor", "sam@example.com"),
];

const LOGIN_PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in · Order Operations</title>
{hints}
<style nonce="{nonce}">
  :root { --bg: #f7f7fa; --fg: #1d1f2a; --muted: #6b6f80; --surface: #fff; --border: #e4e5ec; --input: #d6d8e1; --brand: #0f766e; --brand-fg: #fff; --error: #c22c2c; --error-bg: #fdf0f0; color-scheme: light; }
  @media (prefers-color-scheme: dark) {
    :root { --bg: #14151c; --fg: #eceef4; --muted: #9a9eb0; --surface: #1b1c25; --border: #2b2d39; --input: #3a3c4a; --brand: #2dd4bf; --brand-fg: #14151c; --error: #f08a8a; --error-bg: #3a1f22; color-scheme: dark; }
  }
  * { box-sizing: border-box; }
  body { margin: 0; min-height: 100vh; display: grid; place-items: center; padding: 1.5rem; background: var(--bg); color: var(--fg); font: 15px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif; }
  main { width: min(26rem, 100%); display: grid; gap: 1rem; }
  form.signin { background: var(--surface); border: 1px solid var(--border); border-radius: 1rem; padding: 1.75rem; display: grid; gap: 1rem; }
  h1 { font-size: 1.25rem; margin: 0; }
  label { display: grid; gap: .375rem; font-size: .875rem; font-weight: 500; }
  input { font: inherit; padding: .55rem .75rem; border: 1px solid var(--input); border-radius: .5rem; background: var(--surface); color: var(--fg); }
  button { font: inherit; font-weight: 500; padding: .6rem; border: 0; border-radius: .5rem; background: var(--brand); color: var(--brand-fg); cursor: pointer; }
  .error { margin: 0; padding: .6rem .75rem; border-radius: .5rem; background: var(--error-bg); color: var(--error); font-size: .875rem; }
  .people { margin: 0; padding: .75rem .9rem; border: 1px solid var(--border); border-radius: .75rem; background: var(--surface); font-size: 13px; }
  .people h2 { margin: 0 0 .5rem; font-size: 13px; color: var(--muted); }
  .people ul { margin: 0; padding: 0; list-style: none; display: grid; gap: .5rem; }
  .people li { display: grid; grid-template-columns: 1fr auto auto; gap: .5rem; align-items: center; }
  .people form { display: contents; }
  .people code { font-size: 12px; }
  .people .use { padding: .2rem .6rem; font-size: 13px; background: transparent; color: var(--brand); border: 1px solid var(--border); }
</style>
</head>
<body>
<main>
  <form class="signin" method="post" action="/login">
    <h1>Order Operations</h1>
    {error}
    <input type="hidden" name="_token" value="{token}">
    <label>Email <input name="email" type="email" autocomplete="username" required autofocus></label>
    <label>Password <input name="password" type="password" autocomplete="current-password" required></label>
    <button type="submit">Sign in</button>
  </form>
  <section class="people" aria-labelledby="people">
    <h2 id="people">The seeded people (password <code>password</code>)</h2>
    <ul>{accounts}</ul>
  </section>
</main>
</body>
</html>"#;
