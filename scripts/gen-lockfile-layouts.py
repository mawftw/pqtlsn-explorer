#!/usr/bin/env python3
"""The lockfile attestation's instruction tags, account lists and data fields, as its crate's own documentation lists them
(`* N `Name {fields}` `[accounts]``, under "Instructions (`tag u8` first):"), checked against the program's dispatch
(`N => name(id, a, d),` in program.rs). Called by gen-layouts.sh with the pinned commit, lib.rs and program.rs; prints the
JSON. It reads strictly: any instruction, field, account or dispatch line it cannot read stops it, and nothing is written.

  gen-lockfile-layouts.py REV LIB_RS PROGRAM_RS > indexer/layouts-lockfile.json

What it understands beside an item's name, fields and accounts: a trailing `and optionally `[role flags]`` (accounts that
may follow the list), a trailing `and, ..., one `role flags` per ...` (an account repeated at the end, written `role...`),
and, between the name and the accounts, `(and for [`CONST`] `fields`, ...)`: fields that follow when the field `kind` is
that constant of lib.rs. Fields: `name u8|u16|u32|u64|32`, `name` after `name_len u8` (its bytes), `at` (the registry
sentry's `at_of`), `accept` (`pqtlsn_sol_wire::accept`'s wire form) and `count x (fields)` (a list of `count` of them)."""
import json, re, sys

ROLE = r"[a-z_][a-z0-9_]*(?: s)?(?: w)?"
# An account list where prose may stand: one the generator did not read.
LIST_IN_PROSE = re.compile(rf"`\[{ROLE}(?:, {ROLE})*\]`")
ITEM = re.compile(
    r"\* (?P<tag>\d+) `(?P<name>[A-Z][A-Za-z]*) \{(?P<fields>[^{}`]*)\}`"
    r"(?: \(and (?P<cond>[^()]*)\))?"
    r" `\[(?P<accounts>[^\]`]*)\]`"
    r"(?: and optionally `\[(?P<optional>[^\]`]*)\]`)?"
    r"(?: and, [^`]*?, one `(?P<each>[^`]*)` per [^`]*?)?"
    r"(?:, anyone[,:]|:)"
)


def fail(why):
    raise SystemExit(f"gen-lockfile-layouts: {why}")


def items_of(lib):
    """The instruction items of the crate's documentation, each joined from its lines."""
    docs = [l[3:].removeprefix(" ") for l in lib.splitlines() if l.startswith("//!")]
    if "Instructions (`tag u8` first):" not in docs:
        fail("no line `Instructions (`tag u8` first):` in the crate's documentation")
    items = []
    for line in docs[docs.index("Instructions (`tag u8` first):") + 1:]:
        if not line.strip():
            break
        if line.startswith("* "):
            if not re.match(r"\* \d+ `", line):
                fail(f"an instruction the generator cannot read: {line[:80]}")
            items.append(line)
        elif line.startswith("  ") and items and not items[-1].endswith(";"):
            items[-1] += " " + line.strip()
        else:
            fail(f"a line of the instruction list the generator cannot read: {line[:80]}")
    if not items:
        fail("no instruction listed")
    return items


def split_top(text):
    """`text` split at the commas outside parentheses."""
    parts, depth, cur = [], 0, ""
    for ch in text:
        depth += (ch == "(") - (ch == ")")
        if depth < 0:
            fail(f"unbalanced parentheses in {text[:80]}")
        if ch == "," and depth == 0:
            parts.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if depth:
        fail(f"unbalanced parentheses in {text[:80]}")
    return parts + [cur.strip()] if cur.strip() or parts else []


def fields_of(text, known=()):
    """A list of fields, each `[name, type]`, a list `{"each": count, "fields": [...]}` under `[name, ...]`. `known`: the
    fields read before these (a list's count may be one of them)."""
    out = []
    for part in split_top(text):
        names = [f[0] for f in out] + list(known)
        if m := re.fullmatch(r"([a-z_][a-z0-9_]*) (u8|u16|u32|u64|32)", part):
            out.append([m[1], m[2]])
        elif m := re.fullmatch(r"([a-z_][a-z0-9_]*) x \((.*)\)", part):
            if m[1] not in names:
                fail(f"a list counted by {m[1]!r}, read before it in no field")
            out.append(["items", {"each": m[1], "fields": fields_of(m[2], names)}])
        elif re.fullmatch(r"[a-z_][a-z0-9_]*", part) and out and out[-1] == [part + "_len", "u8"]:
            out.append([part, "bytes"])
        elif part in ("at", "accept"):
            out.append([part, part])
        else:
            fail(f"a field the generator cannot read: {part[:80]!r}")
    if len({f[0] for f in out}) != len(out):
        fail(f"a field named twice in {text[:80]}")
    return out


def roles_of(text):
    roles = [r.strip() for r in text.split(",")]
    if not all(re.fullmatch(ROLE, r) for r in roles):
        fail(f"an account the generator cannot read in [{text[:80]}]")
    return roles


def parse(rev, lib, program):
    listed = {}
    for item in items_of(lib):
        m = ITEM.match(item)
        if not m:
            fail(f"an instruction the generator cannot read: {item[:100]}")
        if LIST_IN_PROSE.search(item[m.end():]):
            fail(f"an account list in the text of {m['name']} the generator did not read")
        tag, name = int(m["tag"]), m["name"]
        fields = fields_of(m["fields"]) if m["fields"].strip() else []
        roles = roles_of(m["accounts"]) + (roles_of(m["optional"]) if m["optional"] else [])
        if m["each"]:
            (each,) = roles_of(m["each"])
            role, *flags = each.split(" ")
            roles.append(" ".join([role + "..."] + flags))
        if len({r.split(" ")[0] for r in roles}) != len(roles):
            fail(f"an account named twice in {name}")
        kinds = {}
        if m["cond"] is not None:
            parts = re.findall(r"for \[`([A-Z_]+)`\] `([^`]*)`", m["cond"])
            if not parts or ", ".join(f"for [`{k}`] `{f}`" for k, f in parts) != m["cond"]:
                fail(f"a condition the generator cannot read in {name}: {m['cond'][:80]}")
            if ["kind", "u8"] not in fields:
                fail(f"{name} has fields by kind but no field `kind u8`")
            for const, text in parts:
                value = re.findall(rf"^pub const {const}: u8 = (\d+);$", lib, re.M)
                if len(value) != 1 or value[0] in kinds:
                    fail(f"{const} is not one u8 constant of its own in lib.rs")
                kinds[value[0]] = {"name": const, "fields": fields_of(text, [f[0] for f in fields])}
        if tag in listed or name in [n for n, *_ in listed.values()]:
            fail(f"tag {tag} or {name} listed twice")
        listed[tag] = (name, roles, fields, kinds)
    body = re.search(r"match op \{(.*?)\n\s*_ => Err\(no\(refuse::TERMS\)\),\n", program, re.S)
    lines = [l.strip() for l in (body[1] if body else "").splitlines() if l.strip() and not l.strip().startswith("//")]
    odd = [l for l in lines if not re.fullmatch(r"\d+ => \w+\(id, a, d\),", l)]
    if odd or not lines:
        fail(f"a dispatch line the generator cannot read: {(odd or ['no dispatch'])[0][:80]}")
    arms = {int(t): f for t, f in (re.match(r"(\d+) => (\w+)\(", l).groups() for l in lines)}
    snake = {t: re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower() for t, (n, *_) in listed.items()}
    if snake != arms or len(arms) != len(lines):
        fail(f"the documented instructions {snake} are not the program's dispatch {arms}")
    ordered = sorted(listed.items())
    return {
        "rev": rev,
        "tags": {n: t for t, (n, *_) in ordered},
        "accounts": {n: r for _, (n, r, *_) in ordered},
        "fields": {n: f for _, (n, _, f, _) in ordered},
        "kinds": {n: k for _, (n, _, _, k) in ordered if k},
    }


if __name__ == "__main__":
    rev, lib, program = sys.argv[1], open(sys.argv[2]).read(), open(sys.argv[3]).read()
    json.dump(parse(rev, lib, program), sys.stdout, indent=1)
    print()
