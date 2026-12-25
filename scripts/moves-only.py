#!/usr/bin/env python3
"""Checks that a file split only moved code: each new file is the old file's listed line ranges,
in the listed order, plus module plumbing.

    python3 scripts/moves-only.py [--at REV] [--strict | --lenient] BASE PLAN...

BASE is the commit before the split. The new files are read from the working tree, or from REV
with `--at`. Each PLAN names one old file and, per new file, the ranges of the old file (at BASE)
it is made of:

    old crates/backroom/src/runs.rs
    file crates/backroom/src/runs/mod.rs
    1-57
    file crates/backroom/src/runs/types.rs
    allow //! the second line of a two-line header.
    58-528
    6124-6126 repeat
    3239-3245 edge

A small lexer tracks, for every line of both files, the brace depth, the blocks around it (the
text before each open `{`), and whether the line starts or ends inside a string or a comment.

Lines are compared ignoring indentation, trailing whitespace and blank lines, except where a
string continues across lines: there the line is compared as it is, and a blank line counts. A
new line matches the next expected old line when it is that line, or when it adds `pub(super) `
or `pub(crate) ` to a `fn`, `struct`, `enum`, `union`, `type`, `trait`, `static` or `const` item
that had no visibility, at item level (depth 0, or directly inside an `impl` or a `mod` block).
When that visibility made a one-line signature too long, rustfmt breaks it across lines and adds
a comma after the last parameter: those new lines match when, joined, they are the old line with
the visibility and one comma before the `)` that closes the parameter list, and no string or
comment crosses them. Any other new line must be plumbing, at depth 0:
* the file's first line, when it is a single `//!` line (more `//!` lines need `allow`);
* `use super::*;` or `use crate::*;`;
* `mod x;` for a new file `x` of the plan, next to this one;
* `use x::*;`, `pub(crate) use x::*;` or `pub use x::*;` for a module `x` declared in this file;
* a line the plan allows (`allow <line>`, exactly as written in the file).

A range starts and ends outside strings and comments, among the same blocks in the old file and
in the new one, and (unless marked `repeat`) at the same depth, so it never cuts into a function
body. A range marked `repeat` may share its lines with other `repeat` ranges and may only hold
wrapper lines (`mod … {`, `impl … {`, `#[cfg(test)]`, `use …;`, `}`): a test module's opening
and closing, an `impl` header cut in two. Every non-blank old line is used, and only `repeat`
ranges use one twice.

Edges: a range that ends on an attribute or a doc comment (`///`, `/** */`, multi-line `#[…]`),
or starts right after one, separates it from its item; plain `//` comments in between are
skipped. That fails unless the range is marked `edge`. `--lenient` replays a plan written before
these rules: such an edge, and a header line the plan doesn't allow, are warnings there. A range
that ends on a `// ---` banner, or starts right after one, is a warning; a closing `// --- end`
banner belongs to the code before it. `--strict` fails on warnings.

Known limit: the check follows lines and blocks, not syntax. The plan decides the order of whole
items, at depth 0 or inside a `repeat` wrapper (`mod … {`, `impl … {`): moving an item is what a
split does, and a reviewer reads the plan. Statements can't be reordered, since no range may cut
into a function body; a `macro_rules!` moved below its first use is the compiler's to catch.
"""
import re
import subprocess
import sys
from pathlib import PurePosixPath

VISIBILITY = ("pub(super) ", "pub(crate) ")
ITEM = re.compile(r'^((async|const|unsafe|extern "C")\s+)*(fn|struct|enum|union|type|trait|static|const)\b')
SIGNATURE = re.compile(r'^((async|const|unsafe|extern "C")\s+)*fn\s+\w+')
GLOB = re.compile(r"^(pub(\(crate\))?\s+)?use\s+(\w+)::\*;$")
MOD = re.compile(r"^mod\s+(\w+);$")
WRAPPER = re.compile(r"^(#\[cfg\(test\)\]|(unsafe\s+)?impl\b.*\{|mod\s+\w+\s*\{|use\s.*;|\})$")
BANNER = re.compile(r"^// ---(?! end\b)")
VIS_PREFIX = re.compile(r"^pub(\((crate|super)\))?\s+")


class State:
    """Where a line starts: brace depth, the heads of the open blocks, and the lexer mode."""

    def __init__(self, heads, mode):
        self.heads = heads
        self.mode = mode

    @property
    def depth(self):
        return len(self.heads)


def head_of(code):
    """The block-opening text before a `{`, without attributes or visibility, spaces collapsed."""
    code = " ".join(code.split())
    while code.startswith("#"):
        close = matching(code, code.index("["))
        code = code[close + 1 :].lstrip() if close is not None else ""
    return VIS_PREFIX.sub("", code)


def matching(text, at):
    depth = 0
    for index in range(at, len(text)):
        depth += {"[": 1, "(": 1, "]": -1, ")": -1}.get(text[index], 0)
        if depth == 0:
            return index
    return None


def lex(text):
    """The `State` at the start of each line of `text`, plus one for the end of the text."""
    states = [State((), None)]
    heads, mode, nest, hashes, code = [], None, 0, 0, ""
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "\n":
            states.append(State(tuple(heads), mode))
            if mode is None:
                code += " "
            i += 1
            continue
        if mode is None:
            if text.startswith("//", i):
                end = text.find("\n", i)
                i = n if end < 0 else end
                continue
            if text.startswith("/*", i):
                mode, nest = ("doc" if text.startswith("/**", i) and not text.startswith("/**/", i) else "block"), 1
                i += 2
                continue
            raw = re.match(r'b?r(#*)"', text[i : i + 40])
            if raw and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
                mode, hashes = "raw", len(raw.group(1))
                code += '""'
                i += raw.end()
                continue
            if c == '"':
                mode = "str"
                code += '""'
                i += 1
                continue
            if c == "'":
                char = re.match(r"'(\\.[^']*|[^\\'])'", text[i : i + 12])
                code += char.group(0) if char else c
                i += char.end() if char else 1
                continue
            if c == "{":
                heads.append(head_of(code))
                code = ""
            elif c == "}":
                if heads:
                    heads.pop()
                code = ""
            elif c == ";":
                code = ""
            else:
                code += c
            i += 1
            continue
        if mode in ("block", "doc"):
            if text.startswith("/*", i):
                nest += 1
                i += 2
            elif text.startswith("*/", i):
                nest -= 1
                i += 2
                if nest == 0:
                    mode = None
            else:
                i += 1
            continue
        if mode == "str":
            if c == "\\":
                # An escaped newline still ends the line.
                i += 1 if text[i + 1 : i + 2] == "\n" else 2
                continue
            if c == '"':
                mode = None
            i += 1
            continue
        if mode == "raw":
            if c == '"' and text[i + 1 : i + 1 + hashes] == "#" * hashes:
                mode = None
                i += 1 + hashes
                continue
            i += 1
    if not text.endswith("\n"):
        states.append(State(tuple(heads), mode))
    return states


def in_string(state):
    return state.mode in ("str", "raw")


def norm(line, start, end):
    """`line` as compared: indentation and trailing spaces dropped unless they are inside a string."""
    if not in_string(start):
        line = line.lstrip()
    if not in_string(end):
        line = line.rstrip()
    return line


def item_level(state):
    if state.mode is not None:
        return False
    if not state.heads:
        return True
    inner = state.heads[-1]
    return re.match(r"^(unsafe\s+)?impl\b", inner) is not None or re.match(r"^mod\s+\w+$", inner) is not None


def attached(source, states):
    """Per old line (1-based), whether it is an attribute or a doc comment, which belong to the
    item after them."""
    marks = [False] * (len(source) + 1)
    open_attr = 0
    for number, line in enumerate(source, 1):
        text = line.strip()
        start = states[number - 1]
        if start.mode == "doc":
            marks[number] = True
            continue
        if open_attr > 0:
            marks[number] = True
            open_attr += text.count("[") - text.count("]")
            continue
        if start.mode is None and (text.startswith("///") and not text.startswith("////") or text.startswith("/**")):
            marks[number] = not text.startswith("/**/")
        elif start.mode is None and text.startswith("#["):
            marks[number] = True
            open_attr = text.count("[") - text.count("]")
    return marks


def plain_comment(text):
    return text.startswith("//") and not text.startswith(("///", "//!")) and not BANNER.match(text)


def read_plans(paths):
    plans = []
    for path in paths:
        old, files = None, []
        for raw in open(path):
            line = raw.strip()
            if line.startswith("allow "):
                files[-1]["allow"].add(line[len("allow ") :].strip())
                continue
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            if line.startswith("old "):
                old = line[4:].strip()
            elif line.startswith("file "):
                files.append({"path": line[5:].strip(), "ranges": [], "allow": set()})
            else:
                span, *marks = line.split()
                start, _, end = span.partition("-")
                unknown = set(marks) - {"repeat", "edge"}
                if unknown:
                    sys.exit(f"{path}: unknown range mark {sorted(unknown)} in `{line}`")
                files[-1]["ranges"].append((int(start), int(end or start), set(marks)))
        plans.append((old, files))
    return plans


def git_show(rev, path):
    return subprocess.run(["git", "show", f"{rev}:{path}"], check=True, capture_output=True, text=True).stdout


def param_close(signature):
    """The index of the `)` that closes a one-line signature's parameter list, or None."""
    match = SIGNATURE.match(signature)
    if not match or '"' in signature:
        return None
    at = match.end()
    if signature[at : at + 1] == "<":
        depth = 0
        for index in range(at, len(signature)):
            depth += {"<": 1, ">": -1}.get(signature[index], 0)
            if depth == 0:
                at = index + 1
                break
    if signature[at : at + 1] != "(":
        return None
    return matching(signature, at)


def reflowed(lines, old):
    """How many of `lines` (text, start state, end state) are `old` reflowed by rustfmt after a
    visibility was added, or 0."""
    close = param_close(old)
    if close is None or old[close - 1] in ",(" or not item_level(lines[0][1]):
        return 0
    for vis in VISIBILITY:
        wanted = vis + old[:close] + "," + old[close:]
        for count in range(2, min(len(lines), 40) + 1):
            if any(start.mode is not None or end.mode is not None for _, start, end in lines[:count]):
                break
            joined = " ".join(text for text, _, _ in lines[:count]).replace("( ", "(").replace(" )", ")")
            if joined == wanted:
                return count
            if len(joined) > len(wanted):
                break
    return 0


def modules_of(new_path, all_paths):
    """The submodules the plan's other files make of `new_path`'s module."""
    path = PurePosixPath(new_path)
    home = path.parent if path.name in ("mod.rs", "lib.rs") else path.parent / path.stem
    names = set()
    for other in map(PurePosixPath, all_paths):
        if other.parent == home and other.suffix == ".rs" and other.name != "mod.rs":
            names.add(other.stem)
        elif other.name == "mod.rs" and other.parent.parent == home:
            names.add(other.parent.name)
    return names


def merge_runs(ranges):
    """`ranges` with neighbours that continue each other joined, so only real cuts are edges."""
    runs = []
    for start, end, marks in ranges:
        if runs and runs[-1][1] + 1 == start:
            runs[-1] = (runs[-1][0], end, runs[-1][2] | marks)
        else:
            runs.append((start, end, set(marks)))
    return runs


class Report:
    def __init__(self, lenient):
        self.ok = True
        self.warnings = 0
        self.lenient = lenient

    def error(self, message):
        self.ok = False
        print(message)

    def warn(self, message):
        self.warnings += 1
        print(f"warning: {message}")

    def edge(self, message):
        if self.lenient:
            self.warn(message)
        else:
            self.error(f"edge: {message} (mark the range `edge` if the plan means it)")


def lines_of(text):
    """(number, compared text, start state, end state) of each line that counts."""
    states = lex(text)
    raw = text.split("\n")
    if text.endswith("\n"):
        raw = raw[:-1]
    out = []
    for number, line in enumerate(raw, 1):
        start, end = states[number - 1], states[number]
        compared = norm(line, start, end)
        if compared or in_string(start) or in_string(end):
            out.append((number, compared, start, end))
    return out, states


def check(base, at, old, files, report):
    text = git_show(base, old)
    source = text.split("\n")
    old_lines, old_states = lines_of(text)
    counted = {number: (compared, start, end) for number, compared, start, end in old_lines}
    marks = attached(source, old_states)

    users = {}
    for spec in files:
        for start, end, range_marks in spec["ranges"]:
            for n in range(start, end + 1):
                if n in counted:
                    users.setdefault(n, []).append((spec["path"], start, end, range_marks))
                    if "repeat" in range_marks and not WRAPPER.match(counted[n][0]):
                        report.error(f"{old}:{n}: a `repeat` range may only hold wrapper lines: {counted[n][0]}")
    for n, ranges in sorted(users.items()):
        if len(ranges) > 1 and not all("repeat" in range_marks for *_, range_marks in ranges):
            spans = ", ".join(f"{path} {start}-{end}" for path, start, end, _ in ranges)
            report.error(f"{old}:{n}: used by {len(ranges)} ranges, not all marked `repeat`: {spans}")
    unused = [n for n in counted if n not in users]
    if unused:
        report.error(f"{old}: lines used by no new file: {unused[:40]}")

    def code_before(n):
        """The nearest line at or before `n` that isn't blank or a plain `//` comment."""
        while n >= 1 and (not source[n - 1].strip() or plain_comment(source[n - 1].strip())):
            n -= 1
        return n

    for spec in files:
        for start, end, range_marks in spec["ranges"]:
            before, after = old_states[start - 1], old_states[end]
            if before.mode is not None or after.mode is not None:
                report.error(f"{spec['path']}: range {start}-{end} starts or ends inside a string or comment")
            elif "repeat" not in range_marks and (before.heads != after.heads):
                report.error(
                    f"{spec['path']}: range {start}-{end} starts at depth {before.depth} and ends at depth "
                    f"{after.depth}: it cuts into a block"
                )
        for start, end, range_marks in merge_runs(spec["ranges"]):
            if "edge" in range_marks:
                continue
            for n, where in ((code_before(end), "ends on"), (code_before(start - 1), "starts right after")):
                if n < 1 or (where == "ends on" and n < start):
                    continue
                line = source[n - 1].strip()
                if marks[n]:
                    report.edge(f"{spec['path']}: range {start}-{end} {where} `{line[:60]}`")
                elif BANNER.match(line):
                    report.warn(f"{spec['path']}: range {start}-{end} {where} `{line[:60]}`")

    all_paths = [spec["path"] for spec in files]
    for spec in files:
        new = spec["path"]
        expected = [
            (n, *counted[n]) for start, end, _ in spec["ranges"] for n in range(start, end + 1) if n in counted
        ]
        new_text = git_show(at, new) if at else open(new).read()
        lines, new_states = lines_of(new_text)
        modules = modules_of(new, all_paths)
        declared = {
            m.group(1)
            for _, line, state, _ in lines
            if state.depth == 0 and state.mode is None and (m := MOD.match(line)) and m.group(1) in modules
        }
        first_line = lines[0][0] if lines else None
        at_head = True
        index = position = 0
        added = []
        placed = {}
        while index < len(lines):
            number, line, start, end = lines[index]
            if position < len(expected):
                old_n, old_line, old_start, _ = expected[position]
                widened = (
                    item_level(start)
                    and item_level(old_start)
                    and ITEM.match(old_line) is not None
                    and any(line == vis + old_line for vis in VISIBILITY)
                )
                if line == old_line or widened:
                    placed[old_n] = (number, number)
                    position += 1
                    index += 1
                    at_head = False
                    continue
            top = start.depth == 0 and start.mode is None and end.mode is None
            module, glob = MOD.match(line), GLOB.match(line)
            header = at_head and line.startswith("//!") and (number == first_line or line in spec["allow"])
            if at_head and line.startswith("//!") and not header and report.lenient:
                report.warn(f"{new}:{number}: a header line the plan doesn't allow: {line}")
                header = True
            plumbing = top and (
                header
                or (not line.startswith("//!") and line in spec["allow"])
                or line in ("use super::*;", "use crate::*;")
                or (module is not None and module.group(1) in modules)
                or (glob is not None and glob.group(3) in declared)
            )
            if plumbing:
                added.append(f"{number}: {line}")
                at_head = at_head and line.startswith("//!")
                index += 1
                continue
            count = (
                reflowed([(l, s, e) for _, l, s, e in lines[index:]], expected[position][1])
                if position < len(expected)
                else 0
            )
            if count:
                last = lines[index + count - 1][0]
                placed[expected[position][0]] = (number, last)
                added.append(f"{number}-{last}: old line {expected[position][0]} reflowed")
                position += 1
                index += count
                at_head = False
                continue
            report.error(f"{new}:{number}: not in the old ranges and not plumbing: {line}")
            if position < len(expected):
                print(f"    expected next (old line {expected[position][0]}): {expected[position][1]}")
            break
        else:
            if position != len(expected):
                report.error(
                    f"{new}: ends early; still expected old line {expected[position][0]}: {expected[position][1]}"
                )
        for start, end, _ in spec["ranges"]:
            numbers = [n for n in range(start, end + 1) if n in placed]
            if not numbers:
                continue
            # The range's own lines open and close the same blocks in both files, so where it starts
            # also decides where it ends.
            first = placed[numbers[0]][0]
            if new_states[first - 1].heads != old_states[numbers[0] - 1].heads:
                report.error(f"{new}: range {start}-{end} sits in other blocks than in the old file")
        print(f"{new}: {len(spec['ranges'])} range(s), {len(expected)} old lines, plumbing:")
        for line in added:
            print(f"    + {line}")


def main():
    args = sys.argv[1:]
    at, strict, lenient = None, False, False
    while args[:1] in (["--at"], ["--strict"], ["--lenient"]):
        if args[0] == "--at":
            at, args = args[1], args[2:]
        else:
            strict, lenient = strict or args[0] == "--strict", lenient or args[0] == "--lenient"
            args = args[1:]
    if len(args) < 2 or (strict and lenient):
        sys.exit(__doc__)
    report = Report(lenient)
    for old, files in read_plans(args[1:]):
        check(args[0], at, old, files, report)
    if report.ok and not (strict and report.warnings):
        print("moves only" + (f" ({report.warnings} warning(s))" if report.warnings else ""))
        sys.exit(0)
    print("NOT moves only" + (f" ({report.warnings} warning(s) under --strict)" if report.warnings else ""))
    sys.exit(1)


main()
