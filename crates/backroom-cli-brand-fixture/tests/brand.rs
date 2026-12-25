//! Branded builds of the CLI against a mock panel: their help, the commands they print, their
//! variables and their directories are their own, and nothing of `backroom` shows or is read.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

const TOKEN: &str = "bkrm_brand_secret";
const ETAG: &str = "\"brand-v1\"";
const ACME: &str = env!("CARGO_BIN_EXE_acme");
const ACME_DEFAULT: &str = env!("CARGO_BIN_EXE_acme-default");
const STOCK: &str = env!("CARGO_BIN_EXE_stock");

#[derive(Default)]
struct Hits {
    /// Every request the mock received.
    requests: AtomicUsize,
    /// Schema reads at the custom API base `/api/custom/v2`.
    custom: AtomicUsize,
    /// Each request's `User-Agent`.
    agents: Mutex<Vec<String>>,
}

/// A manifest with one page whose actions `page` prints as commands: a header action and one in
/// a tab's action section.
fn manifest() -> Value {
    json!({
        "panel": { "name": "test", "brand": "Acme", "allow_self_approval": false },
        "actor": { "id": "agent:1", "kind": "agent", "roles": ["editor"] },
        "resources": [{ "slug": "articles", "actions": [{ "name": "publish", "reveals": false }] }],
        "pages": [{ "id": "ops", "title": "Ops", "group": null, "icon": null, "nav": true, "columns": 4,
                    "actions": [{ "resource": "articles", "action": "publish" }],
                    "sections": [],
                    "tabs": [{ "id": "more", "label": "More", "sections": [{ "kind": "actions", "actions": [
                        { "resource": "page.ops", "action": "export",
                          "schema": { "name": "export", "input_schema": { "properties": {} } } }] }] }] }],
    })
}

async fn schema(headers: HeaderMap) -> Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {TOKEN}")) {
        let body = json!({ "error": { "code": "unauthenticated", "message": "Invalid token." } });
        return (StatusCode::UNAUTHORIZED, axum::Json(body)).into_response();
    }
    if headers.get("if-none-match").and_then(|v| v.to_str().ok()) == Some(ETAG) {
        return (StatusCode::NOT_MODIFIED, [("etag", ETAG)]).into_response();
    }
    ([("etag", ETAG)], axum::Json(manifest())).into_response()
}

async fn custom_schema(State(hits): State<Arc<Hits>>, headers: HeaderMap) -> Response {
    hits.custom.fetch_add(1, Ordering::SeqCst);
    schema(headers).await
}

/// Counts every request and keeps its `User-Agent`.
async fn counted(
    State(hits): State<Arc<Hits>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    hits.requests.fetch_add(1, Ordering::SeqCst);
    let agent = request
        .headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    hits.agents.lock().unwrap().push(agent);
    next.run(request).await
}

fn serve() -> (String, Arc<Hits>) {
    let hits = Arc::new(Hits::default());
    let app = Router::new()
        .route("/api/admin/v2/schema", get(schema))
        .route("/api/custom/v2/schema", get(custom_schema))
        .layer(axum::middleware::from_fn_with_state(hits.clone(), counted))
        .with_state(hits.clone());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    (url, hits)
}

/// A fresh home for config and cache, deleted when the test ends.
struct Home(tempfile::TempDir);

impl std::ops::Deref for Home {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

fn home(name: &str) -> Home {
    Home(
        tempfile::Builder::new()
            .prefix(&format!("backroom-brand-{name}-"))
            .tempdir()
            .unwrap(),
    )
}

/// Runs `bin` in `home` with only the variables `env` set among the CLI's own and backroom's.
fn run(bin: &str, home: &Path, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(bin);
    command
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("COLUMNS", "100");
    for (name, _) in std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value))) {
        if name.starts_with("BACKROOM_") || name.starts_with("ACME_") || name == "BRAND_FIXTURE_DEFAULT_URL" {
            command.env_remove(name);
        }
    }
    let mut child = command
        .envs(env.iter().copied())
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = stdin {
        match child.stdin.take().unwrap().write_all(text.as_bytes()) {
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
            written => written.unwrap(),
        }
    }
    child.wait_with_output().unwrap()
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn json_of(output: &Output) -> Value {
    assert!(output.status.success(), "stderr: {}", stderr_of(output));
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| panic!("not JSON ({error}): {}", stdout_of(output)))
}

/// Says the text names no `backroom`, in any case.
fn no_backroom(what: &str, text: &str) {
    assert!(
        !text.to_lowercase().contains("backroom"),
        "{what} names backroom:\n{text}"
    );
}

/// Every help page of `bin`, `--help` and `-h`, by command path (`""` for the root).
fn help_pages(bin: &str, home: &Path) -> BTreeMap<String, Vec<Output>> {
    fn commands(text: &str) -> Vec<String> {
        let Some(start) = text.find("\nCommands:\n") else {
            return Vec::new();
        };
        text[start + "\nCommands:\n".len()..]
            .lines()
            .take_while(|line| line.starts_with("  "))
            // A description's continuation is indented further.
            .filter(|line| !line[2..].starts_with(' '))
            .filter_map(|line| line.split_whitespace().next())
            .filter(|name| *name != "help")
            .map(str::to_owned)
            .collect()
    }
    let mut pages = BTreeMap::new();
    let mut queue = vec![Vec::<String>::new()];
    while let Some(path) = queue.pop() {
        let mut outputs = Vec::new();
        for flag in ["--help", "-h"] {
            let mut args: Vec<&str> = path.iter().map(String::as_str).collect();
            args.push(flag);
            let output = run(bin, home, &args, None, &[]);
            assert!(output.status.success(), "{bin} {args:?}: {}", stderr_of(&output));
            outputs.push(output);
        }
        for sub in commands(&stdout_of(&outputs[0])) {
            let mut next = path.clone();
            next.push(sub);
            queue.push(next);
        }
        pages.insert(path.join(" "), outputs);
    }
    pages
}

/// Every `--help` and `-h` page of a branded CLI (each of backroom's commands, found by walking
/// `Commands:`) says the brand's name and variables and never `backroom`; so do `--version` and
/// clap's usage errors.
#[test]
fn every_help_page_names_the_brand_and_never_backroom() {
    let home = home("help");
    let stock = help_pages(STOCK, &home);
    let acme = help_pages(ACME, &home);
    assert_eq!(
        acme.keys().collect::<Vec<_>>(),
        stock.keys().collect::<Vec<_>>(),
        "both walks reach the same commands"
    );
    assert!(acme.len() >= 50, "the walk found only {} commands", acme.len());
    for (path, outputs) in &acme {
        for output in outputs {
            no_backroom(&format!("`acme {path} --help`"), &stdout_of(output));
            no_backroom(&format!("`acme {path} --help` (stderr)"), &stderr_of(output));
        }
    }
    let root = stdout_of(&acme[""][0]);
    let words = root.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(root.starts_with("Remote CLI for Acme.\n"), "{root}");
    assert!(root.contains("Usage: acme [OPTIONS] <COMMAND>"), "{root}");
    assert!(words.contains("Start with `acme schema --index`"), "{root}");
    for variable in ["ACME_PROFILE", "ACME_URL", "ACME_TOKEN", "ACME_API_BASE"] {
        assert!(words.contains(&format!("[env: {variable}")), "{variable}: {root}");
    }
    let run_help = stdout_of(&acme["run"][0])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        run_help.contains("`acme run page.operations export_spreadsheet`"),
        "{run_help}"
    );
    // The stock walk is the same CLI under backroom's names: the walk saw real pages. Its usage
    // names the executable as run, here the fixture's `stock`, as `backroom`'s always has.
    let stock_root = stdout_of(&stock[""][0]);
    assert!(stock_root.contains("Usage: stock [OPTIONS] <COMMAND>"), "{stock_root}");
    assert!(
        stock_root.contains("Start with `backroom schema --index`"),
        "{stock_root}"
    );
    assert!(stock_root.contains("[env: BACKROOM_TOKEN]"), "{stock_root}");

    let version = run(ACME, &home, &["--version"], None, &[]);
    assert_eq!(stdout_of(&version), "acme 1.2.3\n");
    for args in [
        &[][..],
        &["login"],
        &["bogus"],
        &["schema", "--bogus"],
        &["run", "articles"],
    ] {
        let output = run(ACME, &home, args, None, &[]);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = stderr_of(&output);
        assert!(stderr.contains("Usage: acme"), "{args:?}: {stderr}");
        no_backroom(&format!("`acme {args:?}`"), &stderr);
    }
}

/// A branded CLI reads only its own variables and directories: a `backroom` profile, config and
/// `BACKROOM_*` variables are invisible to it, and what it saves and caches lands in its own
/// directories. Its requests say who sends them, and the commands it prints are its own.
#[test]
fn a_branded_cli_keeps_to_its_own_variables_and_directories() {
    let (url, hits) = serve();
    let (foreign, foreign_hits) = serve();
    let home = home("isolation");
    let stock_dir = home.join("config/backroom");
    std::fs::create_dir_all(&stock_dir).unwrap();
    let stock_config =
        format!("current = \"default\"\n\n[profiles.default]\nurl = \"{foreign}\"\ntoken = \"{TOKEN}\"\n");
    std::fs::write(stock_dir.join("config.toml"), &stock_config).unwrap();
    let stock_env = [
        ("BACKROOM_TOKEN", TOKEN),
        ("BACKROOM_URL", foreign.as_str()),
        ("BACKROOM_PROFILE", "default"),
        ("BACKROOM_API_BASE", "https://elsewhere.invalid/api/admin/v2"),
    ];

    // Nothing to use: backroom's profile and variables don't count.
    let none = run(ACME, &home, &["schema"], None, &stock_env);
    assert_eq!(none.status.code(), Some(1), "{}", stderr_of(&none));
    assert_eq!(
        stderr_of(&none).trim(),
        "error: no profile: run `acme login --url <panel url>` first"
    );

    let login = run(
        ACME,
        &home,
        &["login", "--url", &url, "--token-stdin"],
        Some(TOKEN),
        &stock_env,
    );
    assert_eq!(json_of(&login)["profile"], "default");
    let saved = std::fs::read_to_string(home.join("config/acme/config.toml")).unwrap();
    assert!(saved.contains(&url) && !saved.contains(&foreign), "{saved}");
    assert_eq!(
        std::fs::read_to_string(stock_dir.join("config.toml")).unwrap(),
        stock_config
    );

    let schema = json_of(&run(ACME, &home, &["schema"], None, &stock_env));
    assert_eq!(schema["actor"]["id"], "agent:1");
    let cached: Vec<_> = std::fs::read_dir(home.join("cache/acme")).unwrap().collect();
    assert_eq!(cached.len(), 1, "the schema is cached in acme's cache");
    assert!(!home.join("cache/backroom").exists());
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);
    let agents = hits.agents.lock().unwrap().clone();
    let agent = concat!("acme/1.2.3 backroom-cli/", env!("CARGO_PKG_VERSION"));
    assert!(
        !agents.is_empty() && agents.iter().all(|seen| seen == agent),
        "{agents:?}"
    );

    // Its own URL variable is checked against the profile's panel, and named.
    let refused = run(ACME, &home, &["schema"], None, &[("ACME_URL", &foreign)]);
    assert_eq!(refused.status.code(), Some(2), "{}", stderr_of(&refused));
    let stderr = stderr_of(&refused);
    assert!(
        stderr.contains("`ACME_URL`") && stderr.contains("`ACME_TOKEN`"),
        "{stderr}"
    );
    no_backroom("the refusal", &stderr);
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);
    // With its own token, a stateless call reaches the other panel.
    let env = [("ACME_URL", foreign.as_str()), ("ACME_TOKEN", TOKEN)];
    json_of(&run(ACME, &home, &["schema", "--refresh"], None, &env));
    assert!(foreign_hits.requests.load(Ordering::SeqCst) > 0);

    // The commands `page` prints are the brand's.
    let page = run(ACME, &home, &["page", "ops", "--json"], None, &[]);
    no_backroom("`acme page`", &stdout_of(&page));
    let page = json_of(&page);
    assert_eq!(page["actions"], json!(["acme run articles publish"]), "{page}");
    let commands: Vec<&str> = page["all_actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|action| action["command"].as_str())
        .collect();
    assert_eq!(
        commands,
        ["acme run articles publish", "acme run page.ops export"],
        "{page}"
    );
}

/// A default URL serves `login` without `--url` and a token's call with no profile; a saved
/// profile's URL and API base always win over it, and `login` never reads `ACME_URL`.
#[test]
fn a_default_url_serves_login_and_stateless_calls_but_never_a_saved_profile() {
    let (default, default_hits) = serve();
    let (other, other_hits) = serve();
    let fixture = [("BRAND_FIXTURE_DEFAULT_URL", default.as_str())];
    let with = |extra: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        fixture
            .iter()
            .chain(extra)
            .map(|(name, value)| (*name, (*value).to_owned()))
            .collect()
    };
    let call = |home: &Path, args: &[&str], stdin: Option<&str>, env: &[(&'static str, String)]| {
        let env: Vec<(&str, &str)> = env.iter().map(|(name, value)| (*name, value.as_str())).collect();
        run(ACME_DEFAULT, home, args, stdin, &env)
    };

    // No profile and no token: log in first, at the default panel.
    let fresh = home("default-fresh");
    let none = call(&fresh, &["schema"], None, &with(&[]));
    assert_eq!(none.status.code(), Some(1), "{}", stderr_of(&none));
    assert_eq!(stderr_of(&none).trim(), "error: no profile: run `acme login` first");
    assert_eq!(default_hits.requests.load(Ordering::SeqCst), 0);
    // A token alone goes to the default panel and saves nothing.
    json_of(&call(&fresh, &["schema"], None, &with(&[("ACME_TOKEN", TOKEN)])));
    assert!(default_hits.requests.load(Ordering::SeqCst) > 0);
    assert!(!fresh.join("config").exists());

    // `login` without `--url` logs in at the default panel, whatever `ACME_URL` says.
    let home_default = home("default-login");
    let login = call(
        &home_default,
        &["login", "--token-stdin"],
        Some(TOKEN),
        &with(&[("ACME_URL", other.as_str())]),
    );
    json_of(&login);
    let saved = std::fs::read_to_string(home_default.join("config/acme/config.toml")).unwrap();
    assert!(saved.contains(&format!("url = \"{default}\"")), "{saved}");
    assert_eq!(other_hits.requests.load(Ordering::SeqCst), 0);

    // A saved profile at another panel wins over the default, and so does its API base.
    let home_other = home("default-profile");
    json_of(&call(
        &home_other,
        &["login", "--url", &other, "--token-stdin"],
        Some(TOKEN),
        &with(&[]),
    ));
    let before = default_hits.requests.load(Ordering::SeqCst);
    json_of(&call(&home_other, &["schema", "--refresh"], None, &with(&[])));
    json_of(&call(
        &home_other,
        &["schema", "--refresh"],
        None,
        &with(&[("ACME_TOKEN", TOKEN)]),
    ));
    let path = home_other.join("config/acme/config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}api_base = \"{other}/api/custom/v2\"\n")).unwrap();
    json_of(&call(&home_other, &["schema", "--refresh"], None, &with(&[])));
    assert_eq!(other_hits.custom.load(Ordering::SeqCst), 1);
    assert_eq!(default_hits.requests.load(Ordering::SeqCst), before);

    // Without a default URL, `login` needs `--url`.
    let bare = run(ACME, &fresh, &["login", "--token-stdin"], Some(TOKEN), &[]);
    assert_eq!(bare.status.code(), Some(2));
    assert!(stderr_of(&bare).contains("--url <URL>"), "{}", stderr_of(&bare));
}

// ── The CLI's source names no product but through the brand ──────────────────────────────────────

/// A string literal of Rust source: its line, the index of its opening quote's character and its
/// body (escapes left as written).
struct Literal {
    line: usize,
    at: usize,
    body: String,
}

/// The string literals of Rust source `text`, past comments, character literals and lifetimes, and
/// for each character whether it is code (outside comments, strings and character literals).
fn lex(text: &str) -> (Vec<Literal>, Vec<bool>) {
    let chars: Vec<char> = text.chars().collect();
    let mut code = vec![true; chars.len()];
    let (mut i, mut line, mut found) = (0, 1, Vec::new());
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    while i < chars.len() {
        let from = i;
        let mut lexed = true;
        match chars[i] {
            '\n' => {
                line += 1;
                i += 1;
                lexed = false;
            }
            '/' if at(i + 1) == '/' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if at(i + 1) == '*' => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && at(i + 1) == '/') {
                    line += usize::from(chars[i] == '\n');
                    i += 1;
                }
                i += 2;
            }
            '\'' if at(i + 1) == '\\' => {
                i += 2;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            '\'' if at(i + 2) == '\'' => i += 3,
            'r' if at(i + 1) == '#'
                || (at(i + 1) == '"' && !chars[..i].last().is_some_and(|c| c.is_alphanumeric() || *c == '_')) =>
            {
                let mut hashes = 0;
                let mut j = i + 1;
                while at(j) == '#' {
                    hashes += 1;
                    j += 1;
                }
                if at(j) != '"' {
                    i += 1;
                    continue;
                }
                let close: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                let start = line;
                let rest: String = chars[j + 1..].iter().collect();
                let end = rest.find(&close).expect("a closed raw string");
                let body: String = rest[..end].to_owned();
                line += body.matches('\n').count();
                i = j + 1 + body.chars().count() + close.chars().count();
                found.push(Literal {
                    line: start,
                    at: from,
                    body,
                });
            }
            '"' => {
                let start = line;
                let mut body = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        body.push(chars[i]);
                        i += 1;
                    }
                    line += usize::from(chars[i] == '\n');
                    body.push(chars[i]);
                    i += 1;
                }
                i += 1;
                found.push(Literal {
                    line: start,
                    at: from,
                    body,
                });
            }
            _ => {
                i += 1;
                lexed = false;
            }
        }
        if lexed {
            code[from..i.min(chars.len())].fill(false);
        }
    }
    (found, code)
}

/// The string literals of Rust source `text`, each with its line.
fn literals(text: &str) -> Vec<(usize, String)> {
    lex(text)
        .0
        .into_iter()
        .map(|literal| (literal.line, literal.body))
        .collect()
}

/// The string literals of Rust source `text` that a build without tests compiles, each with its
/// line: those outside the items `#[cfg(test)]` marks. An item runs from its attribute to the `;`,
/// `,` or closing `}` that ends it outside any brackets, so a test helper, field or module in the
/// middle of a file leaves the code after it scanned. Generic parameters aren't brackets here: an
/// item they cut short leaves test code scanned, which fails the guard loudly rather than hiding
/// product code.
fn product_literals(text: &str) -> Vec<(usize, String)> {
    const ATTRIBUTE: &str = "#[cfg(test)]";
    let chars: Vec<char> = text.chars().collect();
    let attribute: Vec<char> = ATTRIBUTE.chars().collect();
    let (found, code) = lex(text);
    let mut tests = Vec::new();
    let mut i = 0;
    while i + attribute.len() <= chars.len() {
        let span = i..i + attribute.len();
        if chars[span.clone()] != attribute[..] || !code[span].iter().all(|code| *code) {
            i += 1;
            continue;
        }
        let (mut j, mut brackets, mut braces) = (i + attribute.len(), 0, 0);
        while j < chars.len() {
            j += 1;
            if !code[j - 1] {
                continue;
            }
            let outside = brackets == 0 && braces == 0;
            match chars[j - 1] {
                '(' | '[' => brackets += 1,
                // The enclosing list or block closes: the item ended without its own `;` or `,`.
                ')' | ']' if outside => break,
                ')' | ']' => brackets -= 1,
                '{' => braces += 1,
                '}' if outside || (braces == 1 && brackets == 0) => break,
                '}' => braces -= 1,
                ';' | ',' if outside => break,
                _ => {}
            }
        }
        tests.push(i..j);
        i = j;
    }
    found
        .into_iter()
        .filter(|literal| !tests.iter().any(|test| test.contains(&literal.at)))
        .map(|literal| (literal.line, literal.body))
        .collect()
}

/// Every string literal in the CLI's code (its unit tests aside) that names `backroom` is one of
/// these: the stock brand's name, the protocol's client id and metadata keys, and the
/// `User-Agent`'s protocol version. Anything else a person reads goes through the brand.
const ALLOWED: &[(&str, &str)] = &[
    ("brand.rs", "backroom"),
    ("brand.rs", "backroom-cli/"),
    ("oauth.rs", "backroom-cli"),
    ("oauth.rs", "backroom_resources"),
    ("oauth.rs", "backroom_resources.api"),
];

/// The literals of the CLI's sources that name `backroom` outside [`ALLOWED`], as `file:line`.
fn unbranded(src: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(src)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    for path in files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
    {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(path).unwrap();
        for (line, literal) in product_literals(&text) {
            if literal.to_lowercase().contains("backroom")
                && !ALLOWED.iter().any(|(at, allowed)| *at == file && *allowed == literal)
            {
                found.push(format!("{file}:{line}: \"{literal}\""));
            }
        }
    }
    found
}

#[test]
fn the_clis_code_names_backroom_only_through_the_brand() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../backroom-cli/src");
    assert_eq!(unbranded(&src), Vec::<String>::new());
    // Each allowed literal is still there: a stale entry would allow a future leak unseen.
    for (file, allowed) in ALLOWED {
        let text = std::fs::read_to_string(src.join(file)).unwrap();
        assert!(
            product_literals(&text).iter().any(|(_, literal)| literal == allowed),
            "{file} no longer holds \"{allowed}\""
        );
    }
}

/// The scanner finds a literal wherever it hides: after a lifetime, a character literal or a
/// comment, in a raw string or across lines, and not in a comment.
#[test]
fn the_literal_scanner_finds_what_the_compiler_would() {
    let text = "fn f<'a>(x: &'a str) -> char { '\"' }\n// \"backroom in a comment\"\n/* \"also\n backroom\" */\nlet a = \"see backroom\";\nlet b = r#\"BACKROOM_\"#;\nlet c = \"one \\\"q\\\" \\\n two backroom\";\nlet d = '\\'';\nlet e = \"after backroom\";\n";
    let hits: Vec<(usize, String)> = literals(text)
        .into_iter()
        .filter(|(_, literal)| literal.to_lowercase().contains("backroom"))
        .collect();
    let lines: Vec<usize> = hits.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [5, 6, 7, 10], "{hits:?}");
}

/// Only the items `#[cfg(test)]` marks are left out: code after a test helper in the middle of a
/// file is still scanned, and an attribute in a string or a comment marks nothing.
#[test]
fn the_scanner_leaves_out_only_test_items() {
    let text = r##"#[cfg(test)]
fn helper() -> &'static str { "backroom in a test helper" }

pub fn shown() -> &'static str { "backroom after the helper" }

#[cfg(test)]
mod tests {
    const BRACE: &str = "}"; // a brace in a string doesn't close the module
    fn t() { let _ = ('}', "backroom in a unit test"); }
}
#[cfg(test)]
const LIST: [&str; 2] = ["backroom; in brackets", "x"];
const AFTER: &str = "backroom after a const";
enum E {
    #[cfg(test)]
    Test,
    Kept { name: &'static str },
}
const NOTE: &str = "#[cfg(test)]"; // "#[cfg(test)]"
const NEXT: &str = "backroom after an attribute in a string";
fn f() {
    let x = { #[cfg(test)] g("backroom in a test statement") };
    let y = "backroom after a block's last statement";
}
#[cfg(test)]
impl S { fn s() -> &'static str { "backroom in a test impl" } }
"##;
    let lines: Vec<usize> = product_literals(text)
        .into_iter()
        .filter(|(_, literal)| literal.contains("backroom"))
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, [4, 13, 20, 23]);
    // `Kept`, which follows a test variant, is still code.
    let (found, code) = lex(text);
    let kept = text.find("Kept").unwrap();
    assert!(code[text[..kept].chars().count()]);
    assert!(found.iter().all(|literal| text.chars().nth(literal.at) == Some('"')));
}

/// The guide's branded CLI is `examples/acme.rs`, which `scripts/package-check` builds from the
/// packaged crate: the block can't drift from code that compiles.
#[test]
fn the_guides_branded_cli_is_the_example() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guide = std::fs::read_to_string(root.join("crates/backroom/docs/agents-and-cli.md")).unwrap();
    let section = guide
        .split("\n## Branded CLI\n")
        .nth(1)
        .expect("the guide's Branded CLI section");
    let block = section
        .split("```rust\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("its Rust block");
    let example = std::fs::read_to_string(root.join("crates/backroom-cli/examples/acme.rs")).unwrap();
    let main = &example[example.find("fn main()").expect("the example's main")..];
    assert_eq!(block, main);
}
