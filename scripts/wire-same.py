#!/usr/bin/env python3
"""Checks that two wire contract bundles describe the same replies: equal after sorting every
object's keys and every `required` array, so a change that only moved a property (a DTO whose
fields now follow the reply's key order) or reordered `required` passes.

    python3 scripts/wire-same.py OLD NEW            # the bundles, as JSON files
    python3 scripts/wire-same.py --text OLD NEW     # also ignore `title` and `description`
    python3 scripts/wire-same.py --ts OLD NEW       # also compare the TypeScript each generates

OLD is usually the checked-in bundle at the commit before (`git show REV:ui/src/api/contract.schema.json`),
NEW the regenerated one. `--ts` runs `ui/scripts/contract.mjs --print` on both canonical bundles,
so the generated types are compared with the same property order on both sides.

Prints `same`, or the first difference (a JSON pointer and both values) and exits 1.
"""
import json
import os
import subprocess
import sys
import tempfile

TEXT = ("title", "description")


def canonical(node, drop):
    """`node` with sorted keys and `required` arrays, without the annotations named in `drop`."""
    if isinstance(node, dict):
        out = {}
        for key in sorted(node):
            # A property named `title` or `description` stays: only the annotations are text.
            if key in drop and isinstance(node[key], str):
                continue
            value = canonical(node[key], drop)
            if key == "required" and isinstance(value, list):
                value = sorted(value)
            out[key] = value
        return out
    if isinstance(node, list):
        return [canonical(item, drop) for item in node]
    return node


def first_difference(a, b, path=""):
    if type(a) is not type(b):
        return path or "/", a, b
    if isinstance(a, dict):
        for key in sorted(set(a) | set(b)):
            here = f"{path}/{key.replace('~', '~0').replace('/', '~1')}"
            if key not in a or key not in b:
                return here, a.get(key, "(absent)"), b.get(key, "(absent)")
            found = first_difference(a[key], b[key], here)
            if found:
                return found
        return None
    if isinstance(a, list):
        if len(a) != len(b):
            return path or "/", f"{len(a)} items", f"{len(b)} items"
        for index, (x, y) in enumerate(zip(a, b)):
            found = first_difference(x, y, f"{path}/{index}")
            if found:
                return found
        return None
    return None if a == b else (path or "/", a, b)


def typescript(bundle):
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "ui")
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as file:
        json.dump(bundle, file)
        path = file.name
    try:
        return subprocess.run(
            ["node", "scripts/contract.mjs", "--print", "--bundle", path],
            cwd=root,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    finally:
        os.unlink(path)


def main():
    args = [arg for arg in sys.argv[1:] if not arg.startswith("--")]
    flags = {arg for arg in sys.argv[1:] if arg.startswith("--")}
    unknown = flags - {"--text", "--ts"}
    if len(args) != 2 or unknown:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    bundles = [json.load(open(path)) for path in args]
    old, new = (canonical(bundle, TEXT if "--text" in flags else ()) for bundle in bundles)
    found = first_difference(old, new)
    if found:
        where, a, b = found
        print(f"differ at {where}:\n  old: {json.dumps(a)[:400]}\n  new: {json.dumps(b)[:400]}")
        sys.exit(1)
    # Titles name the generated types, so the TypeScript keeps them; with --text, descriptions
    # (its doc comments) still go.
    ts = [canonical(bundle, ("description",) if "--text" in flags else ()) for bundle in bundles]
    if "--ts" in flags and typescript(ts[0]) != typescript(ts[1]):
        print("the bundles are equal but generate different TypeScript")
        sys.exit(1)
    print("same")


if __name__ == "__main__":
    main()
