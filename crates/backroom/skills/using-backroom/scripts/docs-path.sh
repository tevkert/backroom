#!/usr/bin/env bash
# Print the absolute path to the resolved `backroom` crate's version-matched `docs/` directory.
# Requires: bash, cargo, python3 (or run `cargo run -- backroom:skills --docs-path` when the app builds).
set -euo pipefail

python3 - <<'PY'
import json, os, subprocess, sys

def has_lockfile(start):
    cur = os.path.realpath(start)
    while True:
        if os.path.isfile(os.path.join(cur, "Cargo.lock")):
            return True
        parent = os.path.dirname(cur)
        if parent == cur:
            return False
        cur = parent

cmd = ["cargo", "metadata", "--format-version", "1", "--locked"]
proc = subprocess.run(cmd, capture_output=True, text=True)
if proc.returncode != 0:
    if not has_lockfile(os.getcwd()):
        proc = subprocess.run(["cargo", "metadata", "--format-version", "1"], capture_output=True, text=True)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr or "cargo metadata failed\n")
        sys.exit(proc.returncode)

meta = json.loads(proc.stdout)
packages = {p["id"]: p for p in meta.get("packages", [])}
resolve = meta.get("resolve") or {}
nodes = {n["id"]: n for n in resolve.get("nodes", [])}

def find_backroom_from(start_id):
    seen = set()
    queue = [start_id]
    while queue:
        nid = queue.pop(0)
        if nid in seen:
            continue
        seen.add(nid)
        pkg = packages.get(nid)
        if pkg and pkg.get("name") == "backroom":
            return pkg
        node = nodes.get(nid)
        if node:
            for dep in node.get("deps", []):
                queue.append(dep["pkg"])
            for dep_id in node.get("dependencies", []):
                queue.append(dep_id)
    return None

# Prefer the root package or the workspace member matching cwd; traverse each member independently
# so a sibling member's dependency cannot shadow the current member's transitive `backroom`.
cwd = os.path.realpath(os.getcwd())
ordered_roots = []
root_id = resolve.get("root")
if root_id and root_id in nodes:
    ordered_roots.append(root_id)
else:
    others = []
    for mid in meta.get("workspace_members", []):
        pkg = packages.get(mid)
        if pkg and os.path.realpath(os.path.dirname(pkg["manifest_path"])) == cwd:
            ordered_roots.insert(0, mid)
        else:
            others.append(mid)
    ordered_roots.extend(others)

resolved_backroom = None
for start in ordered_roots:
    resolved_backroom = find_backroom_from(start)
    if resolved_backroom is not None:
        break

if resolved_backroom is None:
    for pkg in packages.values():
        if pkg.get("name") == "backroom":
            resolved_backroom = pkg
            break

if resolved_backroom is None:
    sys.stderr.write("backroom package not found in cargo metadata\n")
    sys.exit(1)

docs = os.path.join(os.path.dirname(resolved_backroom["manifest_path"]), "docs")
if not os.path.isdir(docs):
    sys.stderr.write(f"backroom docs directory not found at {docs}\n")
    sys.exit(1)

print(docs)
PY
