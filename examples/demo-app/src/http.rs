//! The demo's own routes: a home redirect and a minimal session login for the panel's humans.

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
    route.get("/samples/articles-feed.csv", sample_feed);
    route.get("/samples/orders-export.csv", sample_export);
    route.get("/brand/logo.svg", logo);
    route.get("/brand/product.svg", product_photo);
    route.get("/brand/theme.css", theme);
}

/// `/` sends a signed-in customer to the customer portal, everyone else who is signed in to the
/// admin panel, and a guest straight to the login page.
#[laravel::auth::page(home)]
pub async fn home(auth: Auth<User>) -> laravel::Result<Redirect> {
    let user = match auth.user().await {
        Ok(user) => user,
        // The idle reset is rebuilding the tables, and ends every session with them.
        Err(_) if crate::reset::is_in_flight() => None,
        Err(error) => return Err(error),
    };
    Ok(Redirect::to(user.as_ref().map_or("/login", landing)))
}

/// Where a person lands after signing in: customers in the portal, everyone else in the panel.
fn landing(user: &User) -> &'static str {
    match user.role.as_str() {
        "customer" => "/portal",
        _ => "/admin",
    }
}

/// A static sample file that the `import_feed` action offers as a download.
pub async fn sample_feed() -> Response {
    (
        [
            ("content-type", "text/csv"),
            ("content-disposition", "attachment; filename=\"articles-feed.csv\""),
        ],
        "title,slug\nFrom the feed,from-the-feed\n",
    )
        .into_response()
}

/// A static stand-in for the file the slow `export_slow` action offers when it ends (a real app
/// would write the export to storage and link it there).
pub async fn sample_export() -> Response {
    (
        [
            ("content-type", "text/csv"),
            ("content-disposition", "attachment; filename=\"orders.csv\""),
        ],
        "number,status,total\nA-1001,shipped,49.80\nA-1002,paid,24.90\n",
    )
        .into_response()
}

/// The panel's logo: a centered bold monogram on a rounded cobalt tile matching Backroom's
/// built-in initial mark proportions.
pub async fn logo() -> Response {
    (
        [("content-type", "image/svg+xml"), ("cache-control", "public, max-age=3600")],
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="6" fill="#2563eb"/><path fill="#fff" fill-rule="evenodd" d="M8.2 6.5h4.3c1.9 0 3.1 1.05 3.1 2.75 0 1.1-.55 1.95-1.5 2.35 1.2.35 1.95 1.3 1.95 2.65 0 1.95-1.4 3.25-3.45 3.25H8.2V6.5zm1.95 1.65v2.75h2.1c.95 0 1.45-.5 1.45-1.375 0-.875-.5-1.375-1.45-1.375h-2.1zm0 4.35v3.35h2.35c1.1 0 1.7-.6 1.7-1.675 0-1.075-.6-1.675-1.7-1.675h-2.35z"/></svg>"##,
    )
        .into_response()
}

/// The seeded products' photo: a parcel on a soft tile, served by the demo itself so the demo shows
/// no broken images offline. Its 160 px size is what a record shows it at.
pub async fn product_photo() -> Response {
    (
        [("content-type", "image/svg+xml"), ("cache-control", "public, max-age=3600")],
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="160" viewBox="0 0 160 160"><rect width="160" height="160" rx="16" fill="#eef0f6"/><path d="M80 42l38 18v40l-38 18-38-18V60z" fill="#dfe3ee" stroke="#7c86a2" stroke-width="3" stroke-linejoin="round"/><path d="M42 60l38 18 38-18M80 78v40" fill="none" stroke="#7c86a2" stroke-width="3" stroke-linejoin="round"/><path d="M61 51l38 18" stroke="#7c86a2" stroke-width="3"/></svg>"##,
    )
        .into_response()
}

/// The panel's stylesheet: it sets the backroom CSS tokens, never the bundle's classes.
/// A tinted sidebar and the font stack, led by the Inter Variable backroom ships; in dark mode the
/// sidebar follows `.dark`.
pub async fn theme() -> Response {
    (
        [
            ("content-type", "text/css; charset=utf-8"),
            ("cache-control", "public, max-age=3600"),
        ],
        THEME,
    )
        .into_response()
}

const THEME: &str = r#":root {
  --sidebar: oklch(0.978 0 0);
  --font-sans: "Inter Variable", "Inter var", "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", Roboto, "Helvetica Neue", "Noto Sans", "Liberation Sans", Arial, sans-serif;
}
.dark {
  --sidebar: oklch(0.162 0 0);
}
"#;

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
    // The font's URL is the panel's own, so the two pages share one download.
    let font = crate::assets::assets()
        .font
        .as_deref()
        .unwrap_or("/vendor/backroom/app/inter-latin.woff2");
    let page = LOGIN_PAGE
        .replace("{hints}", &crate::assets::hints())
        .replace("{font}", font)
        .replace("{token}", &escape(&token))
        .replace("{error}", &failed);
    Ok(([("content-type", "text/html; charset=utf-8")], page).into_response())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const LOGIN_PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign in · Backroom demo</title>
<link rel="icon" type="image/svg+xml" href="/brand/logo.svg">
{hints}
<style>
  :root { --bg: #fcfcfc; --fg: #121212; --muted: #626262; --surface: #fff; --border: #e4e4e4; --input: #d4d4d4; --brand: #2563eb; --brand-fg: #fff; --ring: rgba(37,99,235,.22); --error: #cb1b2c; --error-bg: #fceceb; color-scheme: light; }
  @media (prefers-color-scheme: dark) {
    :root { --bg: #0a0a0a; --fg: #f2f2f2; --muted: #989898; --surface: #141414; --border: #282828; --input: #383838; --brand: #5696f4; --brand-fg: #0a0a0a; --ring: rgba(86,150,244,.28); --error: #f9706c; --error-bg: #4c1d1b; color-scheme: dark; }
  }
  /* The admin's own font, from backroom's bundle (the Latin face is all this page needs). */
  @font-face { font-family: "Inter Variable"; font-style: normal; font-weight: 100 900; font-display: swap; src: url("{font}") format("woff2"); }
  * { box-sizing: border-box; }
  body { margin: 0; min-height: 100vh; display: grid; place-items: center; padding: 1.5rem; background: var(--bg); color: var(--fg); font: 15px/1.5 "Inter Variable", "Inter var", "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", Roboto, "Helvetica Neue", "Noto Sans", "Liberation Sans", Arial, sans-serif; -webkit-font-smoothing: antialiased; }
  main { width: min(24rem, 100%); }
  .brand { display: flex; align-items: center; gap: .6rem; justify-content: center; margin-bottom: 1.5rem; font-weight: 600; letter-spacing: -.01em; }
  .mark { width: 2rem; height: 2rem; border-radius: .6rem; background: #2563eb; color: #fff; display: grid; place-items: center; font-weight: 700; }
  form { background: var(--surface); border: 1px solid var(--border); border-radius: 1rem; padding: 1.75rem; display: grid; gap: 1rem; box-shadow: 0 1px 2px rgba(0,0,0,.04), 0 8px 24px -12px rgba(0,0,0,.12); }
  h1 { font-size: 1.25rem; margin: 0; letter-spacing: -.015em; }
  .lead { margin: -.6rem 0 .25rem; color: var(--muted); font-size: .875rem; }
  label { display: grid; gap: .375rem; font-size: .875rem; font-weight: 500; }
  input { font: inherit; padding: .55rem .75rem; border: 1px solid var(--input); border-radius: .5rem; background: var(--surface); color: var(--fg); outline: none; transition: border-color .15s, box-shadow .15s; }
  input:focus { border-color: var(--brand); box-shadow: 0 0 0 3px var(--ring); }
  button { font: inherit; font-weight: 500; padding: .6rem; border: 0; border-radius: .5rem; background: var(--brand); color: var(--brand-fg); cursor: pointer; margin-top: .25rem; }
  button:hover { filter: brightness(1.08); }
  .error { margin: 0; padding: .6rem .75rem; border-radius: .5rem; background: var(--error-bg); color: var(--error); font-size: .875rem; }
  body { font-feature-settings: "cv11", "ss01"; }
  .demo { margin: 1rem 0 0; padding: .75rem .9rem; border: 1px solid var(--border); border-radius: .75rem; background: var(--surface); font-size: 13px; line-height: 1.4; }
  .demo h2 { margin: 0 0 .5rem; font-size: 13px; font-weight: 600; color: var(--muted); }
  .demo ul { margin: 0; padding: 0; list-style: none; display: grid; gap: .6rem; }
  .demo li { display: grid; grid-template-columns: 1fr auto; gap: .35rem .5rem; align-items: center; }
  .demo .who { grid-column: 1 / -1; color: var(--muted); font-weight: 500; }
  .demo .values { display: flex; flex-wrap: wrap; gap: .35rem; min-width: 0; }
  /* One click selects a whole value, ready to copy. */
  .demo code { display: inline-flex; align-items: center; min-height: 2rem; font-family: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, monospace; font-size: 13px; padding: 0 .55rem; border-radius: .375rem; background: var(--bg); border: 1px solid var(--border); user-select: all; -webkit-user-select: all; cursor: text; }
  /* Or one click signs in as that account. */
  .demo form { display: contents; }
  .demo .use { margin: 0; min-height: 2rem; padding: 0 .75rem; font-size: 13px; background: transparent; color: var(--brand); border: 1px solid var(--border); white-space: nowrap; }
  .demo .use:hover { background: var(--bg); filter: none; }
</style>
</head>
<body>
<main>
  <div class="brand"><span class="mark">B</span> Backroom demo</div>
  <form method="post" action="/login">
    <h1>Sign in</h1>
    <p class="lead">Use the seeded admin to review agent requests.</p>
    {error}
    <input type="hidden" name="_token" value="{token}">
    <label>Email <input name="email" type="email" autocomplete="username" value="admin@example.com" required autofocus></label>
    <label>Password <input name="password" type="password" autocomplete="current-password" required></label>
    <button type="submit">Sign in</button>
  </form>
  <section class="demo" aria-labelledby="demo-accounts">
    <h2 id="demo-accounts">Demo accounts</h2>
    <ul>
      <li>
        <span class="who">Admin</span>
        <span class="values"><code>admin@example.com</code><code>password</code></span>
        <form method="post" action="/login"><input type="hidden" name="_token" value="{token}"><input type="hidden" name="email" value="admin@example.com"><input type="hidden" name="password" value="password"><button type="submit" class="use" aria-label="Sign in as Admin">Sign in</button></form>
      </li>
      <li>
        <span class="who">Customer portal</span>
        <span class="values"><code>sam@example.net</code><code>password</code></span>
        <form method="post" action="/login"><input type="hidden" name="_token" value="{token}"><input type="hidden" name="email" value="sam@example.net"><input type="hidden" name="password" value="password"><button type="submit" class="use" aria-label="Sign in as Customer portal">Sign in</button></form>
      </li>
    </ul>
  </section>
</main>
</body>
</html>"#;

pub async fn login(auth: Auth<User>, session: Session, form: Valid<Login>) -> laravel::Result<Redirect> {
    let user = auth.attempt(&form.email, &form.password).await?;
    // A customer always lands in the portal, whatever page sent them here. Anyone else
    // returns to the page that sent them, unless it is the portal's, which would only refuse them
    // (an admin who signed out from a view of the portal reloads it).
    let intended = session.pull::<String>("url.intended");
    let landing = landing(&user);
    match intended {
        Some(url) if landing != "/portal" && !in_portal(&url) => Ok(Redirect::to(url)),
        _ => Ok(Redirect::to(landing)),
    }
}

/// Whether `url` (as the session remembers it, with scheme and host) is a portal page.
fn in_portal(url: &str) -> bool {
    let path = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest.find('/').map_or("/", |at| &rest[at..]));
    path == "/portal" || path.starts_with("/portal/") || path.starts_with("/portal?")
}

pub async fn logout(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;
    Ok(Redirect::to("/login"))
}
