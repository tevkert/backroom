//! A traced body does on a normal request what it did before it was traced: a detail is formatted
//! only inside a closure the collector calls, or in a branch that runs only while an explanation is
//! collecting. The check counter can't see a format that builds no check, so this reads the
//! source: every `format!` in a function generic over `Trace` must sit in one of those places.
//! The MCP tool builders format their tools' descriptions and titles, which are the reply; those
//! are pinned by count, so a new one is looked at.

use std::path::Path;

/// Traced functions whose formats build the reply, with how many they have.
const REPLY_FORMATS: &[(&str, usize)] = &[
    ("resource_tools_traced", 24),
    ("relation_builtin_tools_traced", 5),
    ("page_action_tools_traced", 4),
];

#[test]
fn a_traced_body_formats_only_for_an_explanation() {
    let mut found = Vec::new();
    collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    let mut unexplained = Vec::new();
    let mut reply = std::collections::BTreeMap::new();
    for (place, function) in found {
        if REPLY_FORMATS.iter().any(|(name, _)| *name == function) {
            *reply.entry(function).or_insert(0usize) += 1;
        } else {
            unexplained.push(format!("{place} in `{function}`"));
        }
    }
    assert!(
        unexplained.is_empty(),
        "a traced body formats outside a detail closure or an explain-only branch:\n{}",
        unexplained.join("\n")
    );
    for (name, count) in REPLY_FORMATS {
        assert_eq!(
            reply.get(*name).copied().unwrap_or(0),
            *count,
            "the reply formats of `{name}`"
        );
    }
}

/// Every unguarded `format!` in a traced function under `dir`: `file:line` and the function.
fn collect(dir: &Path, found: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).expect("source dir").flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = std::fs::read_to_string(&path).expect("source");
            for (line, function) in unguarded(&source) {
                found.push((format!("{}:{line}", path.display()), function));
            }
        }
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `source` with comments and the insides of string and char literals blanked, so that what's
/// left is code; newlines are kept, so lines still count.
fn code_only(source: &str) -> Vec<char> {
    let src: Vec<char> = source.chars().collect();
    let mut out = src.clone();
    let blank = |out: &mut Vec<char>, from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != '\n' {
                *c = ' ';
            }
        }
    };
    let starts = |i: usize, text: &str| text.chars().enumerate().all(|(k, c)| src.get(i + k) == Some(&c));
    let find = |from: usize, text: &str| (from..src.len()).find(|&i| starts(i, text)).unwrap_or(src.len());
    let mut i = 0;
    while i < src.len() {
        let ident_before = i > 0 && is_ident(src[i - 1]);
        if starts(i, "//") {
            let end = find(i, "\n");
            blank(&mut out, i, end);
            i = end;
        } else if starts(i, "/*") {
            let end = (find(i, "*/") + 2).min(src.len());
            blank(&mut out, i, end);
            i = end;
        } else if src[i] == 'r'
            && (!ident_before || (src[i - 1] == 'b' && !(i > 1 && is_ident(src[i - 2]))))
            && matches!(src.get(i + 1), Some('"' | '#'))
        {
            let hashes = (i + 1..src.len()).take_while(|&k| src[k] == '#').count();
            if src.get(i + 1 + hashes) != Some(&'"') {
                i += 1;
                continue;
            }
            let close: String = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
            let open = i + 2 + hashes;
            let end = find(open, &close);
            blank(&mut out, open, end);
            i = end + close.chars().count();
        } else if src[i] == '"' {
            let mut k = i + 1;
            while k < src.len() && src[k] != '"' {
                k += if src[k] == '\\' { 2 } else { 1 };
            }
            blank(&mut out, i + 1, k);
            i = k + 1;
        } else if src[i] == '\'' {
            // A char literal (`'x'`, `'\n'`, `'\u{2192}'`), not a lifetime.
            let end = if src.get(i + 1) == Some(&'\\') {
                (i + 2..src.len()).find(|&k| src[k] == '\'')
            } else {
                (src.get(i + 2) == Some(&'\'')).then_some(i + 2)
            };
            match end {
                Some(end) => {
                    blank(&mut out, i + 1, end);
                    i = end + 1;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The text before `at`, without trailing whitespace.
fn before(code: &[char], at: usize) -> String {
    code[..at].iter().collect::<String>().trim_end().to_owned()
}

/// Whether `header` (an expression's text before a block) opens a closure whose body runs on into
/// the block: a parameter list in no group that closes before the block.
fn opens_closure(header: &[char]) -> bool {
    header.iter().enumerate().any(|(i, c)| {
        if *c != '|' {
            return false;
        }
        let lead = header[..i].iter().collect::<String>();
        let lead = lead.trim_end();
        let params = lead.is_empty() || lead.ends_with(['(', ',', '=']) || lead.ends_with("move");
        let mut depth = 0i32;
        let still_open = header[i..].iter().all(|c| {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            depth >= 0
        });
        params && still_open
    })
}

/// Each `format!` in a function generic over `Trace` that isn't in a closure or an explain-only
/// branch: its line and the function.
fn unguarded(source: &str) -> Vec<(usize, String)> {
    let code = code_only(source);
    let text: String = code.iter().collect();
    let line = |at: usize| code[..at].iter().filter(|c| **c == '\n').count() + 1;
    let word_at = |at: usize, word: &str| {
        word.chars().enumerate().all(|(k, c)| code.get(at + k) == Some(&c))
            && (at == 0 || !is_ident(code[at - 1]))
            && !code.get(at + word.chars().count()).is_some_and(|c| is_ident(*c))
    };
    let mut found = Vec::new();
    let mut at = 0;
    while at < code.len() {
        if !word_at(at, "fn") {
            at += 1;
            continue;
        }
        let name: String = code[at + 2..]
            .iter()
            .skip_while(|c| c.is_whitespace())
            .take_while(|c| is_ident(**c))
            .collect();
        // The signature runs to the body's brace (or to `;` for a declaration).
        let mut depth = 0i32;
        let mut k = at + 2;
        let body = loop {
            match code.get(k) {
                None | Some(';') if depth <= 0 => break None,
                None => break None,
                Some('-') if code.get(k + 1) == Some(&'>') => k += 1,
                Some('(' | '<' | '[') => depth += 1,
                Some(')' | '>' | ']') => depth -= 1,
                Some('{') if depth <= 0 => break Some(k),
                _ => {}
            }
            k += 1;
        };
        let Some(body) = body else {
            at = k;
            continue;
        };
        let signature = &code[at..body];
        let traced = (0..signature.len()).any(|i| {
            signature[i..].starts_with(&['T', 'r', 'a', 'c', 'e'])
                && (i == 0 || !is_ident(signature[i - 1]))
                && !signature.get(i + 5).is_some_and(|c| is_ident(*c))
        });
        if !traced {
            at = body;
            continue;
        }
        let mut open: Vec<usize> = Vec::new();
        let mut k = body;
        while k < code.len() {
            match code[k] {
                '(' | '{' | '[' => open.push(k),
                ')' | '}' | ']' => {
                    open.pop();
                    if open.is_empty() {
                        break;
                    }
                }
                _ if word_at(k, "format") && code.get(k + 6) == Some(&'!') => {
                    let guarded = before(&code, k).ends_with('|')
                        || open.iter().rev().any(|&opener| {
                            let start = text[..opener].rfind([';', '{', '}']).map_or(0, |s| s + 1);
                            let header = &code[start..opener];
                            before(&code, opener).ends_with('|')
                                || opens_closure(header)
                                || (code[opener] == '{' && header.iter().collect::<String>().contains("explain()"))
                        });
                    if !guarded {
                        found.push((line(k), name.clone()));
                    }
                }
                _ => {}
            }
            k += 1;
        }
        at = k;
    }
    found
}
