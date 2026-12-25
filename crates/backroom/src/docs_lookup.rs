//! `backroom:docs [TOPIC]`: a type's entry in the bundled API reference, from the terminal, so
//! an agent or a person finds a builder's exact calls without searching the crate's sources.

/// The reference this crate ships, version-matched with its code.
const REFERENCE: &str = include_str!("../docs/reference.md");

/// The heading that holds the exact signatures.
const SIGNATURES: &str = "## Exact signatures";

/// One heading of the reference: its level, its text, the name a reader looks it up by (its first
/// code span up to `<`, `(` or a space), and its line range.
struct Heading<'a> {
    level: usize,
    text: &'a str,
    name: Option<&'a str>,
    start: usize,
}

fn headings<'a>(lines: &[&'a str]) -> Vec<Heading<'a>> {
    let mut fenced = false;
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let level = line.bytes().take_while(|byte| *byte == b'#').count();
        if level == 0 || line.as_bytes().get(level) != Some(&b' ') {
            continue;
        }
        let text = line[level + 1..].trim();
        let name = text
            .split('`')
            .nth(1)
            .map(|span| span.split(['<', '(', ' ']).next().unwrap_or(span))
            .filter(|name| !name.is_empty());
        found.push(Heading {
            level,
            text,
            name,
            start: index,
        });
    }
    found
}

/// The topic a reader typed, as the reference names it: `backroom::data::ValueCard`, `ValueCard`
/// and `valuecard` are the same.
fn normalize(topic: &str) -> String {
    let last = topic.rsplit("::").next().unwrap_or(topic);
    last.split(['<', '('])
        .next()
        .unwrap_or(last)
        .trim()
        .to_ascii_lowercase()
}

/// The exact signatures the reference lists for `topic`'s type, with their owner line.
fn signatures(lines: &[&str], topic: &str) -> Option<String> {
    let start = lines.iter().position(|line| *line == SIGNATURES)?;
    let mut fenced = false;
    let mut owner_matches = false;
    let mut out = String::new();
    for line in &lines[start + 1..] {
        if line.starts_with("## ") {
            break;
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if !fenced || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            owner_matches = normalize(line) == topic;
            if owner_matches {
                out.push_str(line);
                out.push('\n');
            }
        } else if owner_matches {
            out.push_str(line);
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What `backroom:docs <topic>` prints: the type's exact signatures, then its section (its own
/// lines and its subsections'), or else every line of the reference that names it. `None` when
/// the reference never mentions it.
pub(crate) fn entry(topic: &str) -> Option<String> {
    entry_in(REFERENCE, topic)
}

fn entry_in(reference: &str, topic: &str) -> Option<String> {
    let lines: Vec<&str> = reference.lines().collect();
    let wanted = normalize(topic);
    if wanted.is_empty() {
        return None;
    }
    let mut out = String::new();
    if let Some(found) = signatures(&lines, &wanted) {
        out.push_str("Exact signatures:\n\n");
        out.push_str(&found);
        out.push('\n');
    }
    let all = headings(&lines);
    if let Some((index, heading)) = all
        .iter()
        .enumerate()
        .find(|(_, heading)| heading.name.is_some_and(|name| name.to_ascii_lowercase() == wanted))
    {
        let end = all[index + 1..]
            .iter()
            .find(|next| next.level <= heading.level)
            .map_or(lines.len(), |next| next.start);
        out.push_str(&format!("reference.md, line {}:\n\n", heading.start + 1));
        out.push_str(lines[heading.start..end].join("\n").trim_end());
        out.push('\n');
        return Some(out);
    }
    // No section of its own (a value type listed inside another's): the lines that name it.
    let mut section = "";
    let mut matched = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(heading) = all.iter().find(|heading| heading.start == index) {
            section = heading.text;
            continue;
        }
        if names(&line.to_ascii_lowercase(), &wanted) {
            matched.push(format!("line {} ({section}): {}", index + 1, line.trim()));
        }
    }
    if !matched.is_empty() {
        out.push_str("Mentioned in reference.md:\n\n");
        out.push_str(&matched.join("\n"));
        out.push('\n');
    }
    (!out.is_empty()).then_some(out)
}

/// Whether `line` (lowercased) names the identifier `wanted` in code: in a code span (`` `Gizmo` ``,
/// `` `Gizmo<T>` ``, `` `Gizmo(..)` ``, `` `data::Gizmo` ``) or as a path's segment (`Gizmo::new`),
/// never as the start of a longer name (`Giz` doesn't name `Gizmo`).
fn names(line: &str, wanted: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(wanted).any(|(at, _)| {
        let before = &line[..at];
        let after = &line[at + wanted.len()..];
        if before.chars().next_back().is_some_and(ident) {
            return false;
        }
        let path = after.starts_with("::");
        let code = before.ends_with('`') || before.ends_with("::");
        path || (code && after.starts_with(['`', '<', '(']))
    })
}

/// Every name `backroom:docs` looks up, in the reference's order: each section's, then each type
/// that only has exact signatures.
pub(crate) fn topics() -> Vec<&'static str> {
    topics_in(REFERENCE)
}

fn topics_in(reference: &str) -> Vec<&str> {
    let lines: Vec<&str> = reference.lines().collect();
    let mut names: Vec<&str> = Vec::new();
    for heading in headings(&lines) {
        if let Some(name) = heading.name
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    for owner in signature_owners(&lines) {
        if !names.iter().any(|name| name.eq_ignore_ascii_case(owner)) {
            names.push(owner);
        }
    }
    names
}

/// The types the exact signatures list, by their last path segment.
fn signature_owners<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let Some(start) = lines.iter().position(|line| *line == SIGNATURES) else {
        return Vec::new();
    };
    let mut fenced = false;
    let mut owners = Vec::new();
    for line in &lines[start + 1..] {
        if line.starts_with("## ") {
            break;
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced && !line.trim().is_empty() && !line.starts_with(' ') {
            let last = line.rsplit("::").next().unwrap_or(line);
            let name = last.split(['<', '(', ' ']).next().unwrap_or(last).trim();
            if !name.is_empty() {
                owners.push(name);
            }
        }
    }
    owners
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_prints_its_signatures_and_its_section() {
        let found = entry("DashboardBuilder").expect("the dashboard's entry");
        assert!(
            found.contains("pub const fn columns(self, columns: u8) -> Self"),
            "{found}"
        );
        assert!(found.contains("### `DashboardBuilder`"), "{found}");
        assert!(!found.contains("### `BoardFilter`"), "its section only: {found}");
        assert_eq!(
            entry("backroom::layout::DashboardBuilder"),
            entry("dashboardbuilder"),
            "a path and any case name the same type"
        );
    }

    #[test]
    fn a_section_holds_its_subsections() {
        let fields = entry("Fields").expect("the fields entry");
        assert!(fields.contains("pub fn computed<R, V, F>"), "{fields}");
        assert!(
            fields.contains("### `ComputedPatch`"),
            "a subsection is part of its section"
        );
        assert!(!fields.contains("## `Filter`"), "the next section isn't");
    }

    #[test]
    fn a_type_without_a_section_shows_the_lines_that_name_it() {
        let reference = "# R\n\n## `Things`\n\n- `Gizmo::new(..)` makes one.\n- unrelated\n";
        let found = entry_in(reference, "Gizmo").expect("mentioned");
        assert!(
            found.contains("line 5 (`Things`): - `Gizmo::new(..)` makes one."),
            "{found}"
        );
        assert!(!found.contains("unrelated"));
        assert_eq!(entry_in(reference, "Sprocket"), None);
        assert_eq!(entry_in(reference, ""), None);
    }

    #[test]
    fn a_mention_names_the_whole_identifier() {
        let reference = "# R\n\n## `Things`\n\n- `ValueCard::new(..)` makes one.\n- `Value` is plain.\n- `data::Value<T>` too.\n- `Value(..)` builds it.\n- in prose, Value is ignored.\n";
        let found = entry_in(reference, "Value").expect("mentioned");
        assert!(!found.contains("ValueCard"), "a longer name isn't this one: {found}");
        assert!(found.contains("`Value` is plain."), "{found}");
        assert!(found.contains("`data::Value<T>` too."), "{found}");
        assert!(found.contains("`Value(..)` builds it."), "{found}");
        assert!(!found.contains("in prose"), "{found}");
        assert_eq!(entry_in(reference, "Valu"), None, "a prefix names nothing");
        let path = entry_in(reference, "ValueCard").expect("a path segment");
        assert!(path.contains("`ValueCard::new(..)`"), "{path}");
    }

    #[test]
    fn a_type_with_only_signatures_is_a_topic() {
        let reference = "# R\n\n## Exact signatures\n\n```text\nbackroom::data::Num\n    pub fn int(value: i64) -> Self\nbackroom::Fields\n```\n\n## `Fields`\n\nText.\n";
        let names = topics_in(reference);
        assert_eq!(names, ["Fields", "Num"], "{names:?}");
        let real = topics();
        for name in ["Num", "BackroomError", "ActionResponse"] {
            assert!(real.contains(&name), "{name}: {real:?}");
            assert!(entry(name).is_some(), "{name} has an entry");
        }
    }

    #[test]
    fn every_section_is_a_topic() {
        let names = topics();
        for name in ["BackroomPanel", "Options", "Fields", "ValueCard", "DashboardBuilder"] {
            assert!(names.contains(&name), "{name}: {names:?}");
        }
        assert!(
            names.iter().all(|name| entry(name).is_some()),
            "each topic has an entry"
        );
    }
}
