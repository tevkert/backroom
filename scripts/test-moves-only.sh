#!/usr/bin/env bash
# Tests scripts/moves-only.py on small splits: a clean move passes, and each kind of edit that a
# split must not make fails (or, for a banner or under --lenient, warns).
#
#     scripts/test-moves-only.sh            # VERBOSE=1 also prints why each case passed or failed
#     MOVES_ONLY=path/to/moves-only.py scripts/test-moves-only.sh   # test another copy (a mutant)
set -euo pipefail

# Absolute, because each case runs from its own directory.
script="$(realpath "${MOVES_ONLY:-$(dirname "$0")/moves-only.py}")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
count=0

# case_ NAME EXPECTED OLD NEW [PLAN]: commits OLD as src/m.rs, writes NEW as src/m/one.rs and a
# src/m/mod.rs that declares it, and runs the replay (with --strict when STRICT is set, --lenient
# when LENIENT is set). EXPECTED is pass, fail (exit 1 and "NOT moves only", so a crash doesn't
# count) or warn (exit 0 with a warning).
case_() {
    local name=$1 expected=$2 old=$3 new=$4
    local plan=${5:-$'1-1\nfile src/m/one.rs\n2-99'}
    local dir="$work/$name"
    count=$((count + 1))
    mkdir -p "$dir/src/m"
    git -C "$dir" init -q
    printf '//! m\n%s' "$old" > "$dir/src/m.rs"
    git -C "$dir" add -A
    git -C "$dir" -c user.name=t -c user.email=t@t commit -q -m base
    rm "$dir/src/m.rs"
    printf '//! m\n\nmod one;\n\npub use one::*;\n' > "$dir/src/m/mod.rs"
    printf '%s' "$new" > "$dir/src/m/one.rs"
    local lines
    lines=$(printf '//! m\n%s' "$old" | wc -l)
    printf 'old src/m.rs\nfile src/m/mod.rs\n%s\n' "${plan//99/$lines}" > "$dir/p.plan"
    local output status=0
    output=$(cd "$dir" && python3 "$script" ${STRICT:+--strict} ${LENIENT:+--lenient} HEAD p.plan 2>&1) || status=$?
    local got
    if [ "$status" -eq 1 ] && grep -q '^NOT moves only' <<<"$output"; then
        got=fail
    elif [ "$status" -ne 0 ]; then
        got="crash (exit $status)"
    elif grep -q '^warning:' <<<"$output"; then
        got=warn
    else
        got=pass
    fi
    if [ "$got" = "$expected" ]; then
        echo "ok   $name ($got)"
        if [ -n "${VERBOSE:-}" ]; then
            grep -vE '^(    \+ |src/m/(mod|one)\.rs: [0-9]+ range)' <<<"$output" | sed 's/^/     /'
        fi
    else
        echo "FAIL $name: expected $expected, got $got"
        sed 's/^/     /' <<<"$output"
        failures=$((failures + 1))
    fi
}

clean_old=$'fn a(x: u8, y: u8) -> u8 {\n    x + y\n}\n\nfn b() -> &\'static str {\n    "a, b"\n}\n'
attr_old=$'#[cfg(feature = "a")]\nfn a() {}\nfn b() {}\n'
attr_new=$'fn a() {}\n#[cfg(feature = "a")]\nfn b() {}\n'
attr_plan=$'1-1\nfile src/m/one.rs\n3-3\n2-2\n4-4'
doc_old=$'fn a() {}\n/// Does b.\nfn b() {}\n'
doc_new=$'/// Does b.\nfn a() {}\nfn b() {}\n'
doc_plan=$'1-1\nfile src/m/one.rs\n3-3\n2-2\n4-4'
string_old=$'fn s() -> &\'static str {\n    "l1\n    l2"\n}\n'

# --- What a split may do -----------------------------------------------------------------------

case_ clean-move pass "$clean_old" $'//! one\n\nuse super::*;\n\n'"$clean_old"

case_ added-visibility-and-reflow pass "$clean_old" \
    $'use super::*;\n\npub(super) fn a(\n    x: u8,\n    y: u8,\n) -> u8 {\n    x + y\n}\n\nfn b() -> &\'static str {\n    "a, b"\n}\n'

case_ visibility-on-a-method pass $'impl A {\n    fn a() {}\n}\n' $'impl A {\n    pub(super) fn a() {}\n}\n'

case_ allowed-use pass "$clean_old" $'use super::*;\nuse crate::x::Y;\n\n'"$clean_old" \
    $'1-1\nfile src/m/one.rs\nallow use crate::x::Y;\n2-99'

case_ allowed-header pass "$clean_old" $'//! One, which holds a and b,\n//! on two lines.\n\n'"$clean_old" \
    $'1-1\nfile src/m/one.rs\nallow //! on two lines.\n2-99'

case_ repeated-wrapper pass $'#[cfg(test)]\nmod tests {\n    fn a() {}\n    fn b() {}\n}\n' \
    $'#[cfg(test)]\nmod tests {\n    fn a() {}\n}\n#[cfg(test)]\nmod tests {\n    fn b() {}\n}\n' \
    $'1-1\nfile src/m/one.rs\n2-3 repeat\n4-4\n6-6 repeat\n2-3 repeat\n5-5\n6-6 repeat'

case_ multi-line-string-kept pass "$string_old" "$string_old"

case_ adjacent-ranges-merge pass $'#[cfg(feature = "a")]\nfn a() {}\n' $'#[cfg(feature = "a")]\nfn a() {}\n' \
    $'1-1\nfile src/m/one.rs\n2-2\n3-3'

case_ closing-banner pass $'fn a() {}\n// --- end A\n\nfn b() {}\n' $'fn b() {}\nfn a() {}\n// --- end A\n' \
    $'1-1\nfile src/m/one.rs\n5-5\n2-3'

case_ comment-between-items pass $'fn a() {}\n// about b\nfn b() {}\n' $'// about b\nfn b() {}\nfn a() {}\n' \
    $'1-1\nfile src/m/one.rs\n3-4\n2-2'

case_ escaped-newline-in-string pass $'const S: &str = "a\\\n    b";\nfn a() {}\n' \
    $'use super::*;\n\nconst S: &str = "a\\\n    b";\npub(super) fn a() {}\n'

STRICT=1 case_ marked-edge-strict pass "$attr_old" "$attr_new" $'1-1\nfile src/m/one.rs\n3-3 edge\n2-2 edge\n4-4 edge'

# --- Text a split must not change ----------------------------------------------------------------

case_ string-whitespace fail "$clean_old" $'use super::*;\n'"${clean_old/a, b/a,b}"

case_ string-comma fail $'fn b() -> &\'static str {\n    "a,)"\n}\n' $'fn b() -> &\'static str {\n    "a)"\n}\n'

case_ string-visibility fail $'fn b() -> &\'static str {\n    "pub(super) x"\n}\n' \
    $'fn b() -> &\'static str {\n    "x"\n}\n'

case_ ml-string-dedent fail "$string_old" $'fn s() -> &\'static str {\n    "l1\nl2"\n}\n'

case_ ml-string-blank-line fail "$string_old" $'fn s() -> &\'static str {\n    "l1\n\n    l2"\n}\n'

case_ ml-string-trailing-space fail "$string_old" $'fn s() -> &\'static str {\n    "l1   \n    l2"\n}\n'

case_ raw-string-quote-moves pass $'const S: &str = r#"say "hi"#;\nfn a() {}\n' $'const S: &str = r#"say "hi"#;\nfn a() {}\n'

case_ raw-string-with-quote fail $'const S: &str = r#"a"b\nfn main() {}\n"#;\n' \
    $'const S: &str = r#"a"b\npub(super) fn main() {}\n"#;\n'

case_ raw-string-visibility fail $'const S: &str = r#"\nfn main() {}\n"#;\n' $'const S: &str = r#"\npub(super) fn main() {}\n"#;\n'

case_ visibility-in-string fail $'fn a() -> &\'static str {\n    "l1\n    x"\n}\n' \
    $'fn a() -> &\'static str {\n    "l1\n    pub(super) x"\n}\n'

case_ paren-to-tuple fail $'fn a(x: u8) {\n    let t = (x);\n}\n' $'fn a(x: u8) {\n    let t = (\n        x,\n    );\n}\n'

case_ tuple-to-paren fail $'fn a(x: u8) {\n    let t = (x,);\n}\n' $'fn a(x: u8) {\n    let t = (x);\n}\n'

case_ edited-type fail "$clean_old" "${clean_old/y: u8/y: u16}"

case_ comment-absorbs-line fail $'// note\nfn a() {}\n' $'// note fn a() {}\n'

case_ truncated-tail fail $'fn a() {}\nfn b() {}\n' $'fn a() {}\n'

# --- Reflowed signatures --------------------------------------------------------------------------

case_ reflow-with-edit fail "$clean_old" \
    $'pub(super) fn a(\n    x: u8,\n    y: u16,\n) -> u8 {\n    x + y\n}\n\nfn b() -> &\'static str {\n    "a, b"\n}\n'

case_ reflow-without-visibility fail "$clean_old" \
    $'fn a(\n    x: u8,\n    y: u8,\n) -> u8 {\n    x + y\n}\n\nfn b() -> &\'static str {\n    "a, b"\n}\n'

case_ reflow-comma-into-tuple fail $'fn a(x: (u8)) {}\n' $'pub(super) fn a(\n    x: (u8,),\n) {}\n'

case_ reflow-moves-comma fail $'fn a(x: (u8), y: u8) {}\n' $'pub(super) fn a(\n    x: (u8,),\n    y: u8\n) {}\n'

case_ reflow-splits-string fail $'fn a(x: u8) -> &\'static str { "a b" }\n' \
    $'pub(super) fn a(\n    x: u8,\n) -> &\'static str { "a\nb" }\n'

case_ reflow-comma-in-string fail $'fn a(x: &str = ")") {}\n' $'pub(super) fn a(\n    x: &str = ",)") {}\n'

case_ reflow-double-comma fail $'fn a(x: u8,) {}\n' $'pub(super) fn a(\n    x: u8,,\n) {}\n'

case_ reflow-nested-fn fail $'fn a() {\n    fn helper(x: u8) {}\n}\n' \
    $'fn a() {\n    pub(super) fn helper(\n        x: u8,\n    ) {}\n}\n'

case_ reflow-splits-comment fail $'fn a(x: u8) { /* a b */ }\n' $'pub(super) fn a(\n    x: u8,\n) { /* a\nb */ }\n'

# --- Visibility -----------------------------------------------------------------------------------

case_ visibility-downgrade fail $'pub(crate) fn a() {}\n' $'fn a() {}\n'

case_ visibility-change fail $'pub(crate) fn a() {}\n' $'pub fn a() {}\n'

case_ visibility-pub fail $'fn a() {}\n' $'pub fn a() {}\n'

case_ visibility-on-use fail $'use std::fmt::Write;\nfn a() {}\n' $'pub(crate) use std::fmt::Write;\nfn a() {}\n'

case_ visibility-on-nested-fn fail $'fn a() {\n    fn helper() {}\n}\n' $'fn a() {\n    pub(crate) fn helper() {}\n}\n'

# --- Plumbing -------------------------------------------------------------------------------------

case_ explicit-use fail "$clean_old" $'use super::*;\nuse crate::evil::helper;\n\n'"$clean_old"

case_ allow-other-line fail "$clean_old" $'use super::*;\nuse crate::x::Z;\n\n'"$clean_old" \
    $'1-1\nfile src/m/one.rs\nallow use crate::x::Y;\n2-99'

case_ pub-mod fail "$clean_old" $'pub mod secret;\n'"$clean_old"

case_ foreign-glob fail "$clean_old" $'pub use crate::foo::*;\n'"$clean_old"

case_ use-super-in-nested-mod fail $'mod inner {\n    fn f() {}\n}\n' $'mod inner {\n    use super::*;\n    fn f() {}\n}\n'

case_ use-crate-in-fn fail $'fn f() {\n    g();\n}\n' $'fn f() {\n    use crate::*;\n    g();\n}\n'

case_ late-header fail "$clean_old" "$clean_old"$'//! late\n'

case_ two-line-header fail $'fn a() {}\n' $'//! one\n//! fn a is now unsafe to call\nfn a() {}\n'

case_ allowed-header-late fail $'fn a() {}\n' $'//! one\nfn a() {}\n//! two\n' $'1-1\nfile src/m/one.rs\nallow //! two\n2-99'

case_ header-plain-comment fail "$clean_old" $'// one\n'"$clean_old"

# --- Ranges ---------------------------------------------------------------------------------------

case_ duplicated-range fail $'fn a() {}\n' $'fn a() {}\nfn a() {}\n' $'1-1\nfile src/m/one.rs\n2-2\n2-2'

case_ unused-line fail $'fn a() {}\nfn b() {}\n' $'fn a() {}\n' $'1-1\nfile src/m/one.rs\n2-2'

case_ repeat-on-an-item fail $'fn a() {}\n' $'fn a() {}\nfn a() {}\n' $'1-1\nfile src/m/one.rs\n2-2 repeat\n2-2 repeat'

case_ string-lines-reordered fail $'const S: &str = "l1\nl2\nl3";\n' $'const S: &str = "l1\nl3";\nl2\n' \
    $'1-1\nfile src/m/one.rs\n2-2\n4-4\n3-3'

case_ statement-reorder fail $'fn a() {\n    one();\n    two();\n}\n' $'fn a() {\n    two();\n    one();\n}\n' \
    $'1-1\nfile src/m/one.rs\n2-2\n4-4\n3-3\n5-5'

case_ statement-repeat fail $'fn a() {\n    n += 1;\n}\n' $'fn a() {\n    n += 1;\n    n += 1;\n}\n' \
    $'1-1\nfile src/m/one.rs\n2-2\n3-3 repeat\n3-3 repeat\n4-4'

case_ macro-body-reorder fail $'macro_rules! m {\n    () => {\n        a();\n        b();\n    };\n}\n' \
    $'macro_rules! m {\n    () => {\n        b();\n        a();\n    };\n}\n' $'1-1\nfile src/m/one.rs\n2-3\n5-5\n4-4\n6-99'

case_ inner-attribute-moved fail $'#![allow(dead_code)]\nfn a() {}\n' $'fn a() {}\n#![allow(dead_code)]\n'

case_ item-changes-module fail $'mod a {\n    fn x() {}\n}\nmod b {\n}\n' $'mod a {\n}\nmod b {\n    fn x() {}\n}\n' \
    $'1-1\nfile src/m/one.rs\n2-2 repeat\n4-4 repeat\n5-5 repeat\n3-3\n6-6 repeat'

case_ item-leaves-its-module fail $'mod inner {\n    fn f() {}\n}\nfn g() {}\n' $'mod inner {\n}\nfn f() {}\nfn g() {}\n' \
    $'1-1\nfile src/m/one.rs\n2-2 repeat\n4-4 repeat\n3-3\n5-5'

# --- Edges ----------------------------------------------------------------------------------------

case_ detached-attribute fail "$attr_old" "$attr_new" "$attr_plan"

case_ detached-doc fail "$doc_old" "$doc_new" "$doc_plan"

case_ edge-start-only fail "$attr_old" "$attr_new" $'1-1\nfile src/m/one.rs\n3-3\n2-2 edge\n4-4'

case_ edge-end-only fail "$attr_old" "$attr_new" $'1-1\nfile src/m/one.rs\n3-3 edge\n2-2\n4-4'

case_ attribute-behind-comment fail $'#[cfg(test)]\n// helper\nfn a() {}\nfn b() {}\n' \
    $'fn a() {}\n#[cfg(test)]\n// helper\nfn b() {}\n' $'1-1\nfile src/m/one.rs\n4-4\n2-3\n5-5'

case_ multi-line-attribute fail $'#[cfg(any(\n    test,\n    feature = "x"\n))]\nfn a() {}\nfn b() {}\n' \
    $'fn a() {}\n#[cfg(any(\n    test,\n    feature = "x"\n))]\nfn b() {}\n' $'1-1\nfile src/m/one.rs\n6-6\n2-5\n7-7'

case_ block-doc fail $'/** Doc a */\nfn a() {}\nfn b() {}\n' $'fn a() {}\n/** Doc a */\nfn b() {}\n' \
    $'1-1\nfile src/m/one.rs\n3-3\n2-2\n4-4'

case_ multi-line-block-doc fail $'/**\n * Doc a\n */\nfn a() {}\nfn b() {}\n' $'fn a() {}\n/**\n * Doc a\n */\nfn b() {}\n' \
    $'1-1\nfile src/m/one.rs\n5-5\n2-4\n6-6'

case_ repeated-attribute fail $'#[cfg(test)]\nfn a() {}\nfn b() {}\n' $'#[cfg(test)]\nfn a() {}\n#[cfg(test)]\nfn b() {}\n' \
    $'1-1\nfile src/m/one.rs\n2-2 repeat\n3-3\n2-2 repeat\n4-4'

LENIENT=1 case_ detached-attribute-lenient warn "$attr_old" "$attr_new" "$attr_plan"

LENIENT=1 case_ detached-doc-lenient warn "$doc_old" "$doc_new" "$doc_plan"

LENIENT=1 case_ two-line-header-lenient warn $'fn a() {}\n' $'//! one\n//! two\nfn a() {}\n'

case_ banner-left-behind warn $'fn a() {}\n// --- B\nfn b() {}\n' $'fn b() {}\nfn a() {}\n// --- B\n' \
    $'1-1\nfile src/m/one.rs\n4-4\n2-3'

STRICT=1 case_ banner-left-behind-strict fail $'fn a() {}\n// --- B\nfn b() {}\n' $'fn b() {}\nfn a() {}\n// --- B\n' \
    $'1-1\nfile src/m/one.rs\n4-4\n2-3'

if [ "$failures" -ne 0 ]; then
    echo "$failures of $count case(s) failed"
    exit 1
fi
echo "all $count cases behave"
