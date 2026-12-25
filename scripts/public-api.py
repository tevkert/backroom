#!/usr/bin/env python3
"""Flatten a rustdoc JSON crate into one line per public item, independent of where the item is
defined: its public path, kind, and a digest of its docs and signature (spans, item ids and links
dropped; nested fields, variants, methods and trait impls inlined by content, fields and variants
in their declared order), plus a digest of the crate's own docs.

    CARGO_TARGET_DIR=target/rustdoc-json RUSTC_BOOTSTRAP=1 cargo rustdoc -p backroom \
        --all-features -- -Zunstable-options --output-format json --document-hidden-items
    python3 scripts/public-api.py target/rustdoc-json/doc/backroom.json > api.txt

The separate target directory keeps the nightly-flagged build (`RUSTC_BOOTSTRAP=1`) out of the
shared one, where its artifacts broke a later `cargo nextest` build.

Two runs on the same public API print identical text, wherever the items live internally. Diff
the output of two commits to see what a change adds, removes or alters in the public API.

`scripts/docs_check.py` imports it (`load`, `Walk`) to find every type a public path reaches.
"""
import hashlib
import json
import re
import sys

# The rustdoc JSON layout this script reads; a newer toolchain may change it.
FORMAT_VERSION = 61

DROP = {"span", "links", "id", "crate_id"}
SPAN = re.compile(r"span: \S+:\d+:\d+: \d+:\d+ \(#\d+\)")


class FormatMismatch(Exception):
    """The JSON comes from a toolchain whose layout this script doesn't read."""

    def __init__(self, found):
        super().__init__(f"rustdoc JSON format {found}, expected {FORMAT_VERSION}")
        self.found = found


def load(path):
    """The rustdoc JSON crate at `path`; raises `FormatMismatch` for another layout."""
    with open(path) as f:
        doc = json.load(f)
    if doc.get("format_version") != FORMAT_VERSION:
        raise FormatMismatch(doc.get("format_version"))
    return doc


class Walk:
    """Every public path of the crate: `lines` (one per item, as printed) and `paths` (each
    reachable item id with the public paths that reach it). `describe=False` skips the digests
    and leaves `lines` empty."""

    def __init__(self, doc, describe=True):
        self.describe = describe
        self.index = doc["index"]
        self.seen_items = {}
        self.lines = []
        self.paths = {}
        root = self.index[str(doc["root"])]
        self.lines.append(f"{root['name']} crate docs={digest(root.get('docs'))}")
        self.walk(str(doc["root"]), root["name"], frozenset())

    def canon(self, value):
        """`value` with spans, ids and links dropped; lists of item ids are replaced by the items."""
        if isinstance(value, dict):
            out = {}
            for key, inner in value.items():
                if key in DROP:
                    continue
                if key == "impls" and isinstance(inner, list):
                    out[key] = self.impls_canon(inner)
                    continue
                if key == "tuple" and isinstance(inner, list) and all(i is None or isinstance(i, int) for i in inner):
                    # A tuple struct's or variant's fields are item ids (None when stripped).
                    out[key] = [None if i is None else json.dumps(self.item_canon(str(i)), sort_keys=True) for i in inner]
                    continue
                if key in ("fields", "variants") and isinstance(inner, list):
                    # Declared order is part of the API (positional construction, `repr`, derives).
                    out[key] = [json.dumps(self.item_canon(str(i)), sort_keys=True) for i in inner if self.shown(str(i))]
                    continue
                if key in ("items", "implementations") and isinstance(inner, list):
                    out[key] = sorted(json.dumps(self.item_canon(str(i)), sort_keys=True) for i in inner if self.shown(str(i)))
                    continue
                out[key] = self.canon(inner)
            return out
        if isinstance(value, list):
            return [self.canon(v) for v in value]
        if isinstance(value, str):
            # An attribute's text can embed a source span (a `cfg_attr` trace names file:line), which
            # moves with any edit above the item.
            return SPAN.sub("span", value)
        return value

    def shown(self, item_id):
        """Whether rustdoc lists `item_id` as part of the public API (not `pub(crate)` or narrower)."""
        if item_id not in self.index:
            return False
        visibility = self.index[item_id].get("visibility")
        return visibility in ("public", "default")

    def impls_canon(self, impl_ids):
        """A type's impls: every inherent impl block merged into one set of items (an `impl` block
        split across files is still one API), and each trait impl on its own."""
        inherent = []
        traits = []
        for impl_id in impl_ids:
            impl_id = str(impl_id)
            if impl_id not in self.index:
                continue
            impl = self.index[impl_id]["inner"].get("impl", {})
            if impl.get("trait") is None and not impl.get("blanket_impl"):
                inherent.extend(
                    json.dumps([self.canon(impl.get("generics")), self.item_canon(str(i))], sort_keys=True)
                    for i in impl.get("items", [])
                    if self.shown(str(i))
                )
            else:
                traits.append(json.dumps(self.item_canon(impl_id), sort_keys=True))
        return {"inherent": sorted(inherent), "traits": sorted(traits)}

    def item_canon(self, item_id):
        """One item (a field, variant, method, impl, ...) as stable data."""
        if item_id in self.seen_items:
            return self.seen_items[item_id]
        self.seen_items[item_id] = {"cycle": self.index[item_id].get("name")}
        item = self.index[item_id]
        result = {
            "name": item.get("name"),
            "visibility": item.get("visibility") if isinstance(item.get("visibility"), str) else "restricted",
            "docs": item.get("docs"),
            "attrs": self.canon(item.get("attrs")),
            "deprecation": item.get("deprecation"),
            "inner": self.canon(item["inner"]),
        }
        self.seen_items[item_id] = result
        return result

    def walk(self, module_id, prefix, visited):
        """The public items of a module, under `prefix` (a glob re-export walks its module under
        the re-exporting module's path)."""
        if module_id in visited:
            return
        visited = visited | {module_id}
        module = self.index[module_id]["inner"]["module"]
        for child_id in module["items"]:
            child_id = str(child_id)
            if child_id not in self.index:
                continue
            child = self.index[child_id]
            if child.get("visibility") != "public":
                continue
            kind = next(iter(child["inner"]))
            if kind == "use":
                use = child["inner"]["use"]
                target = str(use["id"]) if use.get("id") is not None else None
                if use["is_glob"]:
                    if target in self.index and "module" in self.index[target]["inner"]:
                        # Expand the glob: the target module's public items appear here.
                        self.walk(target, prefix, visited)
                    else:
                        self.lines.append(f"{prefix}::* glob-extern {use['source']}")
                    continue
                if target in self.index:
                    self.emit(target, f"{prefix}::{use['name']}", visited)
                else:
                    self.lines.append(f"{prefix}::{use['name']} reexport-extern {use['source']}")
                continue
            self.emit(child_id, f"{prefix}::{child['name']}", visited)

    def emit(self, item_id, path, visited):
        item = self.index[item_id]
        kind = next(iter(item["inner"]))
        self.paths.setdefault(item_id, set()).add(path)
        if kind == "module":
            if self.describe:
                self.lines.append(f"{path} module docs={digest(item.get('docs'))}")
            self.walk(item_id, path, visited)
            return
        if not self.describe:
            return
        body = json.dumps(self.item_canon(item_id), sort_keys=True)
        self.lines.append(f"{path} {kind} {digest(body)}")


def digest(text):
    return hashlib.sha256(json.dumps(text, sort_keys=True).encode()).hexdigest()[:16]


def main(path):
    try:
        doc = load(path)
    except FormatMismatch as e:
        sys.exit(f"{e}: check the script")
    print("\n".join(sorted(set(Walk(doc).lines))))


if __name__ == "__main__":
    main(sys.argv[1])
