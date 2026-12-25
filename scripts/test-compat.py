#!/usr/bin/env python3
"""Tests scripts/compat.py's reply comparison on small schemas: each change a reader could no
longer rely on is a break, and each narrowing or addition is not.

    python3 scripts/test-compat.py                          # VERBOSE=1 prints each case's lines
    COMPAT=path/to/compat.py python3 scripts/test-compat.py # test another copy (a mutant)

`scripts/compat` runs it before its own report, so a broken comparison never reports a clean run.
"""
import contextlib
import importlib.util
import io
import os
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("compat", os.environ.get("COMPAT") or os.path.join(HERE, "compat.py"))
compat = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compat)


def lines(old, new):
    captured = io.StringIO()
    with contextlib.redirect_stdout(captured):
        compat.compare("R", old, new)
    return captured.getvalue().splitlines()


def obj(**properties):
    return {"type": "object", "properties": properties, "required": sorted(properties)}


STATUS = {"type": "string", "const": "completed"}
TAGS = {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}}

# (name, old, new, whether a BREAK is expected)
CASES = [
    # The reproduction: a reply whose status was one value now takes any string.
    ("const dropped", obj(status=STATUS), obj(status={"type": "string"}), True),
    ("enum dropped", obj(kind={"type": "string", "enum": ["x", "y"]}), obj(kind={"type": "string"}), True),
    ("enum gains a value", {"type": "string", "enum": ["x"]}, {"type": "string", "enum": ["x", "y"]}, True),
    ("enum loses a value", {"type": "string", "enum": ["x", "y"]}, {"type": "string", "enum": ["x"]}, False),
    ("const added", {"type": "string"}, STATUS, False),
    ("unchanged", obj(status=STATUS, tags=TAGS), obj(status=STATUS, tags=TAGS), False),
    ("closed object opens", {**obj(a={"type": "string"}), "additionalProperties": False}, obj(a={"type": "string"}), True),
    ("closed object takes a schema", {**obj(), "additionalProperties": False}, {**obj(), "additionalProperties": {"type": "string"}}, True),
    ("map values open", {"type": "object", "additionalProperties": {"type": "integer"}}, {"type": "object", "additionalProperties": True}, True),
    ("map values widen", {"type": "object", "additionalProperties": {"type": "integer"}}, {"type": "object", "additionalProperties": {"type": ["integer", "string"]}}, True),
    ("open object closes", obj(a={"type": "string"}), {**obj(a={"type": "string"}), "additionalProperties": False}, False),
    ("items dropped", TAGS, {"type": "array"}, True),
    ("items widen", TAGS, {"type": "array", "items": {"type": "string"}}, True),
    ("items narrow", {"type": "array", "items": {"type": "string"}}, TAGS, False),
    ("anyOf gains a member", {"anyOf": [{"$ref": "#/$defs/A"}, {"type": "null"}]}, {"anyOf": [{"$ref": "#/$defs/A"}, {"$ref": "#/$defs/B"}, {"type": "null"}]}, True),
    ("oneOf gains a member", {"oneOf": [{"$ref": "#/$defs/A"}]}, {"oneOf": [{"$ref": "#/$defs/A"}, {"$ref": "#/$defs/B"}]}, True),
    ("anyOf loses a member", {"anyOf": [{"$ref": "#/$defs/A"}, {"type": "null"}]}, {"anyOf": [{"$ref": "#/$defs/A"}]}, False),
    ("anyOf member changes", {"anyOf": [{"type": "string", "enum": ["x"]}, {"type": "null"}]}, {"anyOf": [{"type": "string"}, {"type": "null"}]}, True),
    ("a branch narrows", {"anyOf": [{"type": "string", "enum": ["x", "y"]}, {"type": "null"}]}, {"anyOf": [{"type": "string", "enum": ["x"]}, {"type": "null"}]}, False),
    ("a branch widens", {"anyOf": [{"type": "string", "enum": ["x"]}, {"type": "null"}]}, {"anyOf": [{"type": "string", "enum": ["x", "y"]}, {"type": "null"}]}, True),
    ("a referenced branch's object narrows", {"oneOf": [obj(a={"type": "string"}, b={"type": "integer"}), {"$ref": "#/$defs/A"}]}, {"oneOf": [obj(a={"type": "string"}, b={"type": "integer"}, c={"type": "string"}), {"$ref": "#/$defs/A"}]}, False),
    ("a branch's object loses a property", {"oneOf": [obj(a={"type": "string"}, b={"type": "integer"}), {"$ref": "#/$defs/A"}]}, {"oneOf": [obj(a={"type": "string"}), {"$ref": "#/$defs/A"}]}, True),
    ("two object branches, one widens", {"anyOf": [obj(kind={"type": "string", "const": "a"}), obj(kind={"type": "string", "const": "b"}, n={"type": "integer"})]}, {"anyOf": [obj(kind={"type": "string", "const": "a"}), obj(kind={"type": "string", "const": "b"}, n={"type": ["integer", "null"]})]}, True),
    ("two object branches, one narrows", {"anyOf": [obj(kind={"type": "string", "const": "a"}), obj(kind={"type": "string", "const": "b"}, n={"type": ["integer", "null"]})]}, {"anyOf": [obj(kind={"type": "string", "const": "a"}), obj(kind={"type": "string", "const": "b"}, n={"type": "integer"})]}, False),
    # Both object branches changed: each must be paired with its own counterpart, not the other.
    ("two object branches, both narrow", {"anyOf": [obj(kind={"type": "string", "const": "a"}, n={"type": ["integer", "null"]}), obj(kind={"type": "string", "const": "b"}, m={"type": ["integer", "null"]})]}, {"anyOf": [obj(kind={"type": "string", "const": "b"}, m={"type": "integer"}), obj(kind={"type": "string", "const": "a"}, n={"type": "integer"})]}, False),
    ("a description changes", {"anyOf": [{"$ref": "#/$defs/A", "description": "a"}]}, {"anyOf": [{"$ref": "#/$defs/A", "description": "b"}]}, False),
    ("format dropped", {"type": "string", "format": "date-time"}, {"type": "string"}, True),
    ("format changed", {"type": "string", "format": "date-time"}, {"type": "string", "format": "date"}, True),
    ("format added", {"type": "string"}, {"type": "string", "format": "uuid"}, False),
    ("pattern dropped", {"type": "string", "pattern": "^[a-z]+$"}, {"type": "string"}, True),
    ("type gains null", {"type": "string"}, {"type": ["string", "null"]}, True),
    ("type dropped", {"type": "object", "properties": {"a": {"type": "string"}}}, {"properties": {"a": {"type": "string"}}}, True),
    ("type becomes a reference", {"type": "string"}, {"$ref": "#/$defs/S"}, True),
    ("property removed", obj(a={"type": "string"}, b={"type": "string"}), obj(a={"type": "string"}), True),
    ("property added", obj(a={"type": "string"}), obj(a={"type": "string"}, b={"type": "string"}), False),
    ("nested const dropped", obj(inner=obj(status=STATUS)), obj(inner=obj(status={"type": "string"})), True),
    ("now takes anything", {"type": "string"}, {}, True),
]


def main():
    failures = 0
    for name, old, new, expect_break in CASES:
        found = lines(old, new)
        broke = any(line.startswith("BREAK") for line in found)
        ok = broke == expect_break
        failures += not ok
        if not ok or os.environ.get("VERBOSE"):
            print(f"{'ok  ' if ok else 'FAIL'} {name}: expected {'a break' if expect_break else 'no break'}")
            for line in found:
                print(f"       {line}")
    print(f"test-compat: {len(CASES) - failures}/{len(CASES)} passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
