//! The protocol directory: fresh, reproducible, hashed, complete, and free of anything private.
//! `UPDATE_GOLDEN=1 cargo test -p backroom-contract --test protocol` writes it; `scripts/protocol`
//! refreshes the fixture app's export first.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use backroom::__wire::routes::{Mount, ROUTES, Visibility};
use backroom_contract::protocol::{self, COPIES, DIR, INDEX};
use regex::Regex;
use serde_json::Value;

const PACKAGE: &str = "crates/backroom/src/wire/openapi-defs.json";

fn packaged() -> Vec<u8> {
    let bundle = backroom_contract::bundle();
    let defs = backroom::__wire::openapi::packaged(&bundle["$defs"]).unwrap();
    serde_json::to_vec(&defs).unwrap()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn on_disk(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let name = path
                    .strip_prefix(base)
                    .expect("under the directory")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(name, std::fs::read(&path).expect("a file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn index(files: &BTreeMap<String, Vec<u8>>) -> Value {
    serde_json::from_slice(&files[INDEX]).expect("the index is JSON")
}

fn updating() -> bool {
    std::env::var("UPDATE_GOLDEN").is_ok_and(|on| on == "1")
}

/// Writes `files` as the directory `dir` holds, removing any other file, after the privacy scan:
/// a file with private text is never written. `Err` lists what the scan found.
fn write_checked(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), Vec<String>> {
    let rules = rules();
    let found: Vec<String> = files
        .iter()
        .flat_map(|(name, bytes)| {
            findings(&rules, &String::from_utf8_lossy(bytes))
                .into_iter()
                .map(move |(line, rule)| format!("{name}:{line}: {rule}"))
        })
        .collect();
    if !found.is_empty() {
        return Err(found);
    }
    for name in on_disk(dir).keys() {
        if !files.contains_key(name) {
            std::fs::remove_file(dir.join(name)).expect("an extra file is removed");
        }
    }
    for (name, bytes) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("its directory");
        std::fs::write(&path, bytes).expect("the file is written");
    }
    Ok(())
}

/// Every file byte-equal, and no file missing or extra; `UPDATE_GOLDEN=1` writes the directory.
/// The other tests read the generated files, never the directory, so they can run beside a write.
#[test]
fn the_protocol_directory_is_fresh() {
    let dir = root().join(DIR);
    let files = protocol::files(&root());
    let bytes = packaged();
    let path = root().join(PACKAGE);
    assert!(
        findings(&rules(), std::str::from_utf8(&bytes).unwrap()).is_empty(),
        "private definitions"
    );
    if updating() {
        if let Err(found) = write_checked(&dir, &files) {
            panic!("{DIR}/ not written: private text:\n{}", found.join("\n"));
        }
        std::fs::write(&path, &bytes).unwrap();
    }
    let disk_bytes = std::fs::read(path).unwrap();
    assert!(
        findings(&rules(), std::str::from_utf8(&disk_bytes).unwrap()).is_empty(),
        "private packaged definitions"
    );
    assert!(bytes == disk_bytes, "stale {PACKAGE}");
    let rendered = backroom::__wire::openapi::generic(&serde_json::from_slice(&disk_bytes).unwrap()).unwrap();
    assert_eq!(
        rendered,
        serde_json::from_slice::<Value>(&files["openapi.json"]).unwrap()
    );
    if updating() {
        return;
    }
    let disk = on_disk(&dir);
    let mut problems = Vec::new();
    for (name, bytes) in &files {
        match disk.get(name) {
            None => problems.push(format!("missing: {DIR}/{name}")),
            Some(held) if held != bytes => problems.push(format!("stale: {DIR}/{name}")),
            Some(_) => {}
        }
    }
    for name in disk.keys().filter(|name| !files.contains_key(*name)) {
        problems.push(format!("extra: {DIR}/{name}"));
    }
    assert!(
        problems.is_empty(),
        "{DIR}/ is out of date; run `scripts/protocol`:\n{}",
        problems.join("\n")
    );
}

/// The same sources give the same bytes, with no trace of where they were read from.
#[test]
fn generated_twice_is_identical() {
    let first = protocol::files(&root());
    let second = protocol::files(&root());
    assert_eq!(first, second);
    let root = root().canonicalize().expect("the root");
    let root = root.to_string_lossy();
    for (name, bytes) in &first {
        assert!(
            !String::from_utf8_lossy(bytes).contains(root.as_ref()),
            "{name} holds the checkout's path"
        );
    }
}

/// The index hashes every file and itself, and its versions come from the code.
#[test]
fn the_index_hashes_every_file() {
    let files = protocol::files(&root());
    let index = index(&files);
    let listed = index["files"].as_array().expect("a file list");
    let names: Vec<&str> = listed.iter().filter_map(|file| file["path"].as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "sorted by path");
    let expected: Vec<&str> = files.keys().map(String::as_str).filter(|name| *name != INDEX).collect();
    assert_eq!(names, expected, "every file but the index, once");
    for file in listed {
        let name = file["path"].as_str().expect("a path");
        let hash = protocol::sha256(&files[name]);
        assert_eq!(
            Some(hash.trim_start_matches("sha256:")),
            file["sha256"].as_str(),
            "{name}"
        );
        assert!(
            matches!(file["source"].as_str(), Some("generated" | "fixture")),
            "{name}"
        );
    }
    assert_eq!(index["digest"].as_str(), Some(protocol::digest_of(&index).as_str()));
    let bundle = backroom_contract::bundle_text();
    assert_eq!(
        index["contract"].as_str(),
        Some(protocol::sha256(bundle.as_bytes()).as_str())
    );
    assert_eq!(index["contract"], index["distribution"]["contract"]);
    assert_eq!(index["format"], protocol::FORMAT);
    assert_eq!(index["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(index["kitAbi"], backroom::extension::ABI);
    assert_eq!(index["distribution"]["kitAbi"], backroom::extension::ABI);
    // `http` follows the bearer mount's version, whatever it is.
    assert_eq!(
        index["http"],
        protocol::major_of(backroom::__wire::protocol::MAIN_API).expect("a version")
    );
    assert_eq!(index["http"], 2);
    assert_eq!(protocol::major_of("/api/admin/v3"), Some(3));
    assert_eq!(protocol::major_of("/api/admin"), None);
    for client in ["spa", "kit", "cli", "agents"] {
        assert!(index["clients"][client].is_object(), "{client}");
    }
}

/// One `routes.json` entry per route, in the table's order, with its visibility and clients.
#[test]
fn routes_cover_the_table() {
    let routes = protocol::routes();
    let entries = routes["routes"].as_array().expect("the routes");
    assert_eq!(entries.len(), ROUTES.len());
    for (entry, route) in entries.iter().zip(ROUTES) {
        assert_eq!(entry["method"], route.method);
        assert_eq!(entry["path"], route.path);
        match route.visibility {
            Visibility::Advertised { does, .. } => assert_eq!(entry["visibility"]["advertised"]["does"], does),
            Visibility::Internal { why } => assert_eq!(entry["visibility"]["internal"]["why"], why),
        }
        assert!(entry["replies"].is_object(), "{} {}", route.method, route.path);
    }
    assert!(
        ROUTES
            .iter()
            .any(|route| matches!(route.visibility, Visibility::Internal { .. }))
    );
}

/// What the SPA calls is promised to it, advertised or not; advertised bearer routes are promised
/// to the CLI and agents; no route is outside every client's promise.
#[test]
fn the_spa_routes_are_promised() {
    let routes = protocol::routes();
    let entries = routes["routes"].as_array().expect("the routes");
    let clients = |method: &str, path: &str| -> Vec<String> {
        let entry = entries
            .iter()
            .find(|entry| entry["method"] == method && entry["path"] == path)
            .unwrap_or_else(|| panic!("{method} {path}"));
        serde_json::from_value(entry["clients"].clone()).expect("a list")
    };
    for (method, path) in [
        ("POST", "/impersonation"),
        ("DELETE", "/impersonation"),
        ("GET", "/banner"),
        ("POST", "/locale"),
    ] {
        let entry = entries
            .iter()
            .find(|entry| entry["method"] == method && entry["path"] == path)
            .unwrap_or_else(|| panic!("{method} {path}"));
        assert!(
            entry["visibility"]["internal"].is_object(),
            "{method} {path} is internal"
        );
        assert_eq!(clients(method, path), ["spa"], "{method} {path}");
    }
    for (entry, route) in entries.iter().zip(ROUTES) {
        let listed: Vec<String> = serde_json::from_value(entry["clients"].clone()).expect("a list");
        assert!(!listed.is_empty(), "{} {}", route.method, route.path);
        let advertised = matches!(route.visibility, Visibility::Advertised { .. });
        let bearer = matches!(route.mount, Mount::Both);
        assert_eq!(
            listed.contains(&"cli".to_owned()) && listed.contains(&"agents".to_owned()),
            advertised && bearer,
            "{} {}",
            route.method,
            route.path
        );
        assert!(listed.contains(&"spa".to_owned()), "{} {}", route.method, route.path);
    }
}

/// Each copied file equals its source, and each exchange is copied.
#[test]
fn copies_are_byte_equal() {
    let root = root();
    let files = protocol::files(&root);
    for (to, from, _) in COPIES {
        assert_eq!(
            files.get(*to),
            Some(&std::fs::read(root.join(from)).expect("the source")),
            "{to}"
        );
    }
    let exchanges = on_disk(&root.join(protocol::EXCHANGES));
    assert!(!exchanges.is_empty());
    for (name, bytes) in &exchanges {
        assert_eq!(files.get(&format!("exchanges/{name}")), Some(bytes), "exchanges/{name}");
    }
    assert_eq!(
        files["contract.schema.json"],
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(backroom_contract::GOLDEN_PATH)).expect("the golden"),
        "the bundle's golden"
    );
}

// --- nothing private --------------------------------------------------------------------------------

/// A rule: what it finds, and which of its matches are allowed anyway.
struct Rule {
    name: &'static str,
    finds: Regex,
    allows: fn(&str) -> bool,
}

/// No match is allowed.
fn none(_: &str) -> bool {
    false
}

/// A token of `x`s only is a stand-in (the lint's own cases hold some).
fn stand_in(token: &str) -> bool {
    token
        .split_once('_')
        .is_some_and(|(_, rest)| rest.chars().all(|c| c == 'x'))
}

/// A bearer header whose value is exactly one `{placeholder}`, or the bare prefix written as
/// `bkrm_…`; anything around either is a credential.
fn placeholder(found: &str) -> bool {
    let value = found.rsplit(char::is_whitespace).next().unwrap_or_default();
    let template = value
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_:.-".contains(c)));
    value == "bkrm_…" || template
}

/// The rules, by name: each finds text that must never be published.
fn rules() -> Vec<Rule> {
    let home = ["/", "Users", "/"].concat();
    let rule = |name: &'static str, pattern: &str, allows: fn(&str) -> bool| Rule {
        name,
        finds: Regex::new(pattern).expect("a rule"),
        allows,
    };
    vec![
        rule("token", r"(?:bkrm|brs|upl)_[A-Za-z0-9_-]{8,}", stand_in),
        rule("app key", r"base64:[A-Za-z0-9+/]{20,}", none),
        rule(
            "credential header",
            r#"(?i)\b(?:set-cookie|cookie|x-xsrf-token|x-csrf-token)"?\s*:\s*"?[^"\s{]"#,
            none,
        ),
        rule(
            "bearer header",
            r#"(?i)\bauthorization"?\s*:\s*"?bearer\s+[^"\s`]+"#,
            placeholder,
        ),
        // The framework names the session cookie after the app: `{app}_session`.
        rule(
            "session cookie",
            r#"(?:XSRF-TOKEN|\b[A-Za-z0-9_-]+_session)=[^;\s"{]"#,
            none,
        ),
        rule("app key name", r"APP_KEY", none),
        rule("password", r#"(?i)"password"\s*:\s*"[^"{]"#, none),
        rule(
            "local path",
            &format!(
                r#"(?:^|["'\s(=]|file://)(?:/home/|/tmp/|/var/|/root/|/opt/|/private/|/srv/|/github/|/builds/|{}|[A-Za-z]:\\)"#,
                regex::escape(&home)
            ),
            none,
        ),
        rule("table", r"\bbackroom_[a-z_]+", none),
        rule("macro", r"#\[backroom::", none),
        rule("hidden module", r"__private|__wire", none),
        rule("contract column", r"contract_json", none),
        rule("job", r"\bbackroom\.run\b", none),
    ]
}

/// Every `(line, rule)` that fires on `text`.
fn findings(rules: &[Rule], text: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (number, line) in text.lines().enumerate() {
        for rule in rules {
            if rule.finds.find_iter(line).any(|found| !(rule.allows)(found.as_str())) {
                found.push((number + 1, rule.name));
            }
        }
    }
    found
}

/// No file holds a credential, a local path or an internal name; a planted one of each kind is
/// found in each kind of file, and only its own rule fires.
#[test]
fn nothing_private() {
    let rules = rules();
    let root = root();
    let mut files = protocol::files(&root);
    files.insert(PACKAGE.into(), packaged());
    // What the directory holds besides, unless this run is rewriting it.
    if !updating() {
        files.insert(
            format!("(on disk) {PACKAGE}"),
            std::fs::read(root.join(PACKAGE)).unwrap(),
        );
        for (name, bytes) in on_disk(&root.join(DIR)) {
            files.entry(format!("(on disk) {name}")).or_insert(bytes);
        }
    }
    let mut problems = Vec::new();
    for (name, bytes) in &files {
        for (line, rule) in findings(&rules, &String::from_utf8_lossy(bytes)) {
            problems.push(format!("{name}:{line}: {rule}"));
        }
    }
    assert!(problems.is_empty(), "private text:\n{}", problems.join("\n"));

    let plants: &[(&str, &str)] = &[
        ("token", r#""note": "bkrm_abcdefgh12""#),
        ("app key", r#""note": "base64:QUJDREVGR0hJSktMTU5PUFFSU1RVVg==""#),
        ("credential header", r#""Cookie": "abc123""#),
        ("bearer header", r#""Authorization": "Bearer abc123""#),
        ("session cookie", "XSRF-TOKEN=abc123"),
        ("session cookie", "shipping_app_session=abc123"),
        ("token", r#""upload": "upl_abcdefgh12""#),
        ("bearer header", r#""Authorization": "Bearer {token}abc123""#),
        ("bearer header", r#""Authorization": "Bearer abc{token}""#),
        ("bearer header", r#""Authorization": "Bearer xbkrm_…""#),
        ("local path", r#""file": "/var/lib/app/notes.txt""#),
        ("local path", r#""file": "/root/notes.txt""#),
        ("local path", r#""file": "/opt/app/notes.txt""#),
        ("local path", r#""file": "/private/var/folders/notes.txt""#),
        ("local path", r#""file": "/github/workspace/notes.txt""#),
        ("local path", r#""file": "/builds/team/app/notes.txt""#),
        ("local path", "dir=/home/someone/app"),
        ("app key name", "APP_KEY"),
        ("password", r#""password": "hunter22""#),
        ("local path", r#""file": "/home/someone/notes.txt""#),
        ("table", "backroom_runs"),
        ("macro", "#[backroom::resource]"),
        ("hidden module", "__wire"),
        ("contract column", "contract_json"),
        ("job", "backroom.run"),
    ];
    let kinds = ["exchanges/", "scenarios/", "examples/", "kit/", "vectors/", "README.md"];
    for kind in kinds {
        let (name, bytes) = files
            .iter()
            .find(|(name, _)| name.starts_with(kind))
            .unwrap_or_else(|| panic!("a file under {kind}"));
        let clean = String::from_utf8_lossy(bytes).into_owned();
        for (rule, plant) in plants {
            let planted = format!("{clean}\n{plant}\n");
            let fired: BTreeSet<&str> = findings(&rules, &planted).into_iter().map(|(_, rule)| rule).collect();
            assert_eq!(fired, BTreeSet::from([*rule]), "{plant} planted in {name}");
        }
    }
    // An allowed placeholder or prefix fires nothing.
    for allowed in [
        r#""Authorization": "Bearer {token}""#,
        r#""X-CSRF-TOKEN": "{stale_csrf}""#,
        "`Bearer bkrm_…`",
        "bkrm_",
        r#""path": "/pages/home/items/sales""#,
        r#""is": "bkrm_xxxxxxxxxx""#,
    ] {
        assert!(findings(&rules, allowed).is_empty(), "{allowed}");
    }
}

/// The write scans first: a generated file with private text leaves the directory untouched.
#[test]
fn a_private_file_is_never_written() {
    let dir = std::env::temp_dir().join(format!("protocol-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    std::fs::write(dir.join("kept.json"), b"{}\n").expect("a file");
    let files = BTreeMap::from([
        ("clean.json".to_owned(), b"{}\n".to_vec()),
        ("leaky.json".to_owned(), br#"{ "note": "bkrm_abcdefgh12" }"#.to_vec()),
    ]);
    let found = write_checked(&dir, &files).expect_err("refused");
    assert_eq!(found, ["leaky.json:1: token"]);
    assert_eq!(
        on_disk(&dir).keys().collect::<Vec<_>>(),
        ["kept.json"],
        "nothing written or removed"
    );
    std::fs::remove_dir_all(&dir).expect("cleaned up");
}

// --- line endings ------------------------------------------------------------------------------------

/// Every published file, and every file it is copied from, keeps LF line endings on every checkout:
/// a Windows checkout that converted them would hold files whose SHA-256 the index doesn't name.
/// Read from `.gitattributes` through git; without git there is nothing to ask.
#[test]
fn the_published_files_keep_lf() {
    let root = root();
    let mut paths: Vec<String> = protocol::files(&root)
        .keys()
        .map(|name| format!("{DIR}/{name}"))
        .collect();
    paths.extend(COPIES.iter().map(|(_, from, _)| (*from).to_owned()));
    paths.extend(
        std::fs::read_dir(root.join(protocol::EXCHANGES))
            .expect("the exchanges")
            .map(|entry| {
                format!(
                    "{}/{}",
                    protocol::EXCHANGES,
                    entry.expect("an entry").file_name().to_string_lossy()
                )
            }),
    );
    paths.push("ui/src/api/contract.schema.json".to_owned());
    paths.push(PACKAGE.to_owned());
    let Ok(output) = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["check-attr", "eol", "--"])
        .args(&paths)
        .output()
    else {
        eprintln!("skipped: no git to read .gitattributes");
        return;
    };
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout);
    let wrong: Vec<&str> = text.lines().filter(|line| !line.ends_with(": eol: lf")).collect();
    assert_eq!(text.lines().count(), paths.len(), "{text}");
    assert!(
        wrong.is_empty(),
        "not kept as LF (.gitattributes):\n{}",
        wrong.join("\n")
    );
}

// --- the distribution -------------------------------------------------------------------------------

/// The built distribution names the same release, contract and kit ABI as the committed index.
/// Without a UI build there is nothing to pair: a local run says so, and CI requires the build.
#[test]
fn the_distribution_pairs_or_skips_unbuilt() {
    let manifest = root().join("crates/backroom/dist/distribution.json");
    let Ok(text) = std::fs::read_to_string(&manifest) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "{} is missing: CI builds the UI before the Rust tests",
            manifest.display()
        );
        eprintln!(
            "skipped: no UI build at {} (run `npm run build` in ui/)",
            manifest.display()
        );
        return;
    };
    let built: Value = serde_json::from_str(&text).expect("the manifest is JSON");
    // The generated index, which the freshness test holds the committed one to.
    let index = index(&protocol::files(&root()));
    let paired = &index["distribution"];
    assert_eq!(built["name"], paired["name"]);
    assert_eq!(built["format"], paired["format"]);
    assert_eq!(built["version"], paired["version"], "the release");
    assert_eq!(built["protocol"]["contract"], paired["contract"], "the contract");
    assert_eq!(built["protocol"]["kitAbi"], paired["kitAbi"], "the kit ABI");
}

#[path = "support/openapi.rs"]
mod openapi;

fn document() -> openapi::Document {
    openapi::Document::new(backroom::__wire::openapi::generic(&backroom_contract::bundle()["$defs"]).unwrap())
}

#[test]
fn bearer_operations_are_complete_and_structurally_valid() {
    let doc = document();
    doc.structure();
    let expected: BTreeSet<_> = ROUTES
        .iter()
        .filter(|r| r.mount == Mount::Both && matches!(r.visibility, Visibility::Advertised { .. }))
        .map(|r| (r.path, r.method.to_ascii_lowercase()))
        .collect();
    let actual: BTreeSet<_> = doc.doc["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, item)| {
            item.as_object()
                .unwrap()
                .keys()
                .map(move |method| (path.as_str(), method.clone()))
        })
        .collect();
    assert_eq!(expected, actual);
    assert_eq!(actual.len(), 65);
    let list = doc.operation("GET", "/api/admin/v2/resources/widgets");
    let template = doc.operation("GET", "/api/admin/v2/resources/widgets/import-template");
    assert_eq!(parameter(template, "mode").unwrap()["required"], true);
    assert_eq!(
        parameter(template, "mode").unwrap()["schema"]["enum"],
        serde_json::json!(["create", "update", "upsert"])
    );
    let export = doc.operation("GET", "/api/admin/v2/resources/widgets/export");
    assert_eq!(
        parameter(export, "with_version").unwrap()["schema"]["enum"],
        serde_json::json!(["0", "1"])
    );
    let tabs = doc.operation("GET", "/api/admin/v2/resources/widgets/records/1/tabs/related");
    let file = doc.request(
        "GET",
        "/api/admin/v2/resources/s/records/1/files/f?trashed=with&download=1",
        &[],
        None,
        false,
    );
    fn parameter<'a>(op: &'a Value, name: &str) -> Option<&'a Value> {
        op["parameters"].as_array().unwrap().iter().find(|p| p["name"] == name)
    }
    assert_eq!(
        parameter(file, "trashed").unwrap()["schema"]["enum"],
        serde_json::json!(["with"])
    );
    let section_file = doc.operation("GET", "/api/admin/v2/pages/p/sections/a/files/f");
    assert!(parameter(section_file, "trashed").is_none());
    assert!(parameter(list, "cursor").is_some() && parameter(tabs, "cursor").is_none());
    assert!(
        tabs["description"]
            .as_str()
            .unwrap()
            .contains("never return next_cursor")
    );
    assert_eq!(list["x-backroom-exclusive"][0], serde_json::json!(["page", "cursor"]));
    assert_eq!(
        doc.doc["components"]["schemas"]["ListReply"]["properties"]["next_cursor"]["type"],
        "string"
    );
    let item = doc.operation("GET", "/api/admin/v2/widgets/orders");
    doc.reply(item, 304, "", &[]);
    let error = doc.response(item, 422);
    assert!(error.to_string().contains("/ItemErrorReply"));
    assert!(
        doc.response(doc.operation("POST", "/api/admin/v2/uploads"), 413)
            .to_string()
            .contains("/UploadTooLarge")
    );
    assert!(
        doc.response(
            doc.operation("POST", "/api/admin/v2/resources/articles/actions/send"),
            409
        )
        .to_string()
        .contains("/AlreadyRanEnvelope")
    );
    for (path, media) in [
        ("widgets/a", "text/csv"),
        ("pages/p/items/a", "text/csv"),
        ("resources/s/records/1/widgets/a", "text/csv"),
        ("resources/s/aggregate", "text/csv"),
        ("resources/s/export", "application/x-ndjson"),
        ("resources/s/records/1/files/f", "image/webp"),
    ] {
        let op = doc.operation("GET", &format!("/api/admin/v2/{path}"));
        assert!(doc.response(op, 200)["content"].get(media).is_some(), "{path}");
    }
    let section = doc.operation("PATCH", "/api/admin/v2/pages/p/sections/a");
    assert!(
        section["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "If-Match" && v["required"] == true)
    );
    let action = doc.operation("POST", "/api/admin/v2/resources/a/actions/b");
    let schema = &action["requestBody"]["content"]["application/json"]["schema"];
    assert_eq!(schema["properties"]["ids"]["type"], "array");
    doc.validate(schema, &serde_json::json!({"ids":[1,"two"]}));
}

fn template(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((literal, after)) = rest.split_once('{') {
        out.push_str(literal);
        let (key, tail) = after.split_once('}').unwrap();
        assert!(!key.is_empty());
        out.push('1');
        rest = tail;
    }
    out + rest
}

fn fill(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(template(s)),
        Value::Array(values) => Value::Array(values.iter().map(fill).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (template(k), fill(v))).collect()),
        _ => value.clone(),
    }
}

fn scenario(doc: &openapi::Document, event: &Value) {
    let method = event["method"].as_str().unwrap();
    let path = event["path"].as_str().unwrap().strip_prefix("{api}").unwrap();
    let uri = format!("{}{}", doc.doc["servers"][0]["url"].as_str().unwrap(), template(path));
    let headers = event["headers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), template(v.as_str().unwrap())))
        .collect::<Vec<_>>();
    let data;
    let input = if event["body"].is_null() {
        None
    } else if let Some(json) = event["body"].get("json") {
        data = fill(json);
        Some(("application/json", &data))
    } else {
        let parts = event["body"]["multipart"].as_array().unwrap();
        let names = parts.iter().map(|p| &p["name"]).collect::<Vec<_>>();
        let media = "multipart/form-data";
        let upload = &doc.operation(method, &uri)["requestBody"]["content"][media];
        assert_eq!(upload["x-backroom-part-order"], serde_json::json!(names));
        assert_eq!(
            upload["x-backroom-part-order"],
            serde_json::json!(["resource", "field", "file"])
        );
        assert!(
            parts[0]["value"].is_string()
                && parts[1]["value"].is_string()
                && parts[2]["file_name"].is_string()
                && parts[2]["content_type"].is_string()
        );
        data = serde_json::json!({"resource":parts[0]["value"],"field":parts[1]["value"],"file":parts[2]["file_name"]});
        Some((media, &data))
    };
    let op = doc.request(method, &uri, &headers, input, false);
    doc.response(op, u16::try_from(event["expect"]["status"].as_u64().unwrap()).unwrap());
}

#[test]
fn downstream_templates_and_exchange_partition() {
    let doc = document();
    let files = protocol::files(&root());
    let downstream: Value = serde_json::from_slice(&files["scenarios/downstream.json"]).unwrap();
    let mut labels = BTreeSet::new();
    let (mut mcp, mut deliver) = (0, 0);
    for event in downstream["events"].as_array().unwrap() {
        match event["kind"].as_str().unwrap() {
            "http" => {
                assert!(labels.insert(event["label"].as_str().unwrap()));
                scenario(&doc, event);
            }
            "mcp" => mcp += 1,
            "deliver" => deliver += 1,
            other => panic!("unclassified event {other}"),
        }
    }
    assert_eq!((labels.len(), mcp, deliver), (55, 9, 5));
    let mut counts = [0usize; 7];
    for (_, bytes) in files.iter().filter(|(k, _)| k.starts_with("exchanges/")) {
        let exchange: Value = serde_json::from_slice(bytes).unwrap();
        for mount in exchange["mounts"].as_array().unwrap() {
            for step in exchange["steps"].as_array().unwrap() {
                let mount = step.get("mount").unwrap_or(mount).as_str().unwrap();
                let path = step["request"]["path"].as_str().unwrap();
                let category = match mount {
                    "session" | "bearer" if path.starts_with("{previous_api}/") => 4,
                    "session" if path.starts_with("{api}/") => 3,
                    "bearer" if path.starts_with("{api}/") => {
                        if let Some(label) = step["scenario"].as_str() {
                            assert!(labels.contains(label));
                            2
                        } else if exchange["name"] == "error-bodies" && step["label"] == "framework" {
                            1
                        } else {
                            0
                        }
                    }
                    "mcp" if path == "{mcp}" => 5,
                    "oauth" if path.starts_with("{oauth}/") => 6,
                    _ => panic!("unclassified {mount} {path}"),
                };
                counts[category] += 1;
            }
        }
    }
    assert_eq!(counts, [25, 1, 3, 16, 4, 6, 1]);
}

/// A create takes an `Idempotency-Key` and its `201` may say `Backroom-Replayed`; the create's dry
/// run, which claims no key, has neither.
#[test]
fn a_create_takes_an_idempotency_key_and_its_dry_run_none() {
    let doc = backroom::__wire::openapi::generic(&backroom_contract::bundle()["$defs"]).unwrap();
    let operation = |path: &str| doc["paths"][path]["post"].clone();
    let headers = |op: &Value| -> Vec<String> {
        op["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|param| param["in"] == "header")
            .map(|param| param["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let create = operation("/resources/{slug}");
    assert!(headers(&create).contains(&"Idempotency-Key".to_owned()), "{create}");
    assert!(headers(&create).contains(&"Backroom-Form-Today".to_owned()), "{create}");
    assert_eq!(
        create["responses"]["201"]["headers"]["Backroom-Replayed"]["schema"],
        serde_json::json!({"type": "string", "enum": ["true"]})
    );
    let dry_run = operation("/resources/{slug}/dry-run");
    assert!(!headers(&dry_run).contains(&"Idempotency-Key".to_owned()), "{dry_run}");
    let replies = dry_run["responses"].as_object().unwrap();
    assert!(
        replies
            .values()
            .all(|reply| reply["headers"].get("Backroom-Replayed").is_none()),
        "{dry_run}"
    );
}
