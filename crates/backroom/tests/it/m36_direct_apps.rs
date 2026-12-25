//! Every test app built straight from laravel's `Application::configure` installs the wire contract
//! check, as every `common::configure*` app does. The check does nothing for an app that never
//! answers an API request, so a boot-only app installs it too, and no list has to be kept.

use std::path::Path;

/// The names `Application` goes by in `text`: itself, and any `use … Application as Name`.
fn names_of_application(text: &str) -> Vec<String> {
    let mut names = vec!["Application".to_owned()];
    for line in text.lines().map(str::trim).filter(|line| !line.starts_with("//")) {
        let mut rest = line;
        while let Some(at) = rest.find("Application as ") {
            let alias: String = rest[at + "Application as ".len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !alias.is_empty() {
                names.push(alias);
            }
            rest = &rest[at + 1..];
        }
    }
    names
}

/// The lines of `text` that build an app straight from `configure()` without the check, by line
/// number. Comments are skipped, and an aliased `Application` is followed.
fn bare_sites(text: &str) -> (usize, Vec<usize>) {
    let names = names_of_application(text);
    let mut sites = 0;
    let mut bare = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or_default();
        for name in &names {
            let needle = format!("{name}{}", "::configure()");
            let found = code.matches(&needle).count();
            if found == 0 {
                continue;
            }
            sites += found;
            // `wire_override` installs the check too, with a contract of the test's own.
            let wrapped = code.matches(&format!("with_wire_contract({needle})")).count()
                + code.matches(&format!("wire_override({needle}")).count();
            if found != wrapped {
                bare.push(number + 1);
            }
        }
    }
    (sites, bare)
}

#[test]
fn the_scan_skips_comments_and_follows_aliases() {
    let configure = "::configure()";
    let comment =
        format!("// let app = Application{configure};\nlet app = with_wire_contract(Application{configure});");
    assert_eq!(bare_sites(&comment), (1, vec![]));
    let aliased = format!("use laravel::foundation::{{Application as App}};\nlet app = App{configure}.create();");
    assert_eq!(bare_sites(&aliased), (1, vec![2]));
    let wrapped =
        format!("use laravel::foundation::Application as App;\nlet app = with_wire_contract(App{configure});");
    assert_eq!(bare_sites(&wrapped), (1, vec![]));
    let overridden = format!("let app = wire_override(Application{configure}, |_| {{}});");
    assert_eq!(bare_sites(&overridden), (1, vec![]));
}

#[test]
fn every_direct_app_checks_the_wire_contract() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut sites = 0;
    let mut bare = Vec::new();
    let mut stack = vec![dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("the tests directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a test file");
            let (found, lines) = bare_sites(&text);
            sites += found;
            bare.extend(lines.into_iter().map(|line| format!("{}:{line}", path.display())));
        }
    }
    assert!(
        sites >= 50,
        "found only {sites} direct apps; the scan is looking in the wrong place"
    );
    assert!(
        bare.is_empty(),
        "these apps don't check the wire contract; build them with \
         `crate::common::with_wire_contract(Application::configure())`:\n{}",
        bare.join("\n")
    );
}
