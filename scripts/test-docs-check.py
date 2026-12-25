#!/usr/bin/env python3
"""Tests the pieces of scripts/docs_check.py (and the public item list it shares with
scripts/compat) on small fixtures under scripts/fixtures/.

    python3 -I scripts/test-docs-check.py             # VERBOSE=1 prints each case
"""
import copy
import importlib.util
import json
import os
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.join(HERE, "fixtures")
spec = importlib.util.spec_from_file_location("docs_check", os.path.join(HERE, "docs_check.py"))
dc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dc)
SAMPLE = os.path.join(FIXTURES, "public-api", "sample.json")

failures = []


def case(name, ok, detail=""):
    if not ok:
        failures.append(name)
    if not ok or os.environ.get("VERBOSE"):
        print(f"{'ok  ' if ok else 'FAIL'} {name}" + (f"\n       {detail}" if detail and not ok else ""))


def public_api_golden():
    """`public-api.py` prints the committed golden on the committed sample, byte for byte."""
    sample = os.path.join(FIXTURES, "public-api", "sample.json")
    golden = open(os.path.join(FIXTURES, "public-api", "sample.golden.txt")).read()
    proc = subprocess.run([sys.executable, "-I", os.path.join(HERE, "public-api.py"), sample],
                          capture_output=True, text=True)
    case("public-api.py: the sample's item list", proc.stdout == golden,
         f"exit {proc.returncode}; got:\n{proc.stdout}{proc.stderr}")


def call_grammar():
    """Only call syntax names a method; signatures, attributes, macro and call arguments, bare
    names and other types' paths don't."""
    r, b = True, False  # whether the first call had a receiver
    cases = [
        ("fn options(o: &mut Options<Self>)", []),
        ("fn policy()", []),
        ("#[input(long_text)]", []),
        ("impersonation::<User>(|i| ..)", [([], ["impersonation"], b)]),
        ("rules![max_length(200)]", []),
        ("main", []), ("false", []), ("POST", []), ("label", []),
        ("o.related(..).label(..)", [([], ["related", "label"], r)]),
        (".allow([\"role\"], ops)", [([], ["allow"], r)]),
        ("Metric::count(label)", [(["Metric"], ["count"], b)]),
        ("Metric::trend(label, M::date)", [(["Metric"], ["trend"], b)]),
        ("Tone::Warning", []),
        ("Range::Days(30)", [(["Range"], ["Days"], b)]),
        ("field(M::col).eq(v)", [([], ["field", "eq"], b)]),
        ("q.data::<M>(ctx)", [([], ["data"], r)]),
        ("Options<M>", []),
        ("label(..)`, `help(..)", [([], ["label"], b), ([], ["help"], b)]),
        ("Policy::admins().allow([\"reporter\"], Ops::READ | Ops::CREATE)", [(["Policy"], ["admins", "allow"], b)]),
        ("tenancy(Tenancy::claim(\"team_id\").exempt([\"platform\"]))", [([], ["tenancy"], b)]),
        ("ChartData::line()", [(["ChartData"], ["line"], b)]),
        ("filter_with(reads, shape, |ctx| ..)", [([], ["filter_with"], b)]),
        # A receiver and a bare call are told apart: only a bare one can be a crate function.
        (".slug(..)", [([], ["slug"], r)]),
        ("slug(..)", [([], ["slug"], b)]),
        # Lifetimes aren't char literals, and a string's escaped quote doesn't end it.
        ("foo(&'static str).bar()", [([], ["foo", "bar"], b)]),
        ('foo("a\\"b").bar()', [([], ["foo", "bar"], b)]),
        ("foo('x').bar()", [([], ["foo", "bar"], b)]),
        ("foo('\\'').bar()", [([], ["foo", "bar"], b)]),
        ("Gadget::<'a>::new(\"x\").size(2)", [(["Gadget"], ["new", "size"], b)]),
    ]
    for span, expected in cases:
        got = dc.chains(span)
        case(f"chains: `{span}`", got == expected, f"got {got}, expected {expected}")


def reference_on_sample(text=None, families=None, doc=None):
    module = dc.public_api()
    if doc is None:
        api = dc.load_api(SAMPLE, module)
    else:
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            json.dump(doc, f)
        try:
            api = dc.load_api(f.name, module)
        finally:
            os.unlink(f.name)
    text = text if text is not None else open(os.path.join(FIXTURES, "docs-check", "reference.md")).read()
    families_text = families if families is not None else open(os.path.join(FIXTURES, "docs-check", "families.toml")).read()
    fam, excluded = dc.load_families(families_text)
    return dc.reference_findings(api, text, fam, excluded)


def has(problems, *needles):
    return any(all(n in p for n in needles) for p in problems)


def reference_comparison():
    """Both directions, per owner, on the sample crate's JSON and a small reference."""
    base = open(os.path.join(FIXTURES, "docs-check", "reference.md")).read()
    families = open(os.path.join(FIXTURES, "docs-check", "families.toml")).read()
    got = reference_on_sample()
    case("reference: the sample's reference is complete", got == [], "\n".join(got))

    got = reference_on_sample(base.replace("then `g.tweak()` in place", "then in place"))
    case("reference: a missing method is undocumented", has(got, "undocumented `Gadget::tweak`"), "\n".join(got))

    got = reference_on_sample(base.replace("`.size(n)`", "`size`"))
    case("reference: a bare name documents nothing", has(got, "undocumented `Gadget::size`"), "\n".join(got))

    got = reference_on_sample(base.replace("in place.", "in place; `.sparkle()`."))
    case("reference: a call with no method is stale", has(got, "stale `Gadget::sparkle(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("in place.", "in place; `g.helper()`."))
    case("reference: a crate function's name doesn't excuse a call on a receiver",
         has(got, "stale `Gadget::helper(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("in place.", "in place; `helper()` stays a crate function."))
    case("reference: a bare call to a crate-root function is no method", got == [], "\n".join(got))

    case("reference: only the crate root's and the prelude's functions are called unqualified",
         dc.Api.unqualified("backroom::field") and dc.Api.unqualified("backroom::prelude::field")
         and not dc.Api.unqualified("backroom::widgets::slug") and not dc.Api.unqualified("backroom::a::prelude::x"))

    got = reference_on_sample(base.replace("documents nothing;", "documents nothing, and `Gadget::sparkle()` is checked anyway;"))
    case("reference: a qualified call outside any owner section is checked",
         has(got, "reference.md:5: stale `Gadget::sparkle(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("documents nothing;", "documents nothing, and `Gadget::new(..).polish()` is checked anyway;"))
    case("reference: a qualified chain outside any owner section follows the returned type",
         has(got, "stale `Gadget::polish(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("`.count()` — read-only", "`.count()` — read-only; `Gadget::sparkle()` isn't this owner's"))
    case("reference: a qualified call in another owner's section is checked",
         has(got, "stale `Gadget::sparkle(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("- `.count()` — read-only", "- `.size(n)` — read-only"))
    case("reference: a name another owner has doesn't count here",
         has(got, "undocumented `Globbed::count`") and has(got, "stale `Globbed::size(..)`"), "\n".join(got))

    got = reference_on_sample(base.replace("### `Globbed`", "### Globbed"))
    case("reference: a family with no section", has(got, "no heading whose first code span is `Globbed`"), "\n".join(got))

    got = reference_on_sample(base + "\n## `Gadget` again\n")
    case("reference: two sections for one family", has(got, "a second section for `Gadget`"), "\n".join(got))

    got = reference_on_sample(families=families.replace("[family.Gadget]\nsection = \"Gadget\"\n", ""))
    case("reference: a builder type that's neither covered nor excluded", has(got, "new builder type `sample::Renamed`"), "\n".join(got))

    got = reference_on_sample(families=families + "\n[excluded]\nGizmo = \"gone\"\n")
    case("reference: an exclusion that names no type", has(got, "the exclusion `Gizmo` names no reachable type"), "\n".join(got))

    got = reference_on_sample(families=families.replace('section = "Gadget"', 'section = "Gadget"\nexclude = { polish = "why" }'))
    case("reference: an obsolete method exclusion", has(got, "obsolete exclusion `Gadget::polish`"), "\n".join(got))

    got = reference_on_sample(families=families.replace("[family.Globbed]", "[family.Renamed]"))
    case("reference: two names for one type", has(got, "are the same type"), "\n".join(got))

    doc = json.load(open(SAMPLE))
    twin = copy.deepcopy(doc)
    glob = next(k for k, v in twin["index"].items() if v.get("name") == "Globbed" and "struct" in v["inner"])
    twin["index"][glob]["name"] = "Gadget"
    got = reference_on_sample(doc=twin, families=families.replace("[family.Globbed]\nsection = \"Globbed\"\n", ""))
    case("reference: a name two reachable types share is ambiguous", has(got, "`Gadget` is ambiguous"), "\n".join(got))

    hidden = copy.deepcopy(doc)
    index = hidden["index"]
    root = index[str(hidden["root"])]["inner"]["module"]
    shapes = next(k for k, v in index.items() if v.get("name") == "shapes" and "module" in v["inner"])
    pair = next(k for k, v in index.items() if v.get("name") == "Pair" and "struct" in v["inner"])
    root["items"] = [i for i in root["items"] if str(i) != shapes]
    count = next(v for v in index.values() if v.get("name") == "count" and "function" in v["inner"])
    count["inner"]["function"]["sig"]["output"] = {"resolved_path": {"path": "Pair", "id": int(pair), "args": None}}
    got = reference_on_sample(doc=hidden)
    case("reference: a method naming a type no public path reaches", has(got, "unreachable type `Pair`", "Globbed::count"), "\n".join(got))

    # A chain that leaves the section's owner, or starts at a crate function, is followed onto the
    # type it lands on; an unknown method there is stale.
    returning = copy.deepcopy(doc)
    gadget = next(k for k, v in returning["index"].items() if v.get("name") == "Gadget" and "struct" in v["inner"])
    to_gadget = {"resolved_path": {"path": "Gadget", "id": int(gadget), "args": None}}
    for name in ("count", "helper"):
        item = next(v for v in returning["index"].values() if v.get("name") == name and "function" in v["inner"])
        item["inner"]["function"]["sig"]["output"] = to_gadget
    got = reference_on_sample(base.replace("`.count()` — read-only", "`.count()` — read-only; `.count().sparkle()`"), doc=returning)
    case("reference: a chain that leaves the owner is checked on the type it lands on",
         has(got, "(`Globbed`", "stale `Gadget::sparkle(..)`"), "\n".join(got))
    got = reference_on_sample(base.replace("documents nothing;", "documents nothing, nor does `helper().size(2).sparkle()`;"), doc=returning)
    case("reference: a crate function's chain is checked on the type it returns",
         has(got, "reference.md:5: stale `Gadget::sparkle(..)`"), "\n".join(got))

    # A qualified path is resolved whole: through a re-export, past a name two types share, and a
    # crate path that reaches no type is a finding.
    got = reference_on_sample(base.replace("documents nothing;", "documents nothing; `sample::Renamed::sparkle()`;"))
    case("reference: a re-exported path resolves to its type", has(got, "stale `Gadget::sparkle(..)`"), "\n".join(got))
    got = reference_on_sample(base.replace("documents nothing;", "documents nothing; `sample::Nope::new()`;"))
    case("reference: a crate path to no public type", has(got, "`sample::Nope` names no public type"), "\n".join(got))
    twin_families = families.replace("[family.Gadget]", '[family."sample::shapes::Gadget"]').replace("[family.Globbed]\nsection = \"Globbed\"\n", "")
    got = reference_on_sample(base.replace("documents nothing;", "documents nothing; `sample::shapes::Gadget::sparkle()`;"),
                              doc=twin, families=twin_families)
    case("reference: a full path past a shared name is checked", has(got, "stale `Gadget::sparkle(..)`"), "\n".join(got))
    got = reference_on_sample(base.replace("documents nothing;", "documents nothing; `Gadget::new(..).clone()` is a trait's;"))
    case("reference: a trait impl's method isn't stale", got == [], "\n".join(got))

    newer = copy.deepcopy(doc)
    newer["format_version"] = 62
    try:
        reference_on_sample(doc=newer)
        case("reference: another rustdoc JSON format fails visibly", False, "no failure")
    except dc.Failed as e:
        case("reference: another rustdoc JSON format fails visibly",
             "format 62, expected 61" in str(e) and f"rustup toolchain install {dc.pinned_toolchain()}" in str(e), str(e))


def keyword_table():
    """The macros' keyword table against the reference's keyword passages, both directions."""
    table = {
        "action": {"key": [{"key": "mutating"}, {"key": "roles"}, {"key": "revision"}]},
        "widget": {"key": [{"key": "roles"}, {"key": "human_only"}]},
        "input": {"key": [{"key": "label"}, {"key": "long_text"}]},
    }
    text = "\n".join([
        "`#[backroom::action(..)]` attributes:",
        "- `mutating` (one is required); `roles(\"admin\", ..)` (required), returning `Option<String>`.",
        "- `revision = 2` — what the body means.",
        "",
        "`#[backroom::widget(..)]` attributes: `roles(..)`, `human_only`.",
        "",
        "Parameters: `ctx: &AdminContext`, `#[input(label = \"..\", long_text)]`.",
    ])
    got = dc.keyword_findings(text, table)
    case("keywords: the table and the reference agree", got == [], "\n".join(got))
    got = dc.keyword_findings(text.replace("- `revision = 2` — what the body means.\n", ""), table)
    case("keywords: a key the reference leaves out", has(got, "undocumented `action` keyword `revision`"), "\n".join(got))
    got = dc.keyword_findings(text.replace("`revision = 2`", "`revision = 2`, `sparkle = 1`"), table)
    case("keywords: a key the table doesn't have", has(got, "stale `action` keyword `sparkle`"), "\n".join(got))
    got = dc.keyword_findings(text.replace(", long_text)]", ")]"), table)
    case("keywords: an `#[input]` key", has(got, "undocumented `input` keyword `long_text`"), "\n".join(got))


def wrapper_lines():
    """A rustc span on a block's wrapper (a generated `Ok(())`, the module's closing brace) is
    blamed on that block, never on the next one."""
    a = {"path": "README.md", "heading": "A", "fence_line": 10, "body_start": 11}
    b = {"path": "README.md", "heading": "B", "fence_line": 40, "body_start": 41}
    index = {"lib.rs": [(1, 4, 3, 9, a), (10, 13, 1, 15, b)]}

    def at(line):
        return dc.map_span({"file_name": "/out/gen/lib.rs", "line_start": line, "expansion": None}, index)

    case("wrapper: a body line maps to its Markdown line", at(5) == "README.md:12 (A)", at(5))
    case("wrapper: `Ok(())` after a short block is that block's", at(8) == "README.md:10 (A) (its wrapper)", at(8))
    case("wrapper: the next piece's head is the next block's", at(11) == "README.md:40 (B) (its wrapper)", at(11))
    case("wrapper: a line outside every piece names the generated file", at(30) == "lib.rs:30", at(30))


def no_bytecode():
    """A check imports `public-api.py`; it must not leave `scripts/__pycache__` behind."""
    cache = os.path.join(HERE, "__pycache__")
    if os.path.isdir(cache):
        import shutil
        shutil.rmtree(cache)
    env = dict(os.environ, BACKROOM_DOCS_RUSTDOC_JSON=SAMPLE)
    env.pop("PYTHONDONTWRITEBYTECODE", None)
    subprocess.run([sys.executable, "-I", os.path.join(HERE, "docs_check.py"), "reference"],
                   capture_output=True, text=True, env=env)
    case("bytecode: `docs_check.py reference` leaves no scripts/__pycache__", not os.path.isdir(cache))


def headless_routes():
    """The headless app may register only routes under its panel's API mount (and laravel's
    own)."""
    for uri, ok in (("/api/admin/v2", True), ("/api/admin/v2/resources/{resource}", True),
                    ("/api/admin/mcp", True), ("/api/admin/v1/{*rest}", True), ("/api/admin/files/{secret}", True),
                    ("/api/{fallback}", True), ("/api/administrator", False), ("/api/other", False),
                    ("/admin", False), ("/admin/api/v1", False)):
        case(f"headless: `{uri}` is {'' if ok else 'not '}the panel's", dc.headless_route(uri) == ok)


def starter_set():
    """The blocks classified `starter` are exactly the Rust files the starter check assembles."""
    def block(n, first, context, info="rust", heading="2. Files"):
        return {"path": dc.GUIDE, "heading": heading, "fence_line": n, "info": info, "rust": info == "rust",
                "context": context, "text": first + "\nmore"}

    files = [block(1, "# Cargo.toml", None, "toml"), block(2, "# .env.example", None, "sh"),
             block(3, "cargo run -- migrate", None, "sh"), block(4, "// src/main.rs", "starter"),
             block(5, "// src/lib.rs", "starter"), block(6, "// src/admin.rs", "starter"),
             block(7, "// src/models.rs", "starter"),
             block(8, "// src/lib.rs", "starter", heading=dc.HEADLESS), block(9, "// src/admin.rs", "starter", heading=dc.HEADLESS),
             block(10, "// src/http.rs", "starter", heading=dc.SIGN_IN), block(11, "// src/console.rs", "starter", heading=dc.SIGN_IN)]
    files[1]["text"] = "# .env.example\nAPP_ENV=local"
    try:
        shared, web, headless, _ = dc.starter_files({"blocks": files})
        case("starter set: a complete starter passes", True)
        # The sign-in files belong to the web app only: the headless one never declares them.
        case("starter set: the sign-in files are the web app's alone",
             sorted(web) == ["src/console.rs", "src/http.rs"] and not {"src/http.rs", "src/console.rs"} & (set(shared) | set(headless)))
    except dc.Failed as e:
        case("starter set: a complete starter passes", False, str(e))

    def fails(blocks, needle):
        try:
            dc.starter_files({"blocks": blocks})
        except dc.Failed as e:
            return needle in str(e)
        return False

    stray = files + [block(20, "fn main() {}", "starter")]
    case("starter set: a `starter` block it doesn't assemble", fails(stray, ":20: classified `starter`"))
    unclassified = [dict(b, context="items") if b["fence_line"] == 7 else b for b in files]
    case("starter set: a file it assembles that isn't classified", fails(unclassified, ":7: a starter file"))
    no_login = [b for b in files if b["fence_line"] != 10]
    case("starter set: no sign-in routes", fails(no_login, "no block names the web app's `src/http.rs`"))


def first_admin():
    """The journey signs in as whom the guide's command created: its email and its `--name`."""
    def identity(text):
        return dc.first_admin_identity({"path": dc.GUIDE, "heading": dc.SIGN_IN, "fence_line": 1, "body_start": 2, "text": text})

    case("first admin: email and --name", identity('cargo run -- admin:create you@example.com --name "Your Name"') == ("you@example.com", "Your Name"))
    case("first admin: --name=…", identity("cargo run -- admin:create a@b.c --name=Ada") == ("a@b.c", "Ada"))
    case("first admin: the command's default name", identity("# a comment\ncargo run -- admin:create a@b.c") == ("a@b.c", "Admin"))
    try:
        identity("cargo run -- admin:create --name Ada")
        case("first admin: no email fails", False)
    except dc.Failed as e:
        case("first admin: no email fails", "names no email" in str(e), str(e))


def existing_app():
    """The existing-app steps migrate only after the step that registers the panel."""
    def section(*items):
        return "## An existing app\n\n" + "\n".join(f"{n}. {item}" for n, item in enumerate(items, 1)) + "\n\n## A new app\n"

    register = "Register the panel as in [step 4](#4-register-the-panel)."
    case("existing app: the guide's own order passes", dc.existing_app_order((dc.ROOT / dc.GUIDE).read_text()) == [])
    case("existing app: migrate after registering passes", dc.existing_app_order(section("Add the dependencies.", register, "Run `cargo run -- migrate`.")) == [])
    found = dc.existing_app_order(section("Add the dependencies and run `cargo run -- migrate`.", register))
    case("existing app: migrate before registering fails", any("step 1 runs `migrate` before step 2" in f for f in found), str(found))
    found = dc.existing_app_order(section("Add the dependencies.", register))
    case("existing app: no migrate fails", any("no step runs `migrate`" in f for f in found), str(found))
    # The command with arguments, moved first, while a later step only explains `migrate`.
    found = dc.existing_app_order(section("Add the dependencies and run `cargo run -- migrate --force`.", register,
                                          "backroom's tables come with the panel, so a `migrate` before step 2 doesn't create them."))
    case("existing app: a migrate command with arguments before registering fails, a later mention doesn't excuse it",
         any("step 1 runs `migrate` before step 2" in f for f in found), str(found))
    found = dc.existing_app_order(section("Add the dependencies.", register, "A `migrate` before step 2 creates nothing of backroom's."))
    case("existing app: a mention of `migrate` isn't a command", any("no step runs `migrate`" in f for f in found), str(found))
    case("existing app: `laravel migrate` and `./app migrate` are commands",
         dc.existing_app_order(section(register, "Run `laravel migrate`.", "Or `./app migrate --force`.")) == [])


# A stand-in for the starter's executable: it records its arguments and the environment it got in
# `seen.jsonl` (in its working directory, since its environment is what's being checked), and as
# `serve --port N` answers HTTP until it's stopped.
FAKE_APP = """#!/usr/bin/env python3
import http.server, json, os, sys
with open("seen.jsonl", "a") as f:
    f.write(json.dumps({"args": sys.argv[1:], "env": dict(os.environ)}) + "\\n")
if sys.argv[1:2] == ["serve"]:
    port = int(sys.argv[sys.argv.index("--port") + 1])
    class Ok(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.end_headers()
        def log_message(self, *args):
            pass
    http.server.HTTPServer(("127.0.0.1", port), Ok).serve_forever()
print("Password: x")
"""


def app_environment():
    """No starter process sees the caller's database or laravel settings: `app`, the guide's
    commands and `serve` all run under `app_env`, which an override still reaches."""
    import pathlib

    exported = {"DATABASE_URL": "sqlite:///tmp/sentinel.sqlite?mode=rwc", "DB_CONNECTION": "mysql", "DB_HOST": "db.example",
                "DB_DATABASE": "prod", "APP_ENV": "production", "APP_KEY": "base64:caller", "SESSION_DRIVER": "database",
                "REDIS_HOST": "redis.example", "BACKROOM_SCRATCH": "/tmp/caller"}
    saved = dict(os.environ)
    with tempfile.TemporaryDirectory() as tmp:
        directory = pathlib.Path(tmp)
        exe = directory / "fake-app"
        exe.write_text(FAKE_APP)
        exe.chmod(0o755)
        os.environ.update(exported)
        try:
            dc.app(directory, exe, "route:list")
            dc.starter_setup(directory, exe, {"path": dc.GUIDE, "heading": dc.SIGN_IN, "fence_line": 1, "body_start": 2, "text": "cargo run -- migrate --force"})
            dc.run_app(directory, exe, ["admin:create", "a@b.c"], {"APP_ENV": "production"})
            with dc.serving(directory, exe, "/") as base:
                dc.http("GET", base + "/")
        finally:
            os.environ.clear()
            os.environ.update(saved)
        seen = [json.loads(line) for line in (directory / "seen.jsonl").read_text().splitlines()]
    case("app env: every entry point ran", [s["args"][0] for s in seen] == ["route:list", "migrate", "admin:create", "serve"], str([s["args"] for s in seen]))
    leaked = {k for s in seen for k in s["env"] if k in exported} - {"APP_ENV"}
    case("app env: no exported database or laravel setting reaches the app", not leaked, str(sorted(leaked)))
    case("app env: APP_ENV reaches it only as an override",
         [s["env"].get("APP_ENV") for s in seen] == [None, None, "production", None], str([s["env"].get("APP_ENV") for s in seen]))
    case("app env: PATH and HOME still do", all("PATH" in s["env"] and "HOME" in s["env"] for s in seen))
    case("app env: a diagnostic hides the password", dc.redact("fill(\"s3cret\") failed; s3cret", "s3cret") == "fill(\"[password]\") failed; [password]")


# A stand-in that does what it shouldn't: succeeds (or fails) and prints a generated password.
LEAKY_APP = """#!/usr/bin/env python3
import sys
print("Created the admin guard@example.com.")
print("Password: Sentinel-0123456789abcdef")
print("ran with Sentinel-0123456789abcdef", file=sys.stderr)
sys.exit(0 if "admin:create" in sys.argv else 1)
"""


def scrubbed_failures():
    """A failure never reports the password a command printed: not a refusal check whose command
    unexpectedly succeeded, not a guide command or an app command that failed."""
    import pathlib
    import sqlite3

    secret = "Sentinel-0123456789abcdef"
    with tempfile.TemporaryDirectory() as tmp:
        directory = pathlib.Path(tmp)
        (directory / ".env").write_text("APP_ENV=local\nDATABASE_URL=sqlite://app.sqlite?mode=rwc\n")
        with sqlite3.connect(directory / "app.sqlite") as db:
            db.execute("CREATE TABLE users (email TEXT)")
        exe = directory / "leaky-app"
        exe.write_text(LEAKY_APP)
        exe.chmod(0o755)
        block = {"path": dc.GUIDE, "heading": dc.SIGN_IN, "fence_line": 1, "body_start": 2}
        reports = {}
        for name, call in (("a refusal that succeeds", lambda: dc.check_first_admin_guards(directory, exe, {"src/console.rs": block})),
                           ("a guide command that fails", lambda: dc.starter_setup(directory, exe, dict(block, text="cargo run -- migrate --force"))),
                           ("an app command that fails", lambda: dc.app(directory, exe, "route:list"))):
            try:
                call()
                reports[name] = None
            except dc.Failed as e:
                reports[name] = str(e)
    for name, report in reports.items():
        case(f"scrub: {name} is reported without the password",
             report is not None and secret not in report and "Password: [password]" in report, str(report))


def only_steps():
    """`BACKROOM_DOCS_ONLY` names steps of `all`; a misspelt one fails instead of skipping both."""
    env = dict(os.environ, BACKROOM_DOCS_ONLY="starters")
    proc = subprocess.run([sys.executable, "-I", os.path.join(HERE, "docs_check.py"), "all"],
                          capture_output=True, text=True, env=env)
    case("only: an unknown step fails", proc.returncode != 0 and "names no step of `all`: starters" in proc.stderr,
         proc.stderr[-400:])


def manifest_reader():
    """The examples crate's OUT_DIR comes from its `build-script-executed` message."""
    messages = [
        {"reason": "build-script-executed", "package_id": "path+file:///x/crates/backroom#0.1.0", "out_dir": "/wrong"},
        {"reason": "compiler-artifact", "package_id": "path+file:///x/crates/backroom-docs#0.1.0"},
        {"reason": "build-script-executed", "package_id": "path+file:///x/crates/backroom-docs#0.1.0", "out_dir": "/right/out"},
    ]
    got = dc.build_out_dir(messages)
    case("manifest: OUT_DIR from backroom-docs' build script", str(got) == "/right/out", str(got))
    case("manifest: no message, no guess", dc.build_out_dir(messages[:2]) is None)
    # A checkout under a directory named `backroom-docs` (the self-test's copy) names every
    # package's path; only the package's own name counts.
    scratch = [
        {"reason": "build-script-executed", "package_id": "path+file:///tmp/backroom-docs/repo/crates/backroom-macros#0.1.0", "out_dir": "/wrong"},
        {"reason": "build-script-executed", "package_id": "path+file:///tmp/backroom-docs/repo/crates/docs#backroom-docs@0.1.0", "out_dir": "/right/out"},
    ]
    got = dc.build_out_dir(scratch)
    case("manifest: a scratch path named backroom-docs isn't the package", str(got) == "/right/out", str(got))


def pins():
    """The README's and the starter's `laravel` dependency is the workspace's exact pin."""
    wanted = dc.workspace_laravel_version()
    deps = f'[dependencies]\nbackroom = "{dc.workspace_backroom_requirement()}"\nlaravel = {{ package = "laravel-rust", version = "{wanted}" }}\n'

    def manifest(guide, readme):
        return {"blocks": [
            {"path": dc.GUIDE, "info": "toml", "heading": "1. Dependencies", "fence_line": 9, "text": guide},
            {"path": "README.md", "info": "toml", "heading": "Use it in your app", "fence_line": 71, "text": readme},
        ]}

    def fails(guide, readme, needle):
        try:
            dc.check_pins(manifest(guide, readme))
        except dc.Failed as e:
            return needle in str(e)
        return False

    try:
        dc.check_pins(manifest(deps, deps))
        case("pins: the workspace's pin passes", True)
    except dc.Failed as e:
        case("pins: the workspace's pin passes", False, str(e))
    stale = deps.replace(dc.workspace_backroom_requirement(), "99.99", 1)
    case("pins: both backroom requirements drift", fails(stale, stale, "workspace major.minor"))
    loose = deps.replace(f'"{wanted}"', '"0.3"')
    case("pins: a range fails", fails(loose, loose, "must be `version"))
    case("pins: no `=` fails", fails(deps.replace(f'"{wanted}"', f'"{wanted.lstrip("=")}"'), deps, "must be `version"))
    case("pins: a README that differs fails", fails(deps, deps + 'serde = "1"\n', "differ from the starter"))
    case("pins: no rename fails", fails(deps.replace('package = "laravel-rust", ', ""), deps, "package"))
    bare = deps.replace(f'{{ package = "laravel-rust", version = "{wanted}" }}', f'"{wanted}"')
    case("pins: a bare version string (another crate) fails", fails(bare, bare, "package = \"laravel-rust\""))


def anchors():
    """The anchors GitHub gives headings, which the link check compares with."""
    text = (
        "# A `b::c(..)` & d\n## Same\n## Same\n### [Linked](x.md) title ###\n```text\n# not a heading\n```\n"
        '- item\n\n  ```sh\n  # nor this\n  ```\n## 1. What\'s `x_y`, now?\n<a id="own"></a>\n'
    )
    want = {"a-bc--d", "same", "same-1", "linked-title", "1-whats-x_y-now", "own"}
    got = dc.heading_anchors(text)
    case("links: headings' anchors", got == want, str(got))


def exact_signatures():
    """The "Exact signatures" section: rustdoc JSON rendered as the section writes it, and the
    comparison's findings."""
    def fn(name, inputs, output=None, params=(), where=(), header=None):
        return {"name": name, "inner": {"function": {
            "sig": {"inputs": inputs, "output": output, "is_c_variadic": False},
            "generics": {"params": list(params), "where_predicates": list(where)},
            "header": header or {"is_const": False, "is_unsafe": False, "is_async": False, "abi": "Rust"}}}}
    generic = lambda n: {"generic": n}
    path = lambda p, *args: {"resolved_path": {"path": p, "id": 1, "args": {"angle_bracketed": {"args": [{"type": a} if isinstance(a, dict) else {"lifetime": a} for a in args], "constraints": []}} if args else None}}
    trait = lambda p, *args: {"trait_bound": {"trait": path(p, *args)["resolved_path"], "generic_params": [], "modifier": "none"}}
    self_ref = {"borrowed_ref": {"lifetime": None, "is_mutable": True, "type": generic("Self")}}
    computed = fn("computed",
                  [["self", self_ref],
                   ["name", {"borrowed_ref": {"lifetime": "'static", "is_mutable": False, "type": {"primitive": "str"}}}],
                   ["reads", generic("R")], ["value", generic("F")]],
                  output=path("super::ComputedPatch", "'_", generic("M"), generic("V")),
                  params=[{"name": n, "kind": {"type": {"bounds": [], "default": None, "is_synthetic": False}}} for n in "RVF"],
                  where=[{"bound_predicate": {"type": generic("R"), "bounds": [trait("ComputedReads", generic("M"))], "generic_params": []}},
                         {"bound_predicate": {"type": generic("F"), "bounds": [
                             {"trait_bound": {"trait": {"path": "Fn", "id": 2, "args": {"parenthesized": {
                                 "inputs": [{"qualified_path": {"name": "Values", "args": None, "self_type": generic("R"), "trait": {"path": "", "id": 3, "args": None}}}],
                                 "output": generic("V")}}}, "generic_params": [], "modifier": "none"}},
                             trait("Send"), {"outlives": "'static"}], "generic_params": []}}])
    want = "pub fn computed<R, V, F>(&mut self, name: &'static str, reads: R, value: F) -> ComputedPatch<'_, M, V> where R: ComputedReads<M>, F: Fn(R::Values) -> V + Send + 'static"
    got = dc.render_signature(computed)
    case("signatures: where clauses, parenthesized bounds, qualified paths", got == want, got)
    columns = fn("columns", [["self", generic("Self")], ["columns", {"primitive": "u8"}]], output=generic("Self"),
                 header={"is_const": True, "is_unsafe": False, "is_async": False, "abi": "Rust"})
    got = dc.render_signature(columns)
    case("signatures: a const fn taking self by value", got == "pub const fn columns(self, columns: u8) -> Self", got)
    synthetic = fn("new", [["value", {"impl_trait": [trait("Into", path("Option", path("Num")))]}], ["pair", {"tuple": [generic("A")]}]],
                   output=generic("Self"),
                   params=[{"name": "impl Into<Option<Num>>", "kind": {"type": {"bounds": [], "default": None, "is_synthetic": True}}},
                           {"name": "A", "kind": {"type": {"bounds": [trait("Clone")], "default": None, "is_synthetic": False}}}])
    got = dc.render_signature(synthetic)
    case("signatures: impl arguments, inline bounds, one-tuples", got == "pub fn new<A: Clone>(value: impl Into<Option<Num>>, pair: (A,)) -> Self", got)

    text = "# R\n\n## Exact signatures\n\n```text\nbackroom::Board\n    pub const fn columns(self, columns: u8)\n        -> Self\n    pub fn sparkle(self) -> Self\n```\n\n## Other\n\n```text\nnot::Read\n    pub fn ignored()\n```\n"
    found = dc.documented_signatures(text)
    case("signatures: only the section's blocks, continuations joined",
         [(owner, sig) for _, owner, sig in found] == [("backroom::Board", "pub const fn columns(self, columns: u8) -> Self"), ("backroom::Board", "pub fn sparkle(self) -> Self")], str(found))

    class Fake:
        def resolve(self, name):
            return ["9"] if name == "backroom::Board" else []
        def methods(self, type_id):
            return {"columns": [columns]}
    problems = dc.signature_findings(Fake(), text)
    case("signatures: a matching one passes, a missing method is stale",
         len(problems) == 1 and "stale signature: `backroom::Board` has no public method `sparkle`" in problems[0], str(problems))
    drifted = text.replace("pub const fn columns(self, columns: u8)", "pub fn columns(&mut self, columns: u8)")
    problems = dc.signature_findings(Fake(), drifted)
    case("signatures: a drifted one names the real signature",
         any("`backroom::Board::columns` is" in p and "pub const fn columns(self, columns: u8) -> Self" in p for p in problems), str(problems))
    case("signatures: no section is a finding", dc.signature_findings(Fake(), "# R\n") != [])


def main():
    public_api_golden()
    call_grammar()
    reference_comparison()
    anchors()
    exact_signatures()
    keyword_table()
    manifest_reader()
    wrapper_lines()
    no_bytecode()
    headless_routes()
    starter_set()
    first_admin()
    existing_app()
    app_environment()
    scrubbed_failures()
    only_steps()
    pins()
    print(f"test-docs-check: {'ok' if not failures else 'FAILED: ' + ', '.join(failures)}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
