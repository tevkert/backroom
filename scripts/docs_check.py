#!/usr/bin/env python3
"""The checks behind `scripts/docs-check`: the text users copy from the README and the packaged
guides still compiles, the starter still boots, and the reference still matches the API.

    python3 -I scripts/docs_check.py examples      the guides' Rust blocks (crates/backroom-docs)
    python3 -I scripts/docs_check.py starter       the getting-started guide, built and booted
    python3 -I scripts/docs_check.py reference     reference.md against rustdoc JSON, by owner
    python3 -I scripts/docs_check.py links         every link into the repository, file and heading
    python3 -I scripts/docs_check.py all           all four, the guides' copies, and a crate
                                                   left as it was

Only `crates/backroom-docs/build.rs` parses the Markdown: this script reads the manifest it
writes. Every failure names the Markdown file, its nearest heading and the block's line.
Standard library only.
"""
import sys

# `public-api.py` is imported, and a check mustn't leave `scripts/__pycache__` behind.
sys.dont_write_bytecode = True

import contextlib
import hashlib
import json
import os
import re
import shutil
import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRATCH = Path(os.environ.get("BACKROOM_SCRATCH", "/tmp")) / "backroom-docs"
# The cargo target directory the checks build in (the self-test points its copies at the
# repository's own, so only their path crates rebuild).
TARGET = Path(os.environ.get("BACKROOM_DOCS_TARGET") or ROOT / "target")


class Failed(Exception):
    """A check failed; its message lists what, one finding per line."""


def say(text=""):
    print(text, flush=True)


def run(cmd, cwd=ROOT, env=None, check=False, capture=True):
    merged = dict(os.environ)
    if cmd and cmd[0] == "cargo" and os.environ.get("BACKROOM_DOCS_TARGET"):
        merged["CARGO_TARGET_DIR"] = str(TARGET)
    merged.update(env or {})
    proc = subprocess.run(
        cmd,
        cwd=cwd,
        env=merged,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
    )
    if check and proc.returncode != 0:
        raise Failed(f"`{' '.join(map(str, cmd))}` failed:\n{proc.stdout or ''}{proc.stderr or ''}")
    return proc


# ---------------------------------------------------------------------------------------------
# The examples crate


def cargo_messages(stdout):
    for line in stdout.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                yield json.loads(line)
            except json.JSONDecodeError:
                continue


def build_out_dir(messages):
    """`backroom-docs`' OUT_DIR, from the `build-script-executed` message (never a guessed path)."""
    for message in messages:
        if message.get("reason") == "build-script-executed" and is_docs_package(message.get("package_id", "")):
            return Path(message["out_dir"])
    return None


def is_docs_package(package_id):
    """Whether a cargo package id (`path+file:///…/crates/backroom-docs#0.1.0`, or
    `…#backroom-docs@0.1.0`) names the examples crate. Only the id's own name counts: a checkout
    under a directory called `backroom-docs` (the self-test's scratch copy) names every package."""
    location, _, fragment = package_id.partition("#")
    name = fragment.split("@", 1)[0] if "@" in fragment else location.rstrip("/").rsplit("/", 1)[-1]
    return name == "backroom-docs"


def load_manifest(out_dir):
    return json.loads((out_dir / "manifest.json").read_text())


def block_place(block, line=None):
    return f"{block['path']}:{line or block['fence_line']} ({block['heading']})"


def generated_index(manifest):
    """`{generated file: [(piece's first line, body's first line, body's line count, piece's
    last line, block)]}`."""
    index = {}
    for block in manifest["blocks"]:
        g = block.get("generated")
        if g:
            index.setdefault(g["file"], []).append((g["from"], g["line"], g["lines"], g["to"], block))
    return index


def map_span(span, index):
    """The Markdown place of a rustc span: through macro expansions to the outermost span in a
    generated file, then `body_start + (line - generated start)`."""
    seen = span
    while seen is not None and "/gen/" not in seen.get("file_name", ""):
        expansion = seen.get("expansion")
        seen = expansion["span"] if expansion else None
    if seen is None:
        return None
    name = os.path.basename(seen["file_name"])
    line = seen["line_start"]
    for first, start, count, last, block in index.get(name, []):
        if start <= line < start + max(count, 1):
            return block_place(block, block["body_start"] + line - start)
    # A wrapper line (the generated module, function or impl around the block): the piece whose
    # whole range holds it, never a neighbour.
    for first, start, count, last, block in index.get(name, []):
        if first <= line <= last:
            return block_place(block) + " (its wrapper)"
    return f"{name}:{line}"


def diagnostics(messages, index):
    """Every compile error, mapped to its block; `(place, text)` pairs, deduplicated."""
    out, seen = [], set()
    for message in messages:
        if message.get("reason") != "compiler-message":
            continue
        diag = message["message"]
        if diag.get("level") != "error":
            continue
        primary = next((s for s in diag.get("spans", []) if s.get("is_primary")), None)
        place = map_span(primary, index) if primary else None
        rendered = diag.get("rendered") or diag.get("message", "")
        key = (place, diag.get("message"))
        if key in seen:
            continue
        seen.add(key)
        out.append((place, f"error{('[' + diag['code']['code'] + ']') if diag.get('code') else ''}: {diag['message']}", rendered))
    return out


def check_examples_crate(env=None):
    """Builds the examples crate (the library, the second crate root and the test target).
    Returns the manifest; raises with every mapped error."""
    cmd = ["cargo", "check", "-p", "backroom-docs", "--lib", "--examples", "--test", "doc_tests",
           "--message-format=json"]
    proc = run(cmd, env=env)
    messages = list(cargo_messages(proc.stdout))
    out_dir = build_out_dir(messages)
    if out_dir is None:
        # The build script refused the classification (or didn't run): its own message says why.
        text = proc.stderr
        lines = [l for l in text.splitlines() if "backroom-docs@" in l and "warning:" in l]
        found = [l.split("backroom-docs@", 1)[1].split(": ", 1)[1] for l in lines if ": " in l]
        if found:
            raise Failed("\n".join(dict.fromkeys(found)))
        raise Failed(f"the examples crate didn't build:\n{text}")
    manifest = load_manifest(out_dir)
    if proc.returncode != 0:
        errors = diagnostics(messages, generated_index(manifest))
        if not errors:
            raise Failed(f"the examples crate didn't build:\n{proc.stderr}")
        lines = []
        for place, head, rendered in errors:
            lines.append(f"{place or '(fixture)'}: {head}")
            lines.append("    " + rendered.strip().replace("\n", "\n    "))
        raise Failed("\n".join(lines))
    manifest["_out_dir"] = str(out_dir)
    return manifest


def packaged_markdown():
    """The Markdown files `cargo package` ships, repository-relative."""
    proc = run(["cargo", "package", "-p", "backroom", "--list", "--allow-dirty", "--offline"], check=True)
    out = set()
    for name in proc.stdout.split():
        if not name.endswith(".md"):
            continue
        out.add("README.md" if name == "README.md" else f"crates/backroom/{name}")
    return out


def check_file_set(manifest):
    scanned = set(manifest["scanned"])
    packaged = packaged_markdown()
    problems = []
    for name in sorted(packaged - scanned):
        problems.append(f"{name}: packaged, but the examples crate doesn't scan it (crates/backroom-docs/build.rs)")
    for name in sorted(scanned - packaged):
        problems.append(f"{name}: scanned, but `cargo package` doesn't ship it")
    if problems:
        raise Failed("\n".join(problems))


def rust_region(text, start_marker, through):
    """From the line starting with `start_marker` to the brace closing the first `{` after the
    line starting with `through`, skipping strings, chars and comments."""
    lines = text.split("\n")
    start = next((i for i, l in enumerate(lines) if l.startswith(start_marker)), None)
    if start is None:
        return None
    joined = "\n".join(lines[start:])
    through_at = None
    offset = 0
    for line in lines[start:]:
        if line.startswith(through):
            through_at = offset
            break
        offset += len(line) + 1
    if through_at is None:
        return None
    i, depth, n = through_at, 0, len(joined)
    opened = False
    while i < n:
        c = joined[i]
        if joined.startswith("//", i):
            i = joined.find("\n", i)
            i = n if i < 0 else i
            continue
        if joined.startswith("/*", i):
            i = joined.find("*/", i + 2)
            i = n if i < 0 else i + 2
            continue
        if c == '"':
            i += 1
            while i < n and joined[i] != '"':
                i += 2 if joined[i] == "\\" else 1
        elif c == "'" and i + 2 < n and (joined[i + 2] == "'" or joined[i + 1] == "\\"):
            i += 3 if joined[i + 2] == "'" else joined.find("'", i + 2) - i
        elif c == "{":
            depth += 1
            opened = True
        elif c == "}":
            depth -= 1
            if opened and depth == 0:
                return joined[: i + 1]
        i += 1
    return None


def check_copies(manifest):
    problems = []
    for block in manifest["blocks"]:
        copy = block.get("copy_of")
        if not copy:
            continue
        path = ROOT / copy["file"]
        region = rust_region(path.read_text(), copy["from"], copy["through"]) if path.exists() else None
        if region is None:
            problems.append(f"{block_place(block)}: `{copy['file']}` has no region from {copy['from']!r} through {copy['through']!r}")
        elif region != block["text"]:
            a, b = region.split("\n"), block["text"].split("\n")
            at = next((i for i in range(min(len(a), len(b))) if a[i] != b[i]), min(len(a), len(b)))
            problems.append(
                f"{block_place(block, block['body_start'] + at)}: differs from `{copy['file']}` "
                f"(guide: {b[at] if at < len(b) else '<end>'!r}; file: {a[at] if at < len(a) else '<end>'!r})"
            )
    if problems:
        raise Failed("\n".join(problems))


def check_exemptions(manifest):
    """Each exemption with `try` must still fail in that context; one that compiles is obsolete."""
    problems = []
    for block in manifest["blocks"]:
        if not block.get("try") or block.get("status") not in ("illustrative", "deferred"):
            continue
        key = block["key"]
        proc = run(
            ["cargo", "check", "-p", "backroom-docs", "--example", "doc_try", "--features", "check-exemptions",
             "--message-format=json"],
            env={"BACKROOM_DOCS_TRY": key},
        )
        if proc.returncode == 0:
            problems.append(f"{block_place(block)}: obsolete exemption: it compiles as `{block['try']}`; classify it as compiled")
    if problems:
        raise Failed("\n".join(problems))


def uncovered(manifest):
    out = []
    for block in manifest["blocks"]:
        if block.get("rust") and block.get("status") in ("illustrative", "deferred"):
            how = f"try = {block['try']}" if block.get("try") else "never"
            out.append(f"  {block_place(block)}: {block['status']} ({how}): {block['reason']}")
    return out


def examples():
    manifest = check_examples_crate()
    check_file_set(manifest)
    check_copies(manifest)
    check_exemptions(manifest)
    rust = [b for b in manifest["blocks"] if b.get("rust")]
    compiled = [b for b in rust if b.get("generated")]
    starter = [b for b in rust if b.get("context") == "starter"]
    left = uncovered(manifest)
    say(f"examples: {len(rust)} Rust blocks in {len(manifest['scanned'])} files: {len(compiled)} compiled, "
        f"{len(starter)} in the starter, {len(left)} not compiled")
    if left:
        say("Not compiled:")
        for line in left:
            say(line)
    return manifest


# ---------------------------------------------------------------------------------------------
# The guides' copies and the crate left as it was


def check_guide_copies():
    problems = []
    for name in ("upgrade.md", "oauth.md"):
        a, b = ROOT / "docs" / name, ROOT / "crates/backroom/docs" / name
        if a.read_bytes() != b.read_bytes():
            problems.append(f"docs/{name} and crates/backroom/docs/{name} differ: keep both copies byte for byte")
    problems.extend(security_pair_problems())
    if problems:
        raise Failed("\n".join(problems))


def security_pair_problems():
    """SECURITY.md supports exactly one pair: this workspace's backroom version and its exact
    laravel-rust pin."""
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    laravel = workspace_laravel_version().lstrip("=")
    path = ROOT / "SECURITY.md"
    if not path.exists():
        return ["SECURITY.md is missing"]
    supported = re.findall(r"^\| *([^|]*?) *\| *([^|]*?) *\| *Yes *\|$", path.read_text(), re.M)
    if supported != [(version, laravel)]:
        return [f"SECURITY.md supports {supported or 'nothing'}; it must support exactly backroom {version} "
                f"with laravel-rust {laravel} (one `| {version} | {laravel} | Yes |` row)"]
    return []


# ---------------------------------------------------------------------------------------------
# Links: from the text people read to a file and a heading of this repository

GUIDES = "crates/backroom/docs"
PACKAGED_DIRS = (GUIDES, "crates/backroom/skills")
# The Markdown whose links are checked. Planning documents aren't published, and the scripts'
# fixtures aren't read.
LINKED = (
    "README.md", "SECURITY.md", "CONTRIBUTING.md", "docs/upgrade.md", "docs/oauth.md", "protocol/README.md",
    f"{GUIDES}/*.md", "crates/backroom/skills/**/*.md", "crates/backroom-contract/protocol/README.md", "examples/**/*.md",
)
MD_LINK = re.compile(r"\]\(\s*<?([^)\s>]*)>?(?:\s+[\"'][^)]*)?\)")
MD_DEFINITION = re.compile(r"^ {0,3}\[[^\]]+\]:\s*<?([^\s>]+)>?", re.M)
MD_ANCHOR = re.compile(r"<a\s+(?:id|name)=[\"']([^\"']+)[\"']")


def prose(text):
    """`text` with its fenced blocks emptied, so line numbers hold. A code span may contain a
    link's text, never a link."""
    lines, fence = [], None
    for line in text.split("\n"):
        mark = re.match(r"\s*(?:[-*+]\s+|\d+\.\s+|>\s*)*(`{3,}|~{3,})", line)
        if fence:
            if mark and mark[1].startswith(fence) and line.strip().strip(mark[1][0]) == "":
                fence = None
            lines.append("")
        elif mark:
            fence = mark[1]
            lines.append("")
        else:
            lines.append(line)
    return "\n".join(lines)


def without_spans(text):
    """`text` with the inside of each code span blanked, its length and lines kept."""
    return re.sub(r"(`+)([^`]|[^`](?:.|\n(?!\n))*?[^`])\1(?!`)",
                  lambda m: m[1] + re.sub(r"[^\n]", "x", m[2]) + m[1], text)


def heading_anchors(text):
    """The anchors GitHub gives `text`'s headings, a repeated one numbered, plus its own `<a id>`s."""
    seen, anchors = {}, set()
    body = prose(text)
    for line in body.split("\n"):
        found = HEADING.match(line)
        if not found:
            continue
        title = re.sub(r"\s+#+\s*$", "", found[2]).strip()
        title = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", title)
        slug = re.sub(r"[^\w\- ]", "", title.lower()).replace(" ", "-")
        count = seen.get(slug, 0)
        seen[slug] = count + 1
        anchors.add(f"{slug}-{count}" if count else slug)
    anchors.update(MD_ANCHOR.findall(body))
    return anchors


def repository_target(link):
    """The path and anchor `link` names on this repository's main branch, or `None` for another
    site's, or for a page GitHub makes (issues, settings)."""
    url = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["repository"].rstrip("/")
    owner = url.removeprefix("https://github.com/")
    path, _, anchor = link.partition("#")
    if path.rstrip("/") == url:
        return ("README.md", anchor)
    for prefix in (f"{url}/blob/main/", f"{url}/tree/main/", f"https://raw.githubusercontent.com/{owner}/main/"):
        if path.startswith(prefix):
            return (path[len(prefix):].rstrip("/"), anchor)
    return None


def link_problems():
    problems, anchors = [], {}
    files = sorted({p.relative_to(ROOT).as_posix() for glob in LINKED for p in ROOT.glob(glob)
                    if not {"node_modules", "target"} & set(p.parts)})
    for name in files:
        text = (ROOT / name).read_text()
        body = without_spans(prose(text))
        links = [(m.start(1), m[1]) for m in MD_LINK.finditer(body)]
        links += [(m.start(1), m[1]) for m in MD_DEFINITION.finditer(body)]
        for at, link in sorted(links):
            place = f"{name}:{body.count(chr(10), 0, at) + 1}"
            packaged = name.startswith(PACKAGED_DIRS)
            if not link:
                problems.append(f"{place}: a link without an address")
                continue
            if re.match(r"[a-z][a-z0-9+.-]*:|//", link):
                found = repository_target(link)
                if found is None:
                    continue
                target, anchor = found
            else:
                path, _, anchor = link.partition("#")
                if path.startswith("/"):
                    problems.append(f"{place}: `{link}` starts at the site's root: write a relative or a full link")
                    continue
                target = os.path.normpath(os.path.join(os.path.dirname(name), path)) if path else name
                if name == "README.md" and path:
                    problems.append(f"{place}: `{link}` is relative, which crates.io can't follow: write the full address")
                    continue
                if packaged and not target.startswith(PACKAGED_DIRS):
                    problems.append(f"{place}: `{link}` leaves the packaged guides: write the full address")
                    continue
            full = ROOT / target
            if not full.exists():
                problems.append(f"{place}: `{link}` leads to no file")
                continue
            if not anchor or not target.endswith(".md"):
                continue
            if target not in anchors:
                anchors[target] = heading_anchors(full.read_text())
            if anchor not in anchors[target]:
                problems.append(f"{place}: `{link}` leads to no heading of {target}")
    return problems


def guide_list_problems():
    """The index, the README and the skill each name every guide that ships, so an agent that
    starts from any of them finds it."""
    problems = []
    guides = {p.name for p in (ROOT / GUIDES).glob("*.md")} - {"index.md"}
    for name in (f"{GUIDES}/index.md", "README.md", SKILL):
        text = (ROOT / name).read_text()
        for guide in sorted(guides):
            if not re.search(rf"(?:[(/`]){re.escape(guide)}", text):
                problems.append(f"{name}: doesn't name the guide {guide}")
    return problems


def links():
    problems = link_problems() + guide_list_problems()
    if problems:
        raise Failed("\n".join(problems))
    say("links: every link into the repository leads to a file and a heading")


def crate_snapshot():
    """Every file under crates/backroom (tracked, untracked or ignored) with its SHA-256."""
    out = {}
    base = ROOT / "crates/backroom"
    for path in sorted(base.rglob("*")):
        if path.is_file():
            out[str(path.relative_to(ROOT))] = hashlib.sha256(path.read_bytes()).hexdigest()
    return out


def compare_snapshots(before, after):
    problems = []
    for name in sorted(set(before) | set(after)):
        if name not in after:
            problems.append(f"{name}: removed by the run")
        elif name not in before:
            problems.append(f"{name}: written by the run")
        elif before[name] != after[name]:
            problems.append(f"{name}: changed by the run")
    if problems:
        raise Failed("the docs check must leave crates/backroom as it found it:\n" + "\n".join(problems))


# ---------------------------------------------------------------------------------------------
# The starter

GUIDE = "crates/backroom/docs/getting-started.md"
SIGN_IN = "5. Sign in"
HEADLESS = "6. A headless app"
FILE_MARKER = re.compile(r"^(?:#|//) ((?:[\w.-]+/)*[\w.-]+\.(?:rs|toml|example))$")
# Routes laravel registers itself, whatever the app does.
LARAVEL_ROUTES = {"/_workflow/resume", "/api/{fallback}"}


def workspace_backroom_requirement():
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
    return ".".join(workspace["workspace"]["package"]["version"].split(".")[:2])


def workspace_laravel_version():
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
    return workspace["workspace"]["dependencies"]["laravel-rust"]["version"]


def dependency_block(manifest, path, heading=None):
    for block in manifest["blocks"]:
        if block["path"] != path or block["info"] != "toml" or (heading and block["heading"] != heading):
            continue
        try:
            parsed = tomllib.loads(block["text"])
        except tomllib.TOMLDecodeError as e:
            raise Failed(f"{block_place(block)}: not TOML: {e}")
        if "dependencies" in parsed:
            return block, parsed
    raise Failed(f"{path}: no `toml` block with `[dependencies]`{' under ' + heading if heading else ''}")


def check_pins(manifest):
    """Both guides pin `laravel` to exactly the workspace's version, and the README's
    dependencies are the starter's."""
    wanted = workspace_laravel_version()
    guide_block, guide = dependency_block(manifest, GUIDE)
    readme_block, readme = dependency_block(manifest, "README.md", "Use it in your app")
    problems = []
    for block, parsed in ((guide_block, guide), (readme_block, readme)):
        backroom = parsed["dependencies"].get("backroom")
        requirement = backroom.get("version") if isinstance(backroom, dict) else backroom
        if requirement != workspace_backroom_requirement():
            problems.append(f"{block_place(block)}: `backroom` must match workspace major.minor {workspace_backroom_requirement()}")
        laravel = parsed["dependencies"].get("laravel")
        version = laravel.get("version") if isinstance(laravel, dict) else laravel
        if version != wanted:
            problems.append(f"{block_place(block)}: `laravel` must be `version = \"{wanted}\"` (the workspace's exact pin), not {version!r}")
        # The crate is published as `laravel-rust`; a bare `laravel = "…"` names another crate.
        if not isinstance(laravel, dict) or laravel.get("package") != "laravel-rust":
            problems.append(f"{block_place(block)}: `laravel` must be `{{ package = \"laravel-rust\", version = \"{wanted}\" }}`")
    if guide["dependencies"] != readme["dependencies"]:
        problems.append(f"{block_place(readme_block)}: its dependencies differ from the starter's ({block_place(guide_block)})")
    if problems:
        raise Failed("\n".join(problems))


def starter_files(manifest):
    """The starter's files, from the guide's blocks whose first line names a file: `(shared, web,
    headless, setup)`, each a `{path: block}`, and the setup commands' block. The web app is
    `shared` and `web` (its sign-in files), the headless one `shared` and `headless`."""
    shared, web, headless, setup = {}, {}, {}, None
    blocks = [b for b in manifest["blocks"] if b["path"] == GUIDE]
    for i, block in enumerate(blocks):
        first = block["text"].split("\n", 1)[0]
        found = FILE_MARKER.match(first)
        if not found:
            continue
        {HEADLESS: headless, SIGN_IN: web}.get(block["heading"], shared)[found.group(1)] = block
        if found.group(1) == ".env.example" and i + 1 < len(blocks) and blocks[i + 1]["info"] == "sh":
            setup = blocks[i + 1]
    problems = []
    # Every block classified as part of the starter is one of its files, and every Rust file it
    # assembles is classified so: a `starter` block outside this set would be compiled nowhere.
    assembled = {(b["path"], b["fence_line"]) for part in (shared, web, headless) for b in part.values() if b.get("rust")}
    classified = {(b["path"], b["fence_line"]) for b in manifest["blocks"] if b.get("rust") and b.get("context") == "starter"}
    for path, line in sorted(classified - assembled):
        problems.append(f"{path}:{line}: classified `starter`, but the starter check doesn't assemble it")
    for path, line in sorted(assembled - classified):
        problems.append(f"{path}:{line}: a starter file that blocks.toml doesn't classify as `starter`")
    for name in ("Cargo.toml", ".env.example", "src/main.rs", "src/lib.rs", "src/admin.rs", "src/models.rs"):
        if name not in shared:
            problems.append(f"{GUIDE}: no block names the starter's `{name}` on its first line")
    for name in ("src/http.rs", "src/console.rs"):
        if name not in web:
            problems.append(f"{GUIDE} ({SIGN_IN}): no block names the web app's `{name}` on its first line")
    for name in ("src/lib.rs", "src/admin.rs"):
        if name not in headless:
            problems.append(f"{GUIDE} ({HEADLESS}): no block names the headless `{name}` on its first line")
    if setup is None:
        problems.append(f"{GUIDE}: the block after `.env.example` must be the `sh` commands a reader runs")
    if problems:
        raise Failed("\n".join(problems))
    return shared, web, headless, setup


# Files the starter's build or setup reads without any Rust naming them.
STARTER_PLAIN = {"Cargo.toml", ".env.example", "build.rs"}
MIGRATIONS = "database/migrations"


def unused_files(files):
    """The starter files nothing would build: a `src/` module no `mod` declaration reaches from
    `src/main.rs` or `src/lib.rs`, a migration with no `migrations!` naming its directory, or a
    file anywhere else. Each would be written into the project and never compiled."""
    def declares(parent, name):
        block = files.get(parent)
        return bool(block) and re.search(rf"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+{re.escape(name)}\s*;", block["text"], re.M)

    roots = [files[r]["text"] for r in ("src/main.rs", "src/lib.rs") if r in files]
    found = []
    for name in sorted(files):
        if name in STARTER_PLAIN or name in ("src/main.rs", "src/lib.rs"):
            continue
        if name.startswith("src/") and name.endswith(".rs"):
            parts = name[len("src/"):-len(".rs")].split("/")
            if parts[-1] == "mod" and len(parts) > 1:
                parts = parts[:-1]  # `src/a/mod.rs` is the module `a`
            module, parent_parts = parts[-1], parts[:-1]
            parents = (["src/main.rs", "src/lib.rs"] if not parent_parts
                       else [f"src/{'/'.join(parent_parts)}.rs", f"src/{'/'.join(parent_parts)}/mod.rs"])
            if not any(declares(p, module) for p in parents):
                found.append((name, f"no `mod {module};` in {' or '.join(parents)} reaches it"))
        elif name.startswith(MIGRATIONS + "/") and name.endswith(".rs") and name.count("/") == 2:
            if not any(re.search(rf'migrations!\([^)]*"{MIGRATIONS}"', root) for root in roots):
                found.append((name, f"no `migrations!` in src/main.rs or src/lib.rs reads {MIGRATIONS}"))
        else:
            found.append((name, "the starter check doesn't know what builds or reads it"))
    return found


def check_consumed(files, project):
    problems = [f"{block_place(files[name])}: `{name}` is written into the {project} starter but never built: {why}"
                for name, why in unused_files(files)]
    if problems:
        raise Failed("\n".join(problems))


def write_project(directory, files):
    if directory.exists():
        shutil.rmtree(directory)
    for name, block in files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(block["text"] + "\n")
    # The one thing the harness adds: backroom from this checkout instead of crates.io.
    with open(directory / "Cargo.toml", "a") as f:
        f.write(f'\n[patch.crates-io]\nbackroom = {{ path = "{ROOT / "crates/backroom"}" }}\n')


def starter_build(directory, files, target):
    """`cargo build` in the project; returns the binary. A compile error names the guide's block."""
    saved = target / "Cargo.lock"
    shutil.copy(saved if saved.exists() else ROOT / "Cargo.lock", directory / "Cargo.lock")
    proc = run(["cargo", "build", "--message-format=json"], cwd=directory, env={"CARGO_TARGET_DIR": str(target)})
    messages = list(cargo_messages(proc.stdout))
    by_file = {name: block for name, block in files.items()}
    if proc.returncode != 0:
        lines = []
        for message in messages:
            if message.get("reason") != "compiler-message" or message["message"].get("level") != "error":
                continue
            diag = message["message"]
            primary = next((s for s in diag.get("spans", []) if s.get("is_primary")), None)
            place = "(the starter)"
            if primary:
                name = os.path.relpath(os.path.join(directory, primary["file_name"]), directory)
                block = by_file.get(name)
                if block:
                    place = block_place(block, block["body_start"] + primary["line_start"] - 1)
            lines.append(f"{place}: {diag['message']}")
            lines.append("    " + (diag.get("rendered") or "").strip().replace("\n", "\n    "))
        if not lines:
            cargo_toml = files["Cargo.toml"]
            lines.append(f"{block_place(cargo_toml)}: the starter doesn't build:\n{proc.stderr.strip()}")
        raise Failed("\n".join(lines))
    shutil.copy(directory / "Cargo.lock", saved)
    for message in messages:
        if message.get("reason") == "compiler-artifact" and message.get("executable") and "my-app" in message["package_id"]:
            return Path(message["executable"])
    raise Failed(f"{directory}: `cargo build` reported no executable")


# What the starter's processes take from the caller's environment: enough to run a program, and
# nothing laravel reads as configuration. Laravel prefers the process environment to `.env`, so an
# exported `DATABASE_URL` (or `DB_*`, `APP_ENV`, `SESSION_DRIVER`, …) would point the starter's
# migrations, its first admin and its server at the caller's own database.
APP_ENV_KEEP = ("PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TZ", "TMPDIR", "SYSTEMROOT", "RUST_BACKTRACE")


def app_env(overrides=None):
    """The environment a starter process runs in: `APP_ENV_KEEP` from ours, then `overrides`."""
    env = {k: v for k, v in os.environ.items() if k in APP_ENV_KEEP}
    env.update(overrides or {})
    return env


def run_app(directory, exe, args, overrides=None):
    """The starter's executable with `args`, in its directory, under `app_env`."""
    return subprocess.run([str(exe), *args], cwd=directory, env=app_env(overrides), text=True, capture_output=True)


def starter_setup(directory, exe, setup):
    """Runs the guide's own commands, `cargo run -- …` as the binary just built; returns what
    they printed."""
    import shlex

    printed = []
    for n, raw in enumerate(setup["text"].split("\n")):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        words = shlex.split(line)
        place = block_place(setup, setup["body_start"] + n)
        if words[:3] == ["cargo", "run", "--"]:
            proc = run_app(directory, exe, words[3:])
            if proc.returncode != 0:
                raise Failed(f"{place}: `{line}` failed:\n{scrub(proc.stdout + proc.stderr)}")
            printed.append(proc.stdout)
        elif words[0] == "cp" and len(words) == 3:
            shutil.copy(directory / words[1], directory / words[2])
        elif words[:2] == ["mkdir", "-p"]:
            for name in words[2:]:
                (directory / name).mkdir(parents=True, exist_ok=True)
        else:
            raise Failed(f"{place}: `{line}` isn't a command the starter check knows how to run")
    return "".join(printed)


def token_block(manifest):
    """The headless section's `sh` block that mints the service's token."""
    for block in manifest["blocks"]:
        if block["path"] == GUIDE and block["heading"] == HEADLESS and block["info"] == "sh" and "backroom:token" in block["text"]:
            return block
    raise Failed(f"{GUIDE} ({HEADLESS}): no `sh` block runs `backroom:token`")


FIRST_ADMIN = "admin:create"


def first_admin_block(manifest):
    """The sign-in section's `sh` block that creates the first admin."""
    for block in manifest["blocks"]:
        if block["path"] == GUIDE and block["heading"] == SIGN_IN and block["info"] == "sh" and FIRST_ADMIN in block["text"]:
            return block
    raise Failed(f"{GUIDE} ({SIGN_IN}): no `sh` block runs `{FIRST_ADMIN}`")


def first_admin_identity(block):
    """The email the guide's command creates its admin with (its first argument) and the name the
    panel shows for them (`--name`, else the command's default)."""
    import shlex

    for line in block["text"].split("\n"):
        words = shlex.split(line.strip()) if line.strip() and not line.strip().startswith("#") else []
        if FIRST_ADMIN in words:
            rest = words[words.index(FIRST_ADMIN) + 1:]
            if rest and not rest[0].startswith("-"):
                name = next((rest[i + 1] for i, w in enumerate(rest[:-1]) if w == "--name"), None)
                name = name or next((w.split("=", 1)[1] for w in rest if w.startswith("--name=")), "Admin")
                return rest[0], name
    raise Failed(f"{block_place(block)}: `{FIRST_ADMIN}` names no email to sign in with")


def app(directory, exe, *args):
    proc = run_app(directory, exe, args)
    if proc.returncode != 0:
        raise Failed(f"`{' '.join(args)}` failed in the starter:\n{scrub(proc.stdout + proc.stderr)}")
    return proc.stdout


def inspect_json(text):
    return json.loads(text[text.index("{"):])


def check_web(directory, exe, files, first_admin):
    """The documented actor may do everything with the documented resource, and so may an agent
    acting for them; an agent that acts for nobody may do nothing. Then the guide's own first admin
    goes through the browser journey (`journey`)."""
    admin = inspect_json(app(directory, exe, "backroom:inspect", "--all", "--actor", "human:admin", "--json"))
    resources = admin["actors"][0]["resources"]
    place = block_place(files["src/admin.rs"])
    if "articles" not in resources:
        raise Failed(f"{place}: an admin's panel has no `articles` resource (has: {', '.join(sorted(resources)) or 'none'})")
    crud = ("list", "get", "create", "update", "delete")
    ops = resources["articles"]["operations"]
    refused = [op for op in crud if ops.get(op) != "allow"]
    if refused:
        raise Failed(f"{place}: an admin can't {', '.join(refused)} articles")

    def agent_ops(spec):
        agent = inspect_json(app(directory, exe, "backroom:inspect", "--all", "--actor", spec, "--json"))
        ops = agent["actors"][0]["resources"].get("articles", {}).get("operations", {})
        missing = [op for op in crud if op not in ops]
        if missing:
            raise Failed(f"{place}: `{spec}`'s snapshot says nothing of {', '.join(missing)} on articles")
        return ops

    ops = agent_ops("agent:admin:standard")
    refused = [op for op in crud if ops.get(op) != "allow"]
    if refused:
        raise Failed(f"{place}: an admin's agent can't {', '.join(refused)} articles")
    ops = agent_ops("agent:x")
    allowed = [op for op in crud if ops[op] != "deny"]
    if allowed:
        raise Failed(f"{place}: an agent that acts for nobody can {', '.join(allowed)} articles")
    check_first_admin_guards(directory, exe, files)
    journey(directory, exe, files, first_admin)


def starter_users(directory):
    """The emails in the starter's `users` table, read from the SQLite file its `.env` names."""
    import sqlite3

    url = next((line.split("=", 1)[1].strip().strip('"') for line in (directory / ".env").read_text().splitlines()
                if line.startswith("DATABASE_URL=")), "")
    found = re.match(r"sqlite://([^?]+)", url)
    if not found:
        raise Failed(f"{directory / '.env'}: `DATABASE_URL` isn't a SQLite file ({url!r})")
    with contextlib.closing(sqlite3.connect(directory / found.group(1))) as db:
        return [row[0] for row in db.execute("SELECT email FROM users")]


# `admin:create` runs where the starter's `.env` says (`APP_ENV=local`); each case overrides that or
# hands it an email the login form would refuse, and must be refused with no user written.
FIRST_ADMIN_REFUSALS = [
    ("with APP_ENV=production", {"APP_ENV": "production"}, "guard@example.com", "runs only with APP_ENV=local"),
    ("with APP_ENV=staging", {"APP_ENV": "staging"}, "guard@example.com", "runs only with APP_ENV=local"),
    ("for an email of only spaces", {}, "   ", "email"),
    ("for a malformed email", {}, "not-an-email", "email"),
]


def check_first_admin_guards(directory, exe, files):
    place = block_place(files["src/console.rs"])
    for what, overrides, email, said in FIRST_ADMIN_REFUSALS:
        before = starter_users(directory)
        proc = run_app(directory, exe, [FIRST_ADMIN, email], overrides)
        after = starter_users(directory)
        output = scrub(proc.stdout + proc.stderr)
        if proc.returncode == 0 or after != before:
            raise Failed(f"{place}: `{FIRST_ADMIN}` ran {what} (exit {proc.returncode}, users {before} → {after}):\n{output}")
        if said not in output:
            raise Failed(f"{place}: `{FIRST_ADMIN}` {what} exited {proc.returncode} without saying `{said}`:\n{output}")
    say(f"starter: web: `{FIRST_ADMIN}` refuses {', '.join(w for w, *_ in FIRST_ADMIN_REFUSALS)}, and writes no user")


def redact(text, secret):
    """`text` without `secret`: a diagnostic never shows the generated password."""
    return text.replace(secret, "[password]") if secret else text


def scrub(output):
    """A command's output as a failure reports it: every password a `Password: …` line printed is
    redacted, on that line and wherever else it appears."""
    for secret in set(re.findall(r"^Password: (\S+)", output, re.M)):
        output = redact(output, secret)
    return output


# The browser half of the web starter's check: a Node package of its own, so the check needs only
# Playwright, not the SPA's toolchain.
JOURNEY = ROOT / "scripts/starter-journey"


def journey(directory, exe, files, first_admin):
    """A guest who opens `/admin` is sent to the guide's login page; the admin the guide's command
    created signs in with the password it printed, creates an article, sees it after a full reload,
    signs out and is sent back to sign in."""
    if not (JOURNEY / "node_modules/playwright/package.json").exists():
        raise Failed(f"the starter's browser journey needs Playwright: (cd {JOURNEY.relative_to(ROOT)} && npm ci && npx playwright install chromium)")
    # The journey's page checks first, against pages that must fail them.
    proc = subprocess.run(["node", "--test", "steps.test.mjs"], cwd=JOURNEY, capture_output=True, text=True)
    if proc.returncode != 0:
        raise Failed(f"{JOURNEY.relative_to(ROOT)}/steps.test.mjs failed:\n{(proc.stdout + proc.stderr).strip()[-4000:]}")
    email, name = first_admin_identity(first_admin)
    printed = starter_setup(directory, exe, first_admin)
    password = re.search(r"^Password: (\S+)$", printed, re.M)
    if not password:
        raise Failed(f"{block_place(first_admin)}: `{FIRST_ADMIN}` printed no `Password: …` line:\n{printed}")
    password = password.group(1)
    place = f"{block_place(files['src/http.rs'])}, {block_place(first_admin)}"
    with serving(directory, exe, "/login") as base:
        proc = subprocess.run(["node", str(JOURNEY / "journey.mjs")], cwd=JOURNEY, capture_output=True, text=True,
                              env={**os.environ, "JOURNEY_BASE": base, "JOURNEY_EMAIL": email, "JOURNEY_NAME": name, "JOURNEY_PASSWORD": password})
        if proc.returncode != 0:
            raise Failed(f"{place}: the browser journey failed:\n{redact((proc.stdout + proc.stderr).strip(), password)}")
    for line in proc.stdout.strip().splitlines():
        say(f"starter: web: {line}")


def free_port():
    import socket

    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def http(method, url, token=None, body=None):
    import urllib.error
    import urllib.request

    request = urllib.request.Request(url, method=method, data=json.dumps(body).encode() if body is not None else None)
    request.add_header("Accept", "application/json")
    if body is not None:
        request.add_header("Content-Type", "application/json")
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, response.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


# The headless panel's API mount (the guide's panel keeps the default): its Bearer API, its MCP
# endpoint, the retired v1 API's answer and signed file downloads all live under it.
HEADLESS_MOUNT = "/api/admin"


def headless_route(uri):
    """Whether a route belongs to the headless panel: under its API mount, not merely any
    `/api/` route."""
    return uri in LARAVEL_ROUTES or uri == HEADLESS_MOUNT or uri.startswith(HEADLESS_MOUNT + "/")


@contextlib.contextmanager
def serving(directory, exe, probe):
    """`serve` on a free port until the block ends; yields its base URL once `probe` answers. A
    failure inside the block carries the server's log."""
    import time

    port = free_port()
    log = directory / "serve.log"
    with open(log, "w") as out:
        server = subprocess.Popen([str(exe), "serve", "--host", "127.0.0.1", "--port", str(port)], cwd=directory, env=app_env(), stdout=out, stderr=subprocess.STDOUT)
    try:
        base = f"http://127.0.0.1:{port}"
        for _ in range(300):
            if server.poll() is not None:
                raise Failed(f"`serve` exited ({server.returncode})")
            try:
                http("GET", base + probe)
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise Failed(f"`serve` didn't answer on port {port}")
        yield base
    except Failed as e:
        raise Failed(f"{e}\nthe server's log:\n{log.read_text()}") from None
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()


def check_headless(directory, exe, files, minting):
    place = block_place(files["src/admin.rs"])
    # The guide's own command, so a reader's copy and the check mint the same token.
    minted = starter_setup(directory, exe, minting)
    token = re.search(r"\bbkrm_[A-Za-z0-9]+", minted)
    if not token:
        raise Failed(f"{block_place(minting)}: `backroom:token` printed no token:\n{minted}")
    token = token.group(0)
    routes = json.loads(app(directory, exe, "route:list", "--json"))
    web = sorted({r["uri"] for r in routes if not headless_route(r["uri"])})
    if web:
        raise Failed(f"{place}: the headless app registers routes outside its API and MCP: {', '.join(web[:8])}")
    with serving(directory, exe, "/api/admin/v2/schema") as base:
        api = base + "/api/admin/v2"
        status, text = http("GET", api + "/schema", token)
        if status != 200:
            raise Failed(f"{place}: a reporter's `/schema` answered {status}: {text}")
        slugs = [r.get("slug") for r in json.loads(text).get("resources", [])]
        if "articles" not in slugs:
            raise Failed(f"{place}: a reporter's schema has no `articles` resource (has: {', '.join(map(str, slugs)) or 'none'})")
        status, text = http("POST", api + "/resources/articles", token, {"title": "Hello", "body": "From the starter check.", "status": "draft"})
        if status != 201:
            raise Failed(f"{place}: a reporter's create answered {status}: {text}")
        created = json.loads(text)
        key = (created.get("data") or created).get("id")
        status, text = http("GET", f"{api}/resources/articles/records/{key}", token)
        if status != 200 or json.loads(text)["data"]["title"] != "Hello":
            raise Failed(f"{place}: reading the article back ({key}) answered {status}: {text}\ncreated: {created}")
        status, _ = http("GET", base + "/admin")
        if status != 404:
            raise Failed(f"{place}: `/admin` answered {status} on a headless app")


def starter_lock(target):
    import fcntl

    handle = open(target / ".docs-check.lock", "w")
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        say("starter: waiting for another run to finish")
        fcntl.flock(handle, fcntl.LOCK_EX)
    return handle


EXISTING_APP = "An existing app"
# A migration command in a code span, with or without arguments: `cargo run -- migrate --force`.
MIGRATE_COMMAND = r"`(?:cargo run --|laravel|\./[\w.-]+) migrate(?:\s[^`]*)?`"


def existing_app_order(text):
    """Problems with the guide's existing-app steps: a step that runs a migration command
    (`cargo run -- migrate …`, `laravel migrate …`, `./app migrate …`) must come after the step
    that registers the panel, whose provider brings backroom's migrations (one before it creates
    none of backroom's tables). A word about `migrate` that isn't a command doesn't count."""
    section = re.search(rf"^## {re.escape(EXISTING_APP)}\n(.*?)(?=^## )", text, re.M | re.S)
    if not section:
        return [f"{GUIDE}: no `## {EXISTING_APP}` section"]
    items = re.findall(r"^\d+\. (.*)$", section.group(1), re.M)
    register = next((i for i, item in enumerate(items) if "(#4-register-the-panel)" in item), None)
    migrate = [i for i, item in enumerate(items) if re.search(MIGRATE_COMMAND, item)]
    if register is None:
        return [f"{GUIDE} ({EXISTING_APP}): no step links step 4 to register the panel"]
    if not migrate:
        return [f"{GUIDE} ({EXISTING_APP}): no step runs `migrate`"]
    return [f"{GUIDE} ({EXISTING_APP}): step {i + 1} runs `migrate` before step {register + 1} registers the panel, "
            "so backroom's tables are never created" for i in migrate if i < register]


DEPLOYMENT = "crates/backroom/docs/deployment.md"
# The commands the deployment guide schedules, as `schedule:list --json` names them.
SCHEDULED = ["app backroom:prune", "app backroom:runs:reconcile", "app backroom:files:sweep", "app backroom:impersonations:sweep"]
SCHEDULE_REGISTRATION = ("pub mod schedule;", ".with_schedule(schedule::tasks)")


def schedule_block(manifest):
    """The deployment guide's `src/schedule.rs`, whose text must say how to register it."""
    block = next((b for b in manifest["blocks"] if b["path"] == DEPLOYMENT and b["text"].split("\n", 1)[0] == "// src/schedule.rs"), None)
    if block is None:
        raise Failed(f"{DEPLOYMENT}: no block names `src/schedule.rs` on its first line")
    text = (ROOT / DEPLOYMENT).read_text()
    missing = [needed for needed in SCHEDULE_REGISTRATION if f"`{needed}`" not in text]
    if missing:
        raise Failed(f"{block_place(block)}: the guide no longer tells the reader to add {', '.join(missing)}")
    return block


def check_schedule(directory, files, target, block):
    """The deployment guide's schedule, added to the starter the way its text says, is what
    `schedule:list` lists: each scheduled command, on one runner."""
    lib = files["src/lib.rs"]["text"]
    patched = re.sub(r"^pub mod ", "pub mod schedule;\npub mod ", lib, count=1, flags=re.M)
    patched = patched.replace("Application::configure()\n", "Application::configure()\n        .with_schedule(schedule::tasks)\n", 1)
    if patched.count("schedule") - lib.count("schedule") != 3:
        raise Failed(f"{block_place(files['src/lib.rs'])}: no `pub mod` and `Application::configure()` line to register the deployment guide's schedule at")
    added = {**files, "src/lib.rs": {**files["src/lib.rs"], "text": patched}, "src/schedule.rs": block}
    # Into the set-up project, which keeps its `.env` and database.
    for name in ("src/lib.rs", "src/schedule.rs"):
        (directory / name).write_text(added[name]["text"] + "\n")
    exe = starter_build(directory, added, target)
    output = app(directory, exe, "schedule:list", "--json")
    line = next((line for line in output.splitlines() if line.startswith("[")), None)
    if line is None:
        raise Failed(f"{block_place(block)}: `schedule:list --json` printed no list:\n{scrub(output)}")
    listed = {task["command"]: task for task in json.loads(line)}
    problems = [f"`schedule:list` doesn't list `{command}`" for command in SCHEDULED if command not in listed]
    problems += [f"`{command}` isn't on one runner" for command in SCHEDULED if command in listed and not listed[command]["on_one_server"]]
    if problems:
        raise Failed(f"{block_place(block)}: the starter with the deployment guide's schedule: {'; '.join(problems)} (lists: {', '.join(sorted(listed)) or 'nothing'})")


SKILL = "crates/backroom/skills/using-backroom/SKILL.md"
SKILL_APP = "5. A minimal complete app"
TESTING = "crates/backroom/docs/api-and-testing.md"
PANEL_TESTS = "tests/admin.rs"
# What the sample test must have run for its pass to mean anything.
PANEL_TEST_NAMES = ("support_closes_tickets_and_deletes_none", "a_guest_gets_nothing")


def ticket_files(manifest):
    """The skill's sample app and the testing guide's tests of it, as files of the starter."""
    files = {}
    for block in manifest["blocks"]:
        if (block["path"], block["heading"]) != (SKILL, SKILL_APP) and block["path"] != TESTING:
            continue
        found = FILE_MARKER.match(block["text"].split("\n", 1)[0])
        if found:
            files[found.group(1)] = block
    missing = [f"{where}: no block names `{name}` on its first line" for where, name in
               ((SKILL, "src/admin.rs"), (TESTING, PANEL_TESTS)) if name not in files]
    if missing or not any(name.startswith(MIGRATIONS) for name in files):
        raise Failed("\n".join(missing) or f"{SKILL} ({SKILL_APP}): no block names the tickets' migration")
    return files


def check_tickets(directory, web_files, target, setup, tickets):
    """The skill's app passes the testing guide's tests, twice in a row, and the database the app
    is configured with is the same file, byte for byte, afterwards."""
    files = {**web_files, **tickets}
    tests = files[PANEL_TESTS]
    check_consumed({name: block for name, block in files.items() if name != PANEL_TESTS}, "tickets")
    write_project(directory, files)
    exe = starter_build(directory, files, target)
    starter_setup(directory, exe, setup)
    database = directory / "storage/app.sqlite"
    before = hashlib.sha256(database.read_bytes()).hexdigest()
    # Cargo finds its own homes in these; laravel reads neither as configuration.
    keep = {k: os.environ[k] for k in ("CARGO_HOME", "RUSTUP_HOME", "RUSTC_WRAPPER") if k in os.environ}
    for attempt in ("first", "second"):
        proc = subprocess.run(["cargo", "test", "--test", "admin"], cwd=directory, text=True, capture_output=True,
                              env=app_env({**keep, "CARGO_TARGET_DIR": str(target)}))
        ran = [name for name in PANEL_TEST_NAMES if f"test {name} ... ok" in proc.stdout]
        if proc.returncode != 0 or len(ran) != len(PANEL_TEST_NAMES):
            raise Failed(f"{block_place(tests)}: the sample tests failed on their {attempt} run in the skill's app "
                         f"({', '.join(ran) or 'none'} passed):\n{scrub(proc.stdout + proc.stderr)[-6000:]}")
    if hashlib.sha256(database.read_bytes()).hexdigest() != before:
        raise Failed(f"{block_place(tests)}: the sample tests changed the app's own database, storage/app.sqlite")


def starter(manifest=None):
    manifest = manifest or check_examples_crate()
    check_pins(manifest)
    problems = existing_app_order((ROOT / GUIDE).read_text())
    if problems:
        raise Failed("\n".join(problems))
    shared, web, headless, setup = starter_files(manifest)
    minting = token_block(manifest)
    first_admin = first_admin_block(manifest)
    scheduled = schedule_block(manifest)
    tickets = ticket_files(manifest)
    target = TARGET / "docs-check/starter"
    target.mkdir(parents=True, exist_ok=True)
    lock = starter_lock(target)
    # Each run has its own directories; the target directory (both projects are `my-app`) is
    # shared, so the two are built and checked one after the other, under the lock.
    base = SCRATCH / f"starter-{os.getpid()}"
    try:
        web_dir, headless_dir = base / "starter-web", base / "starter-headless"
        web_files, headless_files = {**shared, **web}, {**shared, **headless}
        check_consumed(web_files, "web")
        check_consumed(headless_files, "headless")
        write_project(web_dir, web_files)
        exe = starter_build(web_dir, web_files, target)
        starter_setup(web_dir, exe, setup)
        # Before the headless build: both are `my-app` in one target directory, so it replaces
        # this executable.
        check_web(web_dir, exe, web_files, first_admin)
        say("starter: web: built, migrated; an admin and their agent manage articles, an agent that acts for nobody can't")
        check_tickets(base / "starter-tickets", web_files, target, setup, tickets)
        say("starter: tickets: the skill's app passes the testing guide's tests twice; its own database is untouched")
        write_project(headless_dir, headless_files)
        exe = starter_build(headless_dir, headless_files, target)
        starter_setup(headless_dir, exe, setup)
        check_headless(headless_dir, exe, headless_files, minting)
        say("starter: headless: API and MCP routes only; a reporter service created and read an article")
        check_schedule(headless_dir, headless_files, target, scheduled)
        say(f"starter: the deployment guide's schedule, registered as it says, lists {len(SCHEDULED)} commands on one runner")
    finally:
        shutil.rmtree(base, ignore_errors=True)
        lock.close()


# ---------------------------------------------------------------------------------------------
# The reference

REFERENCE = "crates/backroom/docs/reference.md"
FAMILIES = "crates/backroom-docs/reference.toml"
TOOLCHAIN = "scripts/rustdoc-json-toolchain"


def public_api():
    """`scripts/public-api.py`, imported (its name has a hyphen, and `-I` keeps `scripts/` off the
    path)."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("public_api", ROOT / "scripts/public-api.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pinned_toolchain():
    return (ROOT / TOOLCHAIN).read_text().strip()


def extract_rustdoc():
    """backroom's rustdoc JSON, as users build it (`database-sqlite`, `s3`, `ai`), without hidden items,
    `wire-contract` or `testing`. `BACKROOM_DOCS_RUSTDOC_JSON` reads a file instead."""
    given = os.environ.get("BACKROOM_DOCS_RUSTDOC_JSON")
    if given:
        return Path(given)
    pin = pinned_toolchain()
    cargo = ["cargo"]
    if shutil.which("rustup"):
        active = run(["rustc", "--version"]).stdout.split()
        if len(active) < 2 or active[1] != pin:
            cargo.append(f"+{pin}")
    target = TARGET / "docs-check/rustdoc"
    proc = run([*cargo, "rustdoc", "-p", "backroom", "--features", "database-sqlite,s3,ai",
                "--", "-Zunstable-options", "--output-format", "json"],
               env={"CARGO_TARGET_DIR": str(target), "RUSTC_BOOTSTRAP": "1"})
    if proc.returncode != 0:
        raise Failed(f"rustdoc JSON didn't build (toolchain {pin}):\n{proc.stderr}")
    return target / "doc/backroom.json"


def receiver(sig):
    """`"value"`, `"mut"`, `"ref"` or None: how a function takes `self`."""
    inputs = sig.get("inputs") or []
    if not inputs or inputs[0][0] != "self":
        return None
    ty = inputs[0][1]
    if ty == {"generic": "Self"}:
        return "value"
    ref = ty.get("borrowed_ref")
    if ref and ref.get("type") == {"generic": "Self"}:
        return "mut" if ref.get("is_mutable") else "ref"
    return None


def returned(output, owner):
    """The type id a function's output names (through a reference), `owner` for `Self`."""
    if not isinstance(output, dict):
        return None
    if "borrowed_ref" in output:
        output = output["borrowed_ref"].get("type") or {}
    if output == {"generic": "Self"}:
        return owner
    path = output.get("resolved_path")
    return str(path["id"]) if path and path.get("id") is not None else None


def named_ids(value):
    """Every type id a signature names, generic arguments and bounds included."""
    if isinstance(value, dict):
        for key, inner in value.items():
            if key in ("resolved_path", "trait") and isinstance(inner, dict) and inner.get("id") is not None:
                yield str(inner["id"])
            yield from named_ids(inner)
    elif isinstance(value, list):
        for inner in value:
            yield from named_ids(inner)


class Api:
    """The reachable types of backroom's rustdoc JSON and their public inherent methods."""

    TYPE_KINDS = ("struct", "enum", "union")

    def __init__(self, doc, public_api_module):
        self.doc = doc
        self.index = doc["index"]
        walk = public_api_module.Walk(doc, describe=False)
        self.paths = {}  # type id → its public paths
        for item_id, paths in walk.paths.items():
            if self.kind(item_id) in self.TYPE_KINDS:
                self.paths[item_id] = sorted(paths)
        self.reachable = set(walk.paths)
        self.crate = self.index[str(doc["root"])]["name"]
        # The functions a reader calls unqualified (`field(..)`, `options_from(..)`): those at the
        # crate root and in the prelude. A bare call to one is no method of the section's owner,
        # and its chain continues on what it returns. Functions of other modules are always
        # written with their path, so their names never excuse a call.
        self.functions = {}
        for item_id, paths in walk.paths.items():
            if self.kind(item_id) == "function" and any(self.unqualified(p) for p in paths):
                self.functions.setdefault(self.index[item_id]["name"], item_id)
        self._methods = {}

    @staticmethod
    def unqualified(path):
        parts = path.split("::")
        return len(parts) == 2 or (len(parts) == 3 and parts[1] == "prelude")

    def kind(self, item_id):
        item = self.index.get(item_id)
        return next(iter(item["inner"])) if item else None

    def name(self, type_id):
        return self.index[type_id]["name"]

    def label(self, type_id):
        return min(self.paths.get(type_id) or [self.name(type_id)], key=len)

    def methods(self, type_id):
        """`{name: [function item]}`: every public function of the type's inherent impls."""
        if type_id in self._methods:
            return self._methods[type_id]
        found = {}
        inner = self.index[type_id]["inner"][self.kind(type_id)]
        for impl_id in inner.get("impls", []):
            impl = self.index.get(str(impl_id), {}).get("inner", {}).get("impl")
            if not impl or impl.get("trait") is not None or impl.get("blanket_impl") or impl.get("is_synthetic"):
                continue
            for item_id in impl.get("items", []):
                item = self.index.get(str(item_id))
                if item and "function" in item["inner"] and item.get("visibility") == "public":
                    found.setdefault(item["name"], []).append(item)
        self._methods[type_id] = found
        return found

    def callable(self, type_id):
        """Every method name a call on the type can reach in backroom's own impls: inherent ones
        and those of trait impls (`Default::default`), so a trait method isn't stale."""
        names = set(self.methods(type_id))
        inner = self.index[type_id]["inner"][self.kind(type_id)]
        for impl_id in inner.get("impls", []):
            impl = self.index.get(str(impl_id), {}).get("inner", {}).get("impl")
            if impl and impl.get("trait") is not None and not impl.get("blanket_impl"):
                names.update(self.index[str(i)]["name"] for i in impl.get("items", []) if str(i) in self.index)
        return names

    def is_builder(self, type_id, function):
        sig = function["inner"]["function"]["sig"]
        return receiver(sig) in ("value", "mut") and returned(sig.get("output"), type_id) == type_id

    def builders(self, type_id):
        return sorted(n for n, fs in self.methods(type_id).items() if any(self.is_builder(type_id, f) for f in fs))

    def returns(self, type_id, method):
        """The type a method of `type_id` returns, or None when it isn't a known method."""
        for function in self.methods(type_id).get(method, []):
            found = returned(function["inner"]["function"]["sig"].get("output"), type_id)
            if found:
                return found
        return None

    def function_returns(self, name):
        function = self.index[self.functions[name]]
        return returned(function["inner"]["function"]["sig"].get("output"), None)

    def resolve(self, name):
        """The type ids a families-file name means: a qualified path matches the type's public
        paths; a bare name matches every reachable type with that last path segment."""
        if "::" in name:
            return sorted(t for t, paths in self.paths.items() if name in paths)
        return sorted(t for t, paths in self.paths.items() if any(p.rsplit("::", 1)[1] == name for p in paths))

    def crate_type(self, type_id):
        """Whether `type_id` is a struct, enum, union or trait of backroom itself."""
        item = self.index.get(type_id)
        if item:
            return item.get("crate_id") == 0 and self.kind(type_id) in (*self.TYPE_KINDS, "trait")
        entry = self.doc.get("paths", {}).get(type_id)
        return bool(entry) and entry.get("crate_id") == 0 and entry.get("kind") in (*self.TYPE_KINDS, "trait")

    def unreachable(self):
        """`(type name, owner, method)` for each public method whose signature names a backroom
        type no public path reaches."""
        found = set()
        for type_id in self.paths:
            for name, functions in self.methods(type_id).items():
                for function in functions:
                    for named in named_ids(function["inner"]["function"]["sig"]):
                        if named not in self.reachable and self.crate_type(named):
                            entry = self.index.get(named) or self.doc["paths"][named]
                            label = entry.get("name") or "::".join(entry.get("path", []))
                            found.add((label, self.label(type_id), name))
        return sorted(found)


# --- reference.md: owner sections and the calls they document --------------------------------

HEADING = re.compile(r"^(#{1,6})\s+(.*)$")
SPAN_RE = re.compile(r"(`+)(.+?)\1")
IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
CLOSE = {"(": ")", "[": "]", "{": "}", "<": ">"}


def code_spans(line):
    return [m.group(2).strip() for m in SPAN_RE.finditer(line)]


def skip_literal(text, i):
    """The index after the string or char literal at `text[i]` (a `"` or a `'`), escapes
    included; a `'` that starts no char literal is a lifetime (`&'static str`) and is one
    character."""
    n = len(text)
    if text[i] == '"':
        j = i + 1
        while j < n and text[j] != '"':
            j += 2 if text[j] == "\\" else 1
        return min(j + 1, n)
    if i + 2 < n and text[i + 1] != "\\" and text[i + 2] == "'":
        return i + 3  # 'x'
    if i + 1 < n and text[i + 1] == "\\":
        end = text.find("'", i + 3)
        return n if end < 0 else end + 1  # '\n', '\u{..}'
    return i + 1


def skip_group(text, i):
    """The index after the balanced group opening at `text[i]`."""
    opener, closer, depth = text[i], CLOSE[text[i]], 0
    while i < len(text):
        c = text[i]
        if c in "\"'" and opener != "<":
            i = skip_literal(text, i)
            continue
        if c == opener:
            depth += 1
        elif c == closer:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return i


def read_path(text, i):
    """`(segments, end)` for an identifier path at `i` (`a::B::c`, turbofish and generics
    skipped)."""
    segments = []
    while True:
        m = IDENT.match(text, i)
        if not m:
            break
        segments.append(m.group(0))
        i = m.end()
        if text.startswith("<", i) and segments[-1][:1].isupper():
            i = skip_group(text, i)  # `Options<M>::new`
        if text.startswith("::<", i):
            i = skip_group(text, i + 2)  # turbofish
        if text.startswith("::", i) and IDENT.match(text, i + 2):
            i += 2
            continue
        break
    return segments, i


def chains(span):
    """The call chains a code span writes: `[(qualifier, [name, ...], receiver)]`, where
    `qualifier` is the path before the first call (`[]` for a bare call or one on a receiver) and
    `receiver` says whether the first call had one (`o.label(..)`, `.label(..)`). Arguments, macro
    invocations, brackets and braces are skipped, and a bare identifier names nothing."""
    if span.startswith("fn ") or span.startswith("#["):
        return []
    found = []
    i = 0
    while i < len(span):
        c = span[i]
        if c in "([{":
            i = skip_group(span, i)
            continue
        if c in "\"'":
            i = skip_literal(span, i)
            continue
        start_dot = c == "." and IDENT.match(span, i + 1)
        if not (IDENT.match(span, i) and (i == 0 or not (span[i - 1].isalnum() or span[i - 1] == "_"))) and not start_dot:
            i += 1
            continue
        qualifier = []
        if start_dot:
            i += 1
        else:
            segments, j = read_path(span, i)
            if span.startswith("!", j):  # a macro and its arguments
                i = j + 1
                if i < len(span) and span[i] in "([{":
                    i = skip_group(span, i)
                continue
            if span.startswith(".", j) and len(segments) == 1 and IDENT.match(span, j + 1):
                i = j + 1  # a receiver (`o.`, `f.`, `q.`)
            elif span.startswith("(", j):
                names, i = continue_chain(span, skip_group(span, j), [segments[-1]])
                found.append((segments[:-1], names, False))
                continue
            else:
                i = j
                continue
        # `.name(..)` after a receiver or at the span's start
        segments, j = read_path(span, i)
        if len(segments) == 1 and span.startswith("(", j):
            i = skip_group(span, j)
            names, i = continue_chain(span, i, [segments[0]])
            found.append(([], names, True))
        else:
            i = j
    return found


def continue_chain(span, i, names):
    while span.startswith(".", i):
        segments, j = read_path(span, i + 1)
        if len(segments) == 1 and span.startswith("(", j):
            names.append(segments[0])
            i = skip_group(span, j)
        else:
            break
    return names, i


def type_of_qualifier(qualifier):
    """The type a call's path names (`Metric::count` → `Metric`), or None for a free function."""
    for segment in reversed(qualifier):
        if segment[:1].isupper():
            return segment
    return None


def markdown_sections(text):
    """`[(level, line, title, first code span or None, [(line, text)])]`: each heading with its
    own lines (up to the next heading of any level), fences left out."""
    sections = [(0, 0, "", None, [])]
    fence = None
    for n, line in enumerate(text.split("\n"), 1):
        stripped = line.strip()
        if fence:
            if stripped.startswith(fence):
                fence = None
            continue
        m = re.match(r"^(`{3,}|~{3,})", stripped)
        if m:
            fence = m.group(1)
            continue
        h = HEADING.match(line)
        if h:
            spans = code_spans(h.group(2))
            sections.append((len(h.group(1)), n, h.group(2).strip(), spans[0] if spans else None, []))
            continue
        sections[-1][4].append((n, line))
    return sections


def owner_sections(text, section_names):
    """`{section name: (line, title, [(line, text)])}`: an owner section runs to the next heading
    of the same or a higher level; a nested owner heading starts its own section. Raises when a
    name has no heading or more than one."""
    sections = markdown_sections(text)
    owners, problems = {}, []
    for i, (level, line, title, first, _) in enumerate(sections):
        if first not in section_names:
            continue
        if first in owners:
            problems.append(f"{REFERENCE}:{line} ({title}): a second section for `{first}` (the first is at line {owners[first][0]})")
            continue
        body = []
        skipping = None
        for lvl, ln, ttl, fst, lines in sections[i + 1:]:
            if lvl <= level:
                break
            if skipping is not None and lvl <= skipping:
                skipping = None
            if skipping is None and fst in section_names:
                skipping = lvl
            if skipping is None:
                body.extend(lines)
        owners[first] = (line, title, sections[i][4] + body)
    for name in sorted(section_names):
        if name not in owners:
            problems.append(f"{REFERENCE}: no heading whose first code span is `{name}`")
    if problems:
        raise Failed("\n".join(problems))
    return owners


def qualifier_type(api, qualifier):
    """`(type id or None, problem or None)` for a call's path. A path with a module
    (`backroom::ListPage::new`) is resolved whole, so a name two types share still means one;
    one that starts at the crate and reaches no public type is a problem, not a skip. A bare type
    name (`Metric::count`) is resolved when exactly one reachable type has it."""
    named = type_of_qualifier(qualifier)
    if named is None or named == "Self":
        return None, None
    last = max(i for i, segment in enumerate(qualifier) if segment[:1].isupper())
    path = qualifier[: last + 1]
    ids = api.resolve("::".join(path) if len(path) > 1 else named)
    if len(ids) == 1:
        return ids[0], None
    if len(path) > 1 and path[0] == api.crate:
        return None, f"`{'::'.join(path)}` names no public type"
    return None, None


def stale_in_chain(api, current, names, known):
    """`(type name, method)` for the first call of `names` that a type it lands on doesn't have,
    following each call's return type, while the chain stays on types the families file names
    (covered or excluded); None once it leaves them."""
    for name in names:
        if current not in known or name[:1].isupper():
            return None  # off the known types, or an enum variant (`Range::Days(30)`)
        if name not in api.callable(current):
            return api.name(current), name
        current = api.returns(current, name)
    return None


def documented_calls(api, owner, lines, covered=frozenset()):
    """`{method: first line}` for each call the lines attribute to `owner`'s type id;
    `{method: line}` for calls on the owner whose method it doesn't have; and `[(line, type name,
    method)]` for a chain that leaves the owner and calls a method another covered type doesn't
    have (`field(M::col).eq(v).sparkle()`)."""
    calls, unknown, elsewhere = {}, {}, []
    for n, line in lines:
        for span in code_spans(line):
            for qualifier, names, receiver in chains(span):
                if type_of_qualifier(qualifier) is None:
                    if any(s[:1].islower() for s in qualifier):
                        continue  # a free function (`widgets::order_revenue(..)`)
                    current = owner
                elif type_of_qualifier(qualifier) == "Self":
                    current = owner
                else:
                    current, _ = qualifier_type(api, qualifier)
                for k, name in enumerate(names):
                    if current is None:
                        break
                    if current != owner:
                        stale = stale_in_chain(api, current, names[k:], covered)
                        if stale:
                            elsewhere.append((n, *stale))
                        break
                    if name in api.methods(owner):
                        calls.setdefault(name, n)
                    elif k == 0 and not qualifier and not receiver and name in api.functions:
                        current = api.function_returns(name)  # `field(M::col).eq(..)`
                        continue
                    else:
                        unknown.setdefault(name, n)
                    current = api.returns(current, name)
    return calls, unknown, elsewhere


def qualified_findings(api, text, covered):
    """`[(line, type name, method)]` for every chain anywhere in the file (intros, gotchas, other
    owners' sections) that starts at a type (`Type::method(..)`) or at a function called
    unqualified (`field(..)`) and calls a method a covered type it lands on doesn't have; and
    `[(line, problem)]` for a crate path that names no public type."""
    found, problems = [], []
    for _, _, _, _, lines in markdown_sections(text):
        for n, line in lines:
            for span in code_spans(line):
                for qualifier, names, receiver in chains(span):
                    if qualifier:
                        current, problem = qualifier_type(api, qualifier)
                        if problem:
                            problems.append((n, problem))
                    elif not receiver and names[0] in api.functions:
                        current, names = api.function_returns(names[0]), names[1:]
                    else:
                        continue  # a receiver of unknown type
                    stale = stale_in_chain(api, current, names, covered)
                    if stale:
                        found.append((n, *stale))
    return found, problems


def load_families(text=None):
    data = tomllib.loads(text if text is not None else (ROOT / FAMILIES).read_text())
    return data.get("family", {}), data.get("excluded", {})


def reference_findings(api, text, families, excluded):
    """Every problem the comparison finds, one line each."""
    problems = []
    resolved = {}
    for name in list(families) + list(excluded):
        ids = api.resolve(name)
        if not ids:
            where = "family" if name in families else "exclusion"
            problems.append(f"{FAMILIES}: the {where} `{name}` names no reachable type")
        elif len(ids) > 1:
            problems.append(f"{FAMILIES}: `{name}` is ambiguous ({', '.join(api.label(i) for i in ids)}); write a qualified path")
        else:
            resolved[name] = ids[0]
    claimed = {}
    for name, type_id in resolved.items():
        if type_id in claimed:
            problems.append(f"{FAMILIES}: `{name}` and `{claimed[type_id]}` are the same type")
        claimed[type_id] = name
    for type_id in sorted(api.paths, key=api.label):
        if type_id not in claimed and api.builders(type_id):
            problems.append(f"new builder type `{api.label(type_id)}` ({', '.join(api.builders(type_id)[:6])}): give it a family and a section in {REFERENCE}, or exclude it in {FAMILIES}")
    for type_name, owner, method in api.unreachable():
        problems.append(f"unreachable type `{type_name}`: `{owner}::{method}` names it, but no public path reaches it; re-export it")
    section_of = {name: family["section"] for name, family in families.items()}
    try:
        sections = owner_sections(text, set(section_of.values()))
    except Failed as e:
        problems.extend(str(e).split("\n"))
        sections = {}
    users = {}
    for name, section in section_of.items():
        users.setdefault(section, []).append(name)
    for section, names in users.items():
        if len(names) > 1:
            problems.append(f"{FAMILIES}: `{'`, `'.join(names)}` share the section `{section}`")
    reported = set()
    covered = {resolved[name] for name in families if name in resolved}
    excluded_ids = {resolved[name] for name in excluded if name in resolved}
    for name, family in families.items():
        type_id = resolved.get(name)
        if type_id is None or family["section"] not in sections:
            continue
        line, title, lines = sections[family["section"]]
        place = f"{REFERENCE}:{line} ({title})"
        methods = api.methods(type_id)
        exclude = family.get("exclude", {})
        calls, unknown, elsewhere = documented_calls(api, type_id, lines, covered | excluded_ids)
        owner = api.name(type_id)
        for method in sorted(set(methods) - set(calls) - set(exclude)):
            problems.append(f"{place}: undocumented `{owner}::{method}`")
        for method, n in sorted(unknown.items(), key=lambda kv: kv[1]):
            problems.append(f"{REFERENCE}:{n} ({title}): stale `{owner}::{method}(..)`: `{owner}` has no such public method")
            reported.add((n, owner, method))
        for n, other, method in elsewhere:
            if (n, other, method) not in reported:
                reported.add((n, other, method))
                problems.append(f"{REFERENCE}:{n} ({title}): stale `{other}::{method}(..)`: `{other}` has no such public method")
        for method in sorted(set(exclude) - set(methods)):
            problems.append(f"{FAMILIES}: obsolete exclusion `{owner}::{method}`: no such public method")
    known = covered | excluded_ids
    stale, paths = qualified_findings(api, text, known)
    for n, owner, method in stale:
        if (n, owner, method) not in reported:
            reported.add((n, owner, method))
            problems.append(f"{REFERENCE}:{n}: stale `{owner}::{method}(..)`: `{owner}` has no such public method")
    for n, problem in dict.fromkeys(paths):
        problems.append(f"{REFERENCE}:{n}: {problem}")
    return problems


def load_api(path, module=None):
    """The `Api` of a rustdoc JSON file; a layout `public-api.py` doesn't read names the pin."""
    module = module or public_api()
    try:
        doc = module.load(path)
    except module.FormatMismatch as e:
        raise Failed(f"{e}: install the pinned toolchain (rustup toolchain install {pinned_toolchain()}) or update scripts/public-api.py")
    return Api(doc, module)


KEYWORDS = "crates/backroom-macros/keywords.toml"
KEYWORD_SPAN = re.compile(r"^([a-z][a-z0-9_]*)(?:\s*=.*|\(.*\))?$")


def documented_keywords(text):
    """`{attribute: {key: line}}`: the keys the reference's action and widget passages and its
    `#[input(..)]` spans write."""
    found = {"action": {}, "widget": {}, "input": {}}
    passage = None
    for n, line in enumerate(text.split("\n"), 1):
        stripped = line.strip()
        if stripped.startswith("`#[backroom::action(..)]` attributes:"):
            passage = "action"
            continue
        if stripped.startswith("`#[backroom::widget(..)]` attributes:"):
            for span in code_spans(stripped.split("attributes:", 1)[1]):
                m = KEYWORD_SPAN.match(span)
                if m:
                    found["widget"].setdefault(m.group(1), n)
            continue
        if passage and not stripped:
            passage = None
        for span in code_spans(line):
            if span.startswith("#[input(") and span.endswith(")]"):
                inner = span[len("#[input("):-2]
                depth, start, parts = 0, 0, []
                for i, c in enumerate(inner + ","):
                    if c in "([{":
                        depth += 1
                    elif c in ")]}":
                        depth -= 1
                    elif c == "," and depth == 0:
                        parts.append(inner[start:i].strip())
                        start = i + 1
                for part in parts:
                    m = re.match(r"[a-z][a-z0-9_]*", part)
                    if m:
                        found["input"].setdefault(m.group(0), n)
            elif passage:
                m = KEYWORD_SPAN.match(span)
                if m:
                    found[passage].setdefault(m.group(1), n)
    return found


def keyword_findings(text, table):
    """The table's keys against the reference's, per attribute, in both directions."""
    problems = []
    documented = documented_keywords(text)
    for attribute in ("action", "widget", "input"):
        keys = [k["key"] for k in table[attribute]["key"]]
        written = documented[attribute]
        for key in keys:
            if key not in written:
                problems.append(f"{REFERENCE}: undocumented `{attribute}` keyword `{key}` ({KEYWORDS})")
        for key, n in sorted(written.items(), key=lambda kv: kv[1]):
            if key not in keys:
                problems.append(f"{REFERENCE}:{n}: stale `{attribute}` keyword `{key}`: {KEYWORDS} has no such key")
    return problems


# --- reference.md: exact signatures ---------------------------------------------------------
#
# The "Exact signatures" section holds `text` blocks: a line naming an owner by a public path
# (`backroom::Fields`), then its methods indented by four spaces, each as rustdoc has it, with a
# long `where` clause continued on lines indented by eight. Each is rendered from the rustdoc JSON
# and compared with whitespace collapsed.

SIGNATURES = "Exact signatures"


def last_segment(path):
    return path.rsplit("::", 1)[-1] if path else path


def render_args(args):
    if not args:
        return ""
    if "angle_bracketed" in args:
        inner = args["angle_bracketed"]
        parts = [render_generic_arg(a) for a in inner.get("args", [])]
        for c in inner.get("constraints", []):
            binding = c.get("binding", {})
            if "equality" in binding:
                parts.append(f"{c['name']} = {render_term(binding['equality'])}")
            else:
                parts.append(f"{c['name']}: {render_bounds(binding.get('constraint', []))}")
        return f"<{', '.join(parts)}>" if parts else ""
    if "parenthesized" in args:
        inner = args["parenthesized"]
        out = inner.get("output")
        return f"({', '.join(render_type(t) for t in inner.get('inputs', []))})" + (f" -> {render_type(out)}" if out else "")
    return ""


def render_term(term):
    return render_type(term["type"]) if "type" in term else term.get("constant", {}).get("expr", "_")


def render_generic_arg(arg):
    if "lifetime" in arg:
        return arg["lifetime"]
    if "type" in arg:
        return render_type(arg["type"])
    if "const" in arg:
        return arg["const"].get("expr", "_")
    return "_"


def render_path(path):
    return last_segment(path["path"]) + render_args(path.get("args"))


def render_hrtb(params):
    names = [p["name"] for p in params or []]
    return f"for<{', '.join(names)}> " if names else ""


def render_bound(bound):
    if "trait_bound" in bound:
        b = bound["trait_bound"]
        modifier = {"maybe": "?", "maybe_const": "~const "}.get(b.get("modifier"), "")
        return render_hrtb(b.get("generic_params")) + modifier + render_path(b["trait"])
    if "outlives" in bound:
        return bound["outlives"]
    return "_"


def render_bounds(bounds):
    return " + ".join(render_bound(b) for b in bounds)


def render_type(t):
    if t is None:
        return "()"
    if "generic" in t:
        return t["generic"]
    if "primitive" in t:
        return t["primitive"]
    if "resolved_path" in t:
        return render_path(t["resolved_path"])
    if "borrowed_ref" in t:
        r = t["borrowed_ref"]
        lifetime = f"{r['lifetime']} " if r.get("lifetime") else ""
        return f"&{lifetime}{'mut ' if r.get('is_mutable') else ''}{render_type(r['type'])}"
    if "tuple" in t:
        items = [render_type(i) for i in t["tuple"]]
        return f"({items[0]},)" if len(items) == 1 else f"({', '.join(items)})"
    if "slice" in t:
        return f"[{render_type(t['slice'])}]"
    if "array" in t:
        return f"[{render_type(t['array']['type'])}; {t['array']['len']}]"
    if "impl_trait" in t:
        return f"impl {render_bounds(t['impl_trait'])}"
    if "dyn_trait" in t:
        d = t["dyn_trait"]
        traits = [render_hrtb(p.get("generic_params")) + render_path(p["trait"]) for p in d.get("traits", [])]
        if d.get("lifetime"):
            traits.append(d["lifetime"])
        return f"dyn {' + '.join(traits)}"
    if "qualified_path" in t:
        q = t["qualified_path"]
        self_type = render_type(q["self_type"])
        trait = q.get("trait")
        if not trait or not trait.get("path"):
            return f"{self_type}::{q['name']}{render_args(q.get('args'))}"
        return f"<{self_type} as {render_path(trait)}>::{q['name']}{render_args(q.get('args'))}"
    if "raw_pointer" in t:
        p = t["raw_pointer"]
        return f"*{'mut' if p.get('is_mutable') else 'const'} {render_type(p['type'])}"
    if "function_pointer" in t:
        f = t["function_pointer"]
        sig = f["sig"]
        out = sig.get("output")
        return f"fn({', '.join(render_type(i[1]) for i in sig.get('inputs', []))})" + (f" -> {render_type(out)}" if out else "")
    if "infer" in t:
        return "_"
    return "?"


def render_input(name, ty):
    if name == "self":
        if ty == {"generic": "Self"}:
            return "self"
        ref = ty.get("borrowed_ref")
        if ref and ref.get("type") == {"generic": "Self"}:
            lifetime = f"{ref['lifetime']} " if ref.get("lifetime") else ""
            return f"&{lifetime}{'mut ' if ref.get('is_mutable') else ''}self"
    return f"{name}: {render_type(ty)}"


def render_signature(item):
    """`pub fn name<..>(..) -> .. where ..`, as rustdoc JSON has the function."""
    function = item["inner"]["function"]
    header = function.get("header", {})
    words = ["pub"]
    if header.get("is_const"):
        words.append("const")
    if header.get("is_async"):
        words.append("async")
    if header.get("is_unsafe"):
        words.append("unsafe")
    generics = function.get("generics", {})
    params = []
    for p in generics.get("params", []):
        kind = p["kind"]
        if "lifetime" in kind:
            outlives = kind["lifetime"].get("outlives") or []
            params.append(p["name"] + (f": {' + '.join(outlives)}" if outlives else ""))
        elif "type" in kind:
            if kind["type"].get("is_synthetic"):
                continue
            bounds = kind["type"].get("bounds") or []
            params.append(p["name"] + (f": {render_bounds(bounds)}" if bounds else ""))
        elif "const" in kind:
            params.append(f"const {p['name']}: {render_type(kind['const']['type'])}")
    sig = function["sig"]
    inputs = ", ".join(render_input(name, ty) for name, ty in sig.get("inputs", []))
    generic_list = f"<{', '.join(params)}>" if params else ""
    text = f"{' '.join(words)} fn {item['name']}{generic_list}({inputs})"
    if sig.get("output") is not None:
        text += f" -> {render_type(sig['output'])}"
    predicates = []
    for w in generics.get("where_predicates", []):
        if "bound_predicate" in w:
            b = w["bound_predicate"]
            predicates.append(f"{render_hrtb(b.get('generic_params'))}{render_type(b['type'])}: {render_bounds(b['bounds'])}")
        elif "lifetime_predicate" in w:
            b = w["lifetime_predicate"]
            predicates.append(f"{b['lifetime']}: {' + '.join(b.get('outlives', []))}")
        elif "eq_predicate" in w:
            b = w["eq_predicate"]
            predicates.append(f"{render_type(b['lhs'])} = {render_term(b['rhs'])}")
    if predicates:
        text += " where " + ", ".join(predicates)
    return text


def collapse(text):
    return re.sub(r"\s+", " ", text).strip()


def documented_signatures(text):
    """`[(line, owner path, signature)]` from the "Exact signatures" section's `text` blocks."""
    found = []
    in_section = False
    fence = None
    owner = None
    current = None
    for n, line in enumerate(text.split("\n"), 1):
        h = HEADING.match(line)
        if h and not fence:
            in_section = h.group(2).strip() == SIGNATURES
            continue
        if not in_section:
            continue
        stripped = line.strip()
        if fence:
            if stripped.startswith(fence):
                fence = None
                if current:
                    found.append(current)
                    current = None
                continue
            if not stripped:
                continue
            if line.startswith("        ") and current:
                current = (current[0], current[1], current[2] + " " + stripped)
            elif line.startswith("    "):
                if current:
                    found.append(current)
                current = (n, owner, stripped)
            else:
                if current:
                    found.append(current)
                    current = None
                owner = stripped
            continue
        m = re.match(r"^(`{3,})text\s*$", stripped)
        if m:
            fence = m.group(1)
            owner = None
    return found


def signature_findings(api, text):
    problems = []
    entries = documented_signatures(text)
    if not entries:
        return [f"{REFERENCE}: no `{SIGNATURES}` section with signatures"]
    for line, owner, documented in entries:
        place = f"{REFERENCE}:{line}"
        if owner is None:
            problems.append(f"{place}: a signature before any owner line")
            continue
        ids = api.resolve(owner)
        if len(ids) != 1:
            problems.append(f"{place}: `{owner}` names {'no' if not ids else 'more than one'} public type")
            continue
        m = re.search(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", documented)
        if not m:
            problems.append(f"{place}: no `fn name` in `{documented}`")
            continue
        functions = api.methods(ids[0]).get(m.group(1), [])
        if not functions:
            problems.append(f"{place}: stale signature: `{owner}` has no public method `{m.group(1)}`")
            continue
        actual = [render_signature(f) for f in functions]
        if collapse(documented) not in [collapse(a) for a in actual]:
            problems.append(f"{place}: `{owner}::{m.group(1)}` is\n    {actual[0]}\n  not\n    {documented}")
    return problems


def print_signatures(names):
    """`scripts/docs-check signature backroom::Fields::computed ..`: each method as the section writes it."""
    api = load_api(extract_rustdoc())
    for name in names:
        owner, _, method = name.rpartition("::")
        ids = api.resolve(owner)
        if len(ids) != 1:
            raise Failed(f"`{owner}` names {'no' if not ids else 'more than one'} public type")
        functions = api.methods(ids[0]).get(method, [])
        if not functions:
            raise Failed(f"`{owner}` has no public method `{method}`")
        print(api.label(ids[0]))
        for f in functions:
            print("    " + render_signature(f))


def reference():
    api = load_api(extract_rustdoc())
    families, excluded = load_families()
    text = (ROOT / REFERENCE).read_text()
    problems = reference_findings(api, text, families, excluded)
    signatures = documented_signatures(text)
    problems += signature_findings(api, text)
    table = tomllib.loads((ROOT / KEYWORDS).read_text())
    problems += keyword_findings(text, table)
    if problems:
        raise Failed("\n".join(problems))
    documented = sum(len(api.methods(api.resolve(n)[0])) - len(f.get("exclude", {})) for n, f in families.items())
    say(f"reference: {len(families)} families, {documented} methods documented by owner; "
        f"{len(excluded)} types excluded ({FAMILIES}); {len(signatures)} exact signatures; "
        f"{sum(len(table[a]['key']) for a in ('action', 'widget', 'input'))} attribute keys ({KEYWORDS})")


# ---------------------------------------------------------------------------------------------
# The self-test: each mutation breaks a scratch copy of the repository and the named check must
# fail with the named finding. The working tree is never touched.


class Copy:
    """A scratch copy of the repository's tracked and untracked files, at one path for the whole
    run (so cargo rebuilds only what a mutation changed), with every edit undone after its case."""

    def __init__(self, base):
        self.root = base / "repo"
        listed = run(["git", "ls-files", "-co", "--exclude-standard", "-z"], check=True).stdout
        for name in filter(None, listed.split("\0")):
            source = ROOT / name
            if source.is_file():
                target = self.root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(source, target)
        # What the web starter's journey needs and git ignores: the SPA build the crate embeds,
        # and the journey's Playwright.
        for name in ("crates/backroom/dist", "crates/backroom/dist-compressed"):
            if (ROOT / name).is_dir():
                shutil.copytree(ROOT / name, self.root / name, dirs_exist_ok=True)
        modules = ROOT / "scripts/starter-journey/node_modules"
        if modules.is_dir():
            (self.root / "scripts/starter-journey/node_modules").symlink_to(modules, target_is_directory=True)
        self.saved = {}

    def edit(self, name, old, new, count=1):
        path = self.root / name
        text = path.read_text()
        if text.count(old) != count:
            raise Failed(f"self-test: {name} has {text.count(old)} of {old!r}, expected {count}")
        self.saved.setdefault(name, text)
        path.write_text(text.replace(old, new))

    def append(self, name, text):
        path = self.root / name
        self.saved.setdefault(name, path.read_text() if path.exists() else None)
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "a") as f:
            f.write(text)

    def restore(self):
        for name, text in self.saved.items():
            path = self.root / name
            if text is None:
                path.unlink(missing_ok=True)
            else:
                path.write_text(text)
        self.saved = {}


def json_mutation(doc, change):
    import copy as copying

    mutated = copying.deepcopy(doc)
    change(mutated)
    return mutated


def find_type(doc, name):
    return next(k for k, v in doc["index"].items() if v.get("name") == name and next(iter(v["inner"])) in ("struct", "enum"))


def add_builder(doc, name, method_from, method_name):
    """A new public struct `name` at the crate root with one method copied from `method_from`
    (`Type::method`), renamed `method_name`."""
    import copy as copying

    index = doc["index"]
    owner, method = method_from.split("::")
    owner_id = find_type(doc, owner)
    impl_id = next(
        str(i) for i in index[owner_id]["inner"]["struct"]["impls"]
        if index[str(i)]["inner"]["impl"]["trait"] is None
        and any(index[str(m)]["name"] == method for m in index[str(i)]["inner"]["impl"]["items"] if str(m) in index)
    )
    function_id = next(str(m) for m in index[impl_id]["inner"]["impl"]["items"] if index.get(str(m), {}).get("name") == method)
    ids = iter(range(10_000_000, 10_000_010))
    type_id, new_impl, new_function = (str(next(ids)) for _ in range(3))
    index[type_id] = copying.deepcopy(index[owner_id])
    index[type_id].update(id=int(type_id), name=name, docs=None)
    index[type_id]["inner"]["struct"]["impls"] = [int(new_impl)]
    index[new_function] = copying.deepcopy(index[function_id])
    index[new_function].update(id=int(new_function), name=method_name)
    index[new_impl] = copying.deepcopy(index[impl_id])
    index[new_impl]["id"] = int(new_impl)
    index[new_impl]["inner"]["impl"]["items"] = [int(new_function)]
    index[new_impl]["inner"]["impl"]["for"] = {"resolved_path": {"path": name, "id": int(type_id), "args": None}}
    index[str(doc["root"])]["inner"]["module"]["items"].append(int(type_id))


def unexport(doc, name):
    """Drops every re-export of the type `name`."""
    target = int(find_type(doc, name))
    uses = {k for k, v in doc["index"].items() if "use" in v["inner"] and v["inner"]["use"].get("id") == target}
    for item in doc["index"].values():
        if "module" in item["inner"]:
            item["inner"]["module"]["items"] = [i for i in item["inner"]["module"]["items"] if str(i) not in uses]


GS = "crates/backroom/docs/getting-started.md"
# A compiled block with nothing but a context: as an exemption that tries the same context, it
# compiles, so the exemption is obsolete.
INPUTS_ENTRY = (
    '[[block]]\nat = "crates/backroom/docs/actions.md"\nheading = "Inputs as Parameters"\n'
    'first = "#[backroom::action(mutating, roles(\\"admin\\"), button = \\"Cancel\\", show(detail))]"\n'
    'context = "items"\n\n'
)
REF = "crates/backroom/docs/reference.md"
STARTER_DEPS = 'serde = { version = "1", features = ["derive"] }'


WIDGET_ATTRIBUTE = (
    '#[backroom::widget(roles("admin", "ops"),\n'
    '                   reads(Order::placed_on, Order::total_cents, Order::status),\n'
    '                   ranges(Days(14), Days(30), Mtd), poll = "60s", size(2, 2))]\n'
)
LISTS_OPTIONS_ENTRY = (
    '[[block]]\nat = "crates/backroom/docs/lists.md"\nheading = "What a list shows and how it is searched"\nfirst = "fn options(o: &mut Options<Self>) {"\n'
    'context = "resource"\nmodel = "Order"\n'
)
# A resource file that implements `ModelResource` for a demo model: as an exemption it compiles
# in its own crate root, where the impl isn't an orphan.
RESOURCES_ENTRY = (
    '[[block]]\nat = "crates/backroom/docs/resources-and-fields.md"\nheading = "Resources & Fields"\n'
    'first = "use backroom::prelude::*;"\ncontext = "file"\ntarget = "items_2"\n'
)


def line_of(name, text):
    """The 1-based line of `text`'s first occurrence in the repository file `name`."""
    return (ROOT / name).read_text().split(text, 1)[0].count("\n") + 1


def drop_method(doc, owner, method):
    """Removes `owner::method` from every inherent impl of `owner`."""
    index = doc["index"]
    for impl_id in index[find_type(doc, owner)]["inner"]["struct"]["impls"]:
        impl = index[str(impl_id)]["inner"]["impl"]
        impl["items"] = [i for i in impl["items"] if index.get(str(i), {}).get("name") != method]


def mutations():
    """`(number, what, step, edit(copy) or None, json change or None, families edit, expected)`."""
    readme_serde = STARTER_DEPS + "                 # the models' derives\n"
    gadget_family = '\n[family.Gadget]\nsection = "Gadget"\n'
    # The starter's exact laravel pin, from the workspace, and the loose requirement a careless
    # edit would leave (`=0.4.0` → `0.4`).
    pin = workspace_laravel_version()
    loose = ".".join(pin.lstrip("=").split(".")[:2])
    # The pair SECURITY.md supports.
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    laravel = pin.lstrip("=")
    return [
        ("1", "the starter's Cargo.toml loses serde", "starter",
         lambda c: (c.edit(GS, STARTER_DEPS + "\n", ""), c.edit("README.md", readme_serde, "")), None,
         [GS, "cannot find module or crate `serde`"]),
        ("2", "a block of the lists guide calls o.quick_filter(..)", "examples",
         lambda c: c.edit(f"{GUIDES}/lists.md", "    o.quick_filters((\"big\", Order::status, Order::placed_on));", "    o.quick_filter((\"big\", Order::status, Order::placed_on));"), None,
         ["lists.md:", "E0599", "quick_filter"]),
        ("3", "the reference drops quick_filters(..)", "reference",
         lambda c: c.edit(REF, "- `quick_filters((\"in_stock\", M::status))` — up to three filters (by name, or a field's own) kept one click away beside the list's search; `quick_filters(())` keeps none.\n", ""), None,
         ["undocumented `Options::quick_filters`"]),
        ("4", "the reference adds o.sparkle()", "reference",
         lambda c: c.edit(REF, "- `slug(\"orders\")`,", "- `o.sparkle()`, `slug(\"orders\")`,"), None,
         ["stale `Options::sparkle(..)`"]),
        ("5", "help(..) only under Filter, not View", "reference",
         lambda c: c.edit(REF, "`.sort(M::col, Direction)`, `.help(..)`, `.badge(tone)`", "`.sort(M::col, Direction)`, `.badge(tone)`"), None,
         ["undocumented `View::help`"]),
        ("6a", "the web starter discovers \"other_crate\"", "starter",
         lambda c: c.edit(GS, "        .discover(env!(\"CARGO_CRATE_NAME\")) // register", "        .discover(\"other_crate\") // register"), None,
         ["an admin's panel has no `articles` resource"]),
        ("6b", "the headless starter discovers \"other_crate\"", "starter",
         lambda c: c.edit(GS, "        .discover(env!(\"CARGO_CRATE_NAME\"))\n", "        .discover(\"other_crate\")\n"), None,
         ["a reporter's schema has no `articles` resource"]),
        ("7", "two new Rust blocks in actions.md, one in a list item", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md", "\n## Mutation\n\n```rust\nfn sparkle() {}\n```\n\n- an item\n\n  ```ignore\n  fn twinkle() {}\n  ```\n"), None,
         ["unclassified: crates/backroom/docs/actions.md", "sparkle", "twinkle"]),
        ("8", "a classified block is removed", "examples",
         lambda c: c.edit("crates/backroom/docs/actions.md", "```rust\npub fn price_list() -> ActionUpload {", "```text\npub fn price_list() -> ActionUpload {"), None,
         ["missing example", "pub fn price_list() -> ActionUpload {"]),
        ("9", "an illustrative entry that compiles", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", INPUTS_ENTRY, INPUTS_ENTRY.replace(
             'context = "items"', 'status = "illustrative"\nreason = "self-test"\ntry = "items"')), None,
         ["obsolete exemption", "Inputs as Parameters"]),
        ("10", "one character of the kernel guide's store example", "examples",
         lambda c: c.edit(f"{GUIDES}/kernel.md", "a row whose column is null is outside.", "a row whose column is null is outside"), None,
         ["differs from `examples/demo-app/src/admin/health.rs`"]),
        ("11", "the reference drops `revision`", "reference",
         lambda c: c.edit(REF, "- `revision = 2` — what the body means; bump it when the same request comes to do something else.\n", ""), None,
         ["undocumented `action` keyword `revision`"]),
        ("12", "keywords.toml drops `revision`, its handler stays", "examples",
         lambda c: c.edit("crates/backroom-macros/keywords.toml", '[[action.key]]\nkey = "revision"\nforms = ["revision = N"]\nexample = "revision = 2"\n\n', ""), None,
         ["`Revision` found for enum `ActionKey`"]),
        ("13", "a public builder type with no family (self -> Self)", "reference",
         None, lambda d: add_builder(d, "Gadget", "DisplayElement::grow", "polish"),
         ["new builder type `backroom::Gadget`"]),
        ("13a", "the same with &mut self -> &mut Self, then with a family", "reference",
         lambda c: (c.append("crates/backroom-docs/reference.toml", gadget_family), c.append(REF, "\n### `Gadget`\n\nNothing yet.\n")),
         lambda d: add_builder(d, "Gadget", "Options::label", "tweak"),
         ["undocumented `Gadget::tweak`"]),
        ("13b", "the &mut builder with no family", "reference",
         None, lambda d: add_builder(d, "Gadget", "Options::label", "tweak"),
         ["new builder type `backroom::Gadget`"]),
        ("14", "rustdoc JSON format 62", "reference",
         None, lambda d: d.update(format_version=62),
         ["format 62, expected 61", "rustup toolchain install"]),
        ("15", "the run writes under crates/backroom/docs", "all",
         None, None, ["written by the run"]),
        ("16", "one byte of docs/upgrade.md", "all",
         lambda c: c.edit("docs/upgrade.md", "# Upgrading backroom\n", "# Upgrading backroom!\n"), None,
         ["docs/upgrade.md and crates/backroom/docs/upgrade.md differ"]),
        ("16b", "SECURITY.md still supports the previous backroom", "all",
         lambda c: c.edit("SECURITY.md", f"| {version} | {laravel} | Yes |", f"| {version}-old | {laravel} | Yes |"), None,
         [f"SECURITY.md supports [('{version}-old', '{laravel}')]"]),
        ("17", "the headless starter loses .no_web()", "starter",
         lambda c: c.edit(GS, "        .no_web() // the Bearer API (/api/admin/v2) and MCP (/api/admin/mcp) only\n", ""), None,
         ["registers routes outside its API and MCP"]),
        ("18", "public-api.py prints one line differently", "test",
         lambda c: c.edit("scripts/public-api.py", 'f"{path} module docs=', 'f"{path} module doc='), None,
         ["FAIL public-api.py"]),
        ("19", f"the starter's laravel pin becomes \"{loose}\"", "starter",
         lambda c: c.edit(GS, f'laravel = {{ package = "laravel-rust", version = "{pin}" }}', f'laravel = {{ package = "laravel-rust", version = "{loose}" }}'), None,
         [f"must be `version = \"{pin}\"`"]),
        ("20", "a section writes `label` bare", "reference",
         lambda c: c.edit(REF, "- `slug(\"orders\")`, `label(\"Order\")`,", "- `slug(\"orders\")`, `label`,"), None,
         ["undocumented `Options::label`"]),
        ("21", "Duplicate is no longer re-exported", "reference",
         None, lambda d: unexport(d, "Duplicate"),
         ["unreachable type `Duplicate`", "Options::duplicate"]),
        ("22", "the families file names ListPage unqualified", "reference",
         lambda c: c.edit("crates/backroom-docs/reference.toml", '"backroom::ListPage" = "custom stores"', 'ListPage = "custom stores"'), None,
         ["`ListPage` is ambiguous"]),
        ("23", "a Markdown file packaged outside docs/ and skills/", "examples",
         lambda c: (c.append("crates/backroom/NOTES.md", "# Notes\n"),
                    c.edit("crates/backroom/Cargo.toml", 'include = ["src/**",', 'include = ["NOTES.md", "src/**",')), None,
         ["crates/backroom/NOTES.md: packaged, but the examples crate doesn't scan it"]),
        ("24", "a whole-file block loses a `use crate::models::…`", "examples",
         lambda c: c.edit(f"{GUIDES}/resources-and-fields.md", "use crate::models::{Order, OrderStatus};\n", ""), None,
         ["(Resources & Fields): error[E0433]: cannot find type `OrderStatus`"]),
        ("25", "an ```ignore fence with no entry", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md", "\n## Mutation\n\n```ignore\nfn ignored() {}\n```\n"), None,
         ["unclassified: crates/backroom/docs/actions.md"]),
        ("26", "the documented widget loses #[backroom::widget], its caller stays", "examples",
         lambda c: c.edit(f"{GUIDES}/widgets-and-metrics.md", WIDGET_ATTRIBUTE, ""), None,
         # The caller's line, in the copy the attribute's lines were taken out of.
         [f"{GUIDES}/widgets-and-metrics.md:{line_of(f'{GUIDES}/widgets-and-metrics.md', '        .widget(widgets::order_revenue)') - WIDGET_ATTRIBUTE.count(chr(10))} (Widgets and the dashboard)",
          "{order_revenue}` isn't a widget"]),
        ("27", "actions.md is edited, then the run writes it again", "all",
         lambda c: c.edit("crates/backroom/docs/actions.md", "## Inputs as Parameters", "## Inputs as parameters"), None,
         ["changed by the run"]),
        ("28", "the testing example loses `use my_app::models::User;`", "examples",
         lambda c: c.edit("crates/backroom/docs/api-and-testing.md", "use my_app::models::User;\n", ""), None,
         ["api-and-testing.md:", "cannot find type `User`"]),
        ("29", "Options::search leaves the API (a public function elsewhere shares the name)", "reference",
         None, lambda d: drop_method(d, "Options", "search"),
         ["stale `Options::search(..)`"]),
        ("30", "a block of the lists guide is classified `starter`", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", LISTS_OPTIONS_ENTRY, LISTS_OPTIONS_ENTRY.replace('context = "resource"\nmodel = "Order"', 'context = "starter"')), None,
         ["lists.md:", "`context = \"starter\"` is only for crates/backroom/docs/getting-started.md's starter files"]),
        ("31", "a resource file compiles as its exemption's `try`", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", RESOURCES_ENTRY, RESOURCES_ENTRY.replace('context = "file"\ntarget = "items_2"', 'status = "illustrative"\nreason = "self-test"\ntry = "file"')), None,
         ["resources-and-fields.md:", "obsolete exemption: it compiles as `file`"]),
        ("32", "an exemption tries `resource` with no model", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", INPUTS_ENTRY, INPUTS_ENTRY.replace('context = "items"', 'status = "illustrative"\nreason = "self-test"\ntry = "resource"')), None,
         ["a `resource` block needs a `model` in `try`"]),
        ("33", "an exemption tries `starter`", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", INPUTS_ENTRY, INPUTS_ENTRY.replace('context = "items"', 'status = "illustrative"\nreason = "self-test"\ntry = "starter"')), None,
         ["`try = \"starter\"` can't be tried"]),
        ("34", "a fixture stub named like the documented widget", "examples",
         lambda c: c.edit("crates/backroom-docs/src/fixture.rs", "pub mod widgets {\n", "pub mod widgets {\n    pub fn order_revenue() {}\n"), None,
         ["fixture stub `widgets::order_revenue` would hide crates/backroom/docs/widgets-and-metrics.md:"]),
        ("35", "a guide line drops `.await?` (an unused future)", "examples",
         lambda c: c.edit("crates/backroom/docs/actions.md", "        progress.checkpoint().await?; // stops on cancel, timeout, a revoked token, or lost ownership", "        progress.checkpoint(); // stops on cancel, timeout, a revoked token, or lost ownership"), None,
         ["crates/backroom/docs/actions.md:", "that must be used"]),
        ("36", "Rust fences in a quote, after a list marker, and as `no_run,rust` / `Rust`", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md",
                            "\n## Mutation\n\n> ```rust\n> fn quoted() {}\n> ```\n\n- ```Rust\n  fn listed() {}\n  ```\n\n```no_run,rust\nfn attributed() {}\n```\n"), None,
         ["first line \"fn quoted() {}\"", "first line \"fn listed() {}\"", "first line \"fn attributed() {}\""]),
        ("37", "a fence left open at the end of a guide", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md", "\n## Mutation\n\n```rust\nfn open() {}\n"), None,
         ["crates/backroom/docs/actions.md:", "(Mutation): the fence opened here (`rust`) is never closed"]),
        ("38", "the guide's token command mints another role", "starter",
         lambda c: c.edit(GS, "backroom:token service:reporter --kind service --role reporter", "backroom:token service:reporter --kind service --role auditor"), None,
         ["a reporter's schema has no `articles` resource"]),
        ("39", "`imports` on a whole-file block", "examples",
         lambda c: c.edit("crates/backroom-docs/blocks.toml", RESOURCES_ENTRY, RESOURCES_ENTRY.replace('target = "items_2"', 'target = "items_2"\nimports = "crate::models::Placement"')), None,
         ["a `file` block gets nothing injected, `imports` included"]),
        ("40", "a starter file no `mod` reaches", "starter",
         lambda c: (c.edit(GS, "\n## 5. Sign in\n", "\n```rust\n// src/unused.rs\ncompile_error!(\"must compile\");\n```\n\n## 5. Sign in\n"),
                    c.append("crates/backroom-docs/blocks.toml", '\n[[block]]\nat = "crates/backroom/docs/getting-started.md"\nheading = "What the provider adds"\nfirst = "// src/unused.rs"\ncontext = "starter"\n')), None,
         ["`src/unused.rs` is written into the web starter but never built: no `mod unused;`"]),
        ("41", "a Rust fence after `>` and a tab", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md", "\n## Mutation\n\n>\t```rust\n>\tcompile_error!(\"after a tab\");\n>\t```\n"), None,
         ["unclassified: crates/backroom/docs/actions.md:", "(first line \"compile_error!(\\\"after a tab\\\");\")"]),
        ("42", "Rust fences in quotes in consecutive list items, and in a list in a quote", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md",
                            "\n## Mutation\n\n- > ```rust\n  > fn first() {}\n  > ```\n- > ```rust\n  > compile_error!(\"second\");\n  > ```\n\n> - ```rust\n>   fn list_in_quote() {}\n>   ```\n"), None,
         ["(first line \"fn first() {}\")", "(first line \"compile_error!(\\\"second\\\");\")", "(first line \"fn list_in_quote() {}\")"]),
        ("43", "indented code holding fence text is no block (must pass)", "examples",
         lambda c: c.append("crates/backroom/docs/actions.md", "\n## Mutation\n\n     indented code\n     ```rust\n     compile_error!(\"not a block\");\n     ```\n"), None,
         []),
        ("44", "a chain leaves `field(..)` for `Clause` and calls what it lacks", "reference",
         lambda c: c.edit(REF, "`field(M::col).eq(v)`", "`field(M::col).eq(v).sparkle()`"), None,
         ["(`FieldFilter` (`field(M::col)`)): stale `Clause::sparkle(..)`"]),
        ("45", "a full path to an excluded type, and a crate path to no type", "reference",
         lambda c: c.edit(REF, "## Common gotchas\n", "## Common gotchas\n\n- `backroom::ListPage::sparkle()`, `backroom::Nope::new()`.\n"), None,
         ["stale `ListPage::sparkle(..)`", "`backroom::Nope` names no public type"]),
        ("46", "an exact signature takes `&mut self` where the crate takes `self`", "reference",
         lambda c: c.edit(REF, "    pub const fn columns(self, columns: u8) -> Self\n", "    pub const fn columns(&mut self, columns: u8) -> &mut Self\n"), None,
         ["`backroom::layout::DashboardBuilder::columns` is", "pub const fn columns(self, columns: u8) -> Self"]),
        ("47", "an exact signature of a method the crate lacks", "reference",
         lambda c: c.edit(REF, "    pub fn message(message: impl Into<String>) -> Self\n", "    pub fn message(message: impl Into<String>) -> Self\n    pub fn internal(message: impl Into<String>) -> Self\n"), None,
         ["stale signature: `backroom::ActionResponse` has no public method `internal`"]),
        ("48", "the starter's login page loses #[laravel::auth::page(login)]", "starter",
         lambda c: c.edit(GS, "#[laravel::auth::page(login)]\npub async fn show_login", "pub async fn show_login"), None,
         ["at a guest's /admin, the page ended at /admin (401), not at /login"]),
        ("49", "the starter registers no sign-in routes", "starter",
         lambda c: c.edit(GS, "            routing.web(http::web); // sign in and out (step 5)\n", ""), None,
         ["`serve` exited", "is marked `#[laravel::auth::page(login)]`", "but no route uses it"]),
        ("50", "the first-admin command creates no user", "starter",
         lambda c: c.edit(GS, '    create!(User {\n        name: &name,\n        email: &email,\n        password: &password,\n        role: "admin",\n    })\n    .await?;\n', "    let _ = &name;\n"), None,
         ["signing in as you@example.com ended at /login, not in the panel"]),
        ("51", "the caller exports DATABASE_URL and DB_* naming a sentinel database (must pass, sentinel untouched)", "starter",
         None, None, []),
        ("52", "the first-admin command loses its APP_ENV=local guard", "starter",
         lambda c: c.edit(GS, '    if !laravel::config().app.env.is_local() {\n        console.error("admin:create runs only with APP_ENV=local.");\n        return Ok(1);\n    }\n', ""), None,
         ["`admin:create` ran with APP_ENV=production"]),
        ("53", "the first-admin command stops checking the email's form", "starter",
         lambda c: c.edit(GS, "#[validate(required, email, unique(User::email))]", "#[validate(required, unique(User::email))]"), None,
         ["`admin:create` ran for a malformed email"]),
        ("57", "the skill's support role loses Ops::ACTIONS", "starter",
         lambda c: c.edit(SKILL, "Ops::READ | Ops::UPDATE | Ops::ACTIONS)", "Ops::READ | Ops::UPDATE)"), None,
         ["the sample tests failed on their first run", "support_closes_tickets_and_deletes_none"]),
        ("58", "the sample tests run on the app's own database", "starter",
         lambda c: c.edit(TESTING, "        .refresh_database()\n", ""), None,
         ["the sample tests failed"]),
        ("55", "the deployment guide's schedule loses `backroom:prune`", "starter",
         lambda c: c.edit(DEPLOYMENT, '    schedule.command("backroom:prune").daily_at("03:30").on_one_runner();\n', ""), None,
         ["`schedule:list` doesn't list `app backroom:prune`"]),
        ("56", "the deployment guide's schedule becomes an unregistered #[schedule::tasks] function", "starter",
         lambda c: (c.edit(DEPLOYMENT, "pub fn tasks(schedule: &mut Schedule, _: &Config) {", "#[laravel::schedule::tasks]\nfn schedule(schedule: &mut Schedule) {"),
                    c.edit(DEPLOYMENT, "use laravel::schedule::Schedule;\n", "use laravel::schedule::Schedule;\n\npub fn tasks(_: &mut Schedule, _: &Config) {}\n")), None,
         ["`schedule:list` doesn't list `app backroom:prune`"]),
        ("54", "the existing-app steps migrate before registering the panel", "starter",
         lambda c: (c.edit(GS, "1. Add the dependencies from [step 1](#1-dependencies).\n", "1. Add the dependencies from [step 1](#1-dependencies) and run `cargo run -- migrate --force`.\n"),
                    c.edit(GS, "5. Run `cargo run -- migrate`. backroom's tables", "5. backroom's tables")), None,
         ["step 1 runs `migrate` before step 3 registers the panel"]),
        ("59", "a guide links a heading that isn't there", "links",
         lambda c: c.append(f"{GUIDES}/forms.md", "\n[x](lists.md#no-such-heading)\n"), None,
         ["`lists.md#no-such-heading` leads to no heading of crates/backroom/docs/lists.md"]),
        ("60", "a guide links a file that isn't there", "links",
         lambda c: c.append(f"{GUIDES}/forms.md", "\n[x](missing.md)\n"), None,
         ["`missing.md` leads to no file"]),
        ("61", "a full link to this repository names a heading that isn't there", "links",
         lambda c: c.append("SECURITY.md", "\n[x](https://github.com/tevkert/backroom#no-such-heading)\n"), None,
         ["leads to no heading of README.md"]),
        ("62", "a packaged guide links out of the package by a relative path", "links",
         lambda c: c.append(f"{GUIDES}/forms.md", "\n[x](../../../SECURITY.md)\n"), None,
         ["leaves the packaged guides"]),
        ("63", "a renamed heading breaks a link to it", "links",
         lambda c: c.edit(f"{GUIDES}/authorization.md", "\n## Security model\n", "\n## The security model\n"), None,
         ["README.md:", "#security-model"]),
        ("64", "the index loses a guide", "links",
         lambda c: c.edit(f"{GUIDES}/index.md", "](forms.md)", "](lists.md)"), None,
         ["index.md: doesn't name the guide forms.md"]),
        ("65", "links inside code and to other sites", "links",
         lambda c: c.append(f"{GUIDES}/forms.md", "\n`[x](missing.md)` and [y](https://example.com/missing.md)\n\n```text\n[z](missing.md)\n```\n"), None, []),
    ]


# The self-test's halves, one per CI job: `reference` needs the pinned toolchain's rustdoc JSON,
# `docs` (everything else) only stable.
SELF_TEST_JOBS = {"reference": ("reference", "test"), "docs": ("examples", "starter", "links", "all")}


def selected(step, check):
    if step == "all":
        return True
    return check in SELF_TEST_JOBS.get(step, (step,))


def self_test(step):
    if step != "all" and step not in SELF_TEST_JOBS and step not in ("examples", "starter", "links"):
        raise Failed(f"self-test: no cases for `{step}` (all, reference, docs, examples, starter or links)")
    base = SCRATCH / f"self-test-{os.getpid()}"
    shutil.rmtree(base, ignore_errors=True)
    base.mkdir(parents=True)
    say(f"self-test: copying the repository to {base / 'repo'}")
    copy = Copy(base)
    rustdoc = None  # extracted on the first case that reads it
    cases = [m for m in mutations() if selected(step, m[2])]
    only = os.environ.get("BACKROOM_DOCS_SELF_TEST_CASES")
    if only:
        cases = [m for m in cases if m[0] in only.split(",")]
    rows, failed = [], []
    try:
        for number, what, check, edit, change, expected in cases:
            env = {"BACKROOM_DOCS_TARGET": str(TARGET), "BACKROOM_SCRATCH": str(base / "scratch")}
            if check == "reference":
                if rustdoc is None:
                    rustdoc = json.loads(extract_rustdoc().read_text())
                json_path = base / "rustdoc.json"
                json_path.write_text(json.dumps(json_mutation(rustdoc, change) if change else rustdoc))
                env["BACKROOM_DOCS_RUSTDOC_JSON"] = str(json_path)
            if edit:
                try:
                    edit(copy)
                except Failed as e:
                    # The mutation no longer applies to the files it edits: a broken case, not a
                    # caught one. The next cases still run.
                    rows.append((number, what, check, "MUTATION DOESN'T APPLY", ""))
                    failed.append(f"self-test {number} ({what}): {e}")
                    copy.restore()
                    continue
            # Case 51 exports a database the starter must never open: laravel would prefer it to the
            # starter's `.env`, and SQLite's `mode=rwc` creates the file on first use.
            sentinel = base / "sentinel.sqlite"
            sentinel.unlink(missing_ok=True)
            if number == "51":
                env.update(DATABASE_URL=f"sqlite://{sentinel}?mode=rwc", DB_CONNECTION="sqlite", DB_DATABASE=str(sentinel))
            if number in ("15", "27"):
                env["BACKROOM_DOCS_SELF_TEST_WRITE"] = str(copy.root / ("crates/backroom/docs/mutation.md" if number == "15" else "crates/backroom/docs/actions.md"))
            if check == "all":
                env["BACKROOM_DOCS_ONLY"] = "examples"
            if check == "test":
                cmd = [sys.executable, "-I", str(copy.root / "scripts/test-docs-check.py")]
            else:
                cmd = [sys.executable, "-I", str(copy.root / "scripts/docs_check.py"), check]
            say(f"self-test {number}: {what} ({check})")
            proc = run(cmd, cwd=copy.root, env=env)
            output = proc.stdout + proc.stderr
            missing = [e for e in expected if e not in output]
            # A case with no expected finding is one the check must pass (text that isn't a block).
            ok = proc.returncode == 0 if not expected else proc.returncode != 0 and not missing
            if number == "51" and sentinel.exists():
                ok, output = False, f"the starter opened the exported database {sentinel}\n{output}"
            # The line that carries the expected finding, so the log shows what each case produced.
            evidence = next((l.strip() for l in output.splitlines() if expected and expected[0] in l), "")
            verdict = ("passes as expected" if not expected else "fails as expected") if ok else ("FAILS" if not expected else "NOT CAUGHT")
            rows.append((number, what, check, verdict, evidence))
            if not ok:
                failed.append(f"self-test {number} ({what}): exit {proc.returncode}, missing {missing}:\n{output[-3000:]}")
            copy.restore()
            if number == "15":
                (copy.root / "crates/backroom/docs/mutation.md").unlink(missing_ok=True)
    finally:
        width = max(len(r[1]) for r in rows) if rows else 0
        for number, what, check, result, evidence in rows:
            say(f"  {number:>4}  {what:<{width}}  {check:<9}  {result}")
            if evidence:
                say(f"        {evidence[:160]}")
        if not failed:
            shutil.rmtree(base, ignore_errors=True)
    if failed:
        raise Failed("\n\n".join(failed) + f"\n(the copy is left at {base / 'repo'})")
    say(f"self-test: {len(rows)} mutations, each caught")


def main(argv):
    step = argv[1] if len(argv) > 1 else "all"
    if step == "self-test":
        try:
            self_test(argv[2] if len(argv) > 2 else "all")
        except Failed as e:
            print(f"docs-check --self-test: FAILED\n{e}", file=sys.stderr)
            return 1
        return 0
    steps = {"examples": [examples], "starter": [starter], "reference": [reference], "links": [links]}
    try:
        if step == "all":
            before = crate_snapshot()
            hook = os.environ.get("BACKROOM_DOCS_SELF_TEST_WRITE")
            failures = []
            manifest = None
            # `all` with only some of its steps (its own checks still run): CI's `docs` job leaves
            # the reference to `docs-reference`, and the self-test runs one step at a time.
            only = set(filter(None, os.environ.get("BACKROOM_DOCS_ONLY", "").split(",")))
            unknown = only - {"examples", "starter", "reference"}
            if unknown:
                raise Failed(f"BACKROOM_DOCS_ONLY names no step of `all`: {', '.join(sorted(unknown))} (examples, starter, reference)")
            try:
                manifest = examples()
            except Failed as e:
                failures.append(f"examples:\n{e}")
            for name, fn in (("starter", starter), ("reference", reference)):
                if only and name not in only:
                    continue
                try:
                    fn(manifest) if name == "starter" and manifest else fn()
                except Failed as e:
                    failures.append(f"{name}:\n{e}")
            if hook:  # the self-test's stand-in for a harness that writes into the crate
                Path(hook).write_text((Path(hook).read_text() if Path(hook).exists() else "") + "\n")
            try:
                check_guide_copies()
            except Failed as e:
                failures.append(f"guides:\n{e}")
            try:
                links()
            except Failed as e:
                failures.append(f"links:\n{e}")
            try:
                compare_snapshots(before, crate_snapshot())
            except Failed as e:
                failures.append(f"crate:\n{e}")
            if failures:
                raise Failed("\n\n".join(failures))
        elif step in steps:
            for fn in steps[step]:
                fn()
        elif step == "guides":
            check_guide_copies()
        elif step == "signature":
            print_signatures(argv[2:])
            return 0
        else:
            print(__doc__, file=sys.stderr)
            return 2
    except Failed as e:
        print(f"docs-check {step}: FAILED\n{e}", file=sys.stderr)
        return 1
    say(f"docs-check {step}: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
