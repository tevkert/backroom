#!/usr/bin/env python3
"""The JSON and text diffs behind `scripts/compat`, one line per finding:

    python3 scripts/compat.py responses <baseline contract.schema.json> <candidate's>
    python3 scripts/compat.py api <baseline public-api.txt> <candidate's>

Each line starts with `BREAK`, `review` or `info`, then what it is about. `scripts/compat` counts
the `BREAK` lines.

Responses: what a reader of a reply could rely on and no longer can is a break: a property removed
or no longer required, a type set that gained a member or lost its type, a `$ref` that changed, a
union that gained a member (a member that changed is compared with its counterpart), an enumeration that gained a value or no longer limits it, an object
that takes more keys or an array that takes more items than before, a `format` or `pattern` that
changed or went away, a route or a status gone, or a status that may now answer another reply.
Additions and narrowings are info. A value that takes anything (no type, no reference, no
enumeration) is skipped: readers can't rely on its shape at either side.

API (the `scripts/public-api.py` item list): a removed item is a break, an item whose digest changed
is `review` (the digest covers docs and inlined items, so the change may be compatible), an added
item is info.
"""
import json
import sys


# Where findings go: printed, or collected while `trial` weighs a pairing.
_collected = None


def out(kind, text):
    if _collected is not None:
        _collected.append((kind, text))
    else:
        print(f"{kind:<6} {text}")


def trial(path, old, new):
    """What `compare` would report, without reporting it."""
    global _collected
    saved, _collected = _collected, []
    try:
        compare(path, old, new)
        return _collected
    finally:
        _collected = saved


SHAPE_KEYS = ("type", "$ref", "anyOf", "oneOf", "allOf", "enum", "const", "properties", "items")


def is_open(schema):
    """A value that takes anything: nothing in it constrains its shape."""
    return not isinstance(schema, dict) or not any(key in schema for key in SHAPE_KEYS)


def variants(schema):
    """The values of an enumeration (`enum`, `const`, or a union of them), else None."""
    if not isinstance(schema, dict):
        return None
    if "enum" in schema:
        return {json.dumps(value, sort_keys=True) for value in schema["enum"]}
    if "const" in schema:
        return {json.dumps(schema["const"], sort_keys=True)}
    for key in ("oneOf", "anyOf"):
        if key in schema:
            found = set()
            for member in schema[key]:
                inner = variants(member)
                if inner is None:
                    return None
                found |= inner
            return found
    return None


def types(schema):
    kind = schema.get("type")
    if kind is None:
        return set()
    return set(kind) if isinstance(kind, list) else {kind}


def canon(value):
    return json.dumps(value, sort_keys=True)


def shape_of(member):
    """A union member without its prose, for comparison."""
    if isinstance(member, dict):
        return {key: shape_of(value) for key, value in member.items() if key != "description"}
    if isinstance(member, list):
        return [shape_of(value) for value in member]
    return member


def compare(path, old, new):
    if is_open(old):
        return
    if is_open(new):
        out("BREAK", f"{path}: now takes any value")
        return
    old_variants, new_variants = variants(old), variants(new)
    if old_variants is not None and new_variants is not None:
        for value in sorted(new_variants - old_variants):
            out("BREAK", f"{path}: a new variant {value}")
        for value in sorted(old_variants - new_variants):
            out("info", f"{path}: variant {value} no longer sent")
        return
    if old_variants is not None:
        listed = ", ".join(sorted(old_variants))
        out("BREAK", f"{path}: no longer limited to {listed}")
    elif new_variants is not None:
        out("info", f"{path}: now limited to {', '.join(sorted(new_variants))}")
    gained, lost = types(new) - types(old), types(old) - types(new)
    if gained and types(old):
        out("BREAK", f"{path}: widened, now also {', '.join(sorted(gained))}")
    if lost and types(new):
        out("info", f"{path}: narrowed, no longer {', '.join(sorted(lost))}")
    if types(old) and not types(new) and not any(key in new for key in UNTYPED_SHAPES):
        out("BREAK", f"{path}: no longer a {', '.join(sorted(types(old)))}")
    if old.get("$ref") != new.get("$ref") and (old.get("$ref") or new.get("$ref")):
        out("BREAK", f"{path}: was {old.get('$ref') or 'inline'}, now {new.get('$ref') or 'inline'}")
    for key in ("anyOf", "oneOf"):
        if key in old or key in new:
            members(path, key, old, new)
    if "allOf" in old or "allOf" in new:
        if canon(shape_of(old.get("allOf"))) != canon(shape_of(new.get("allOf"))):
            out("BREAK", f"{path}: its allOf changed")
    for key in ("format", "pattern"):
        if key in old and old[key] != new.get(key):
            now = f"now {new[key]!r}" if key in new else "gone"
            out("BREAK", f"{path}: {key} {old[key]!r} {now}")
        elif key in new and key not in old:
            out("info", f"{path}: {key} {new[key]!r} added")
    old_props, new_props = old.get("properties", {}), new.get("properties", {})
    old_required, new_required = set(old.get("required", [])), set(new.get("required", []))
    for name in sorted(old_props):
        if name not in new_props:
            out("BREAK", f"{path}: property `{name}` removed")
            continue
        if name in old_required and name not in new_required:
            out("BREAK", f"{path}: `{name}` is no longer guaranteed")
        compare(f"{path}.{name}", old_props[name], new_props[name])
    for name in sorted(set(new_props) - set(old_props)):
        out("info", f"{path}: property `{name}` added")
    for name in sorted((new_required - old_required) & set(old_props)):
        out("info", f"{path}: `{name}` is now guaranteed")
    if "items" in old:
        compare(f"{path}[]", old["items"], new.get("items", {}))
    extra(path, old, new)


# What constrains a value without a `type`: its type comes from elsewhere.
UNTYPED_SHAPES = ("$ref", "anyOf", "oneOf", "allOf", "enum", "const")


def kind_of(member):
    """What a union member is, to pair it with its counterpart across a change: its reference,
    else its types, else its shape."""
    if isinstance(member, dict) and member.get("$ref"):
        return ("ref", member["$ref"])
    if isinstance(member, dict) and types(member):
        return ("type", tuple(sorted(types(member))))
    return ("shape", canon(shape_of(member)))


def members(path, key, old, new):
    """A union's members. One that is unchanged matches itself; one that changed is paired with a
    removed member of the same kind (the closest, when several are) and compared with it, so a
    branch that narrowed is info and one that widened a break. A member with no counterpart gained
    is a break, one lost is info."""
    if key not in new:
        # The union became one of its members (or something else), which the rest compares.
        return
    if key not in old:
        out("BREAK", f"{path}: now a {key} of {len(new[key])}")
        return
    shapes = lambda members: [canon(shape_of(member)) for member in members]
    old_members, new_members = list(old[key]), list(new[key])
    unchanged = set(shapes(old_members)) & set(shapes(new_members))
    removed = [member for member in old_members if canon(shape_of(member)) not in unchanged]
    added = [member for member in new_members if canon(shape_of(member)) not in unchanged]
    for member in added:
        candidates = [before for before in removed if kind_of(before) == kind_of(member)]
        if not candidates:
            out("BREAK", f"{path}: its {key} gained {canon(shape_of(member))}")
            continue
        breaks = lambda before: sum(kind == "BREAK" for kind, _ in trial(path, before, member))
        before = min(candidates, key=breaks)
        removed.remove(before)
        compare(f"{path}<{key}>", before, member)
    for member in removed:
        out("info", f"{path}: its {key} no longer has {canon(shape_of(member))}")


def extra(path, old, new):
    """`additionalProperties`: absent or `true` takes any other key, `false` none, a schema those
    it describes. Taking more than before is a break."""
    extra_old, extra_new = old.get("additionalProperties", True), new.get("additionalProperties", True)
    if isinstance(extra_old, dict) and isinstance(extra_new, dict):
        compare(f"{path}{{*}}", extra_old, extra_new)
    elif extra_old is False and extra_new is not False:
        out("BREAK", f"{path}: now takes other keys")
    elif isinstance(extra_old, dict) and extra_new is True:
        out("BREAK", f"{path}{{*}}: now takes any value")
    elif extra_old is True and extra_new is not True and ("additionalProperties" in new):
        out("info", f"{path}: takes fewer other keys")


def names(value):
    if value is None:
        return set()
    return set(value) if isinstance(value, list) else {value}


def responses(old_path, new_path):
    old, new = json.load(open(old_path)), json.load(open(new_path))
    old_defs, new_defs = old.get("$defs", {}), new.get("$defs", {})
    for name in sorted(old_defs):
        if name not in new_defs:
            out("BREAK", f"{name}: definition removed")
            continue
        compare(name, old_defs[name], new_defs[name])
    for name in sorted(set(new_defs) - set(old_defs)):
        out("info", f"{name}: definition added")

    def routes(bundle):
        return {f"{r['method']} {r['path']} ({r.get('mount', '')})": r.get("replies", {}) for r in bundle.get("x-routes", [])}

    old_routes, new_routes = routes(old), routes(new)
    for route in sorted(old_routes):
        if route not in new_routes:
            out("BREAK", f"{route}: route removed")
            continue
        for status in sorted(old_routes[route]):
            if status not in new_routes[route]:
                out("BREAK", f"{route}: status {status} no longer answered")
                continue
            before, after = names(old_routes[route][status]), names(new_routes[route][status])
            for reply in sorted(after - before):
                out("BREAK", f"{route} {status}: may now answer {reply}")
            for reply in sorted(before - after):
                out("info", f"{route} {status}: no longer answers {reply}")
        for status in sorted(set(new_routes[route]) - set(old_routes[route])):
            out("info", f"{route}: status {status} added")
    for route in sorted(set(new_routes) - set(old_routes)):
        out("info", f"{route}: route added")


def items(path):
    found = {}
    for line in open(path):
        line = line.rstrip("\n")
        if line:
            key, _, value = line.rpartition(" ")
            found[key] = value
    return found


def api(old_path, new_path):
    old, new = items(old_path), items(new_path)
    for key in sorted(old):
        if key not in new:
            out("BREAK", f"- {key}")
        elif old[key] != new[key]:
            out("review", f"~ {key} (digest changed)")
    for key in sorted(set(new) - set(old)):
        out("info", f"+ {key}")


if __name__ == "__main__":
    commands = {"responses": responses, "api": api}
    if len(sys.argv) != 4 or sys.argv[1] not in commands:
        sys.exit(__doc__)
    commands[sys.argv[1]](sys.argv[2], sys.argv[3])
