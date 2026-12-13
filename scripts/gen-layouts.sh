#!/bin/bash
# Regenerate indexer/layouts.json (instruction tags, account lists, the missing-release event's tag, the names of the
# reasons a request ended for), indexer/layouts-sentry.json (the registry sentry's instruction tags and account lists) and
# indexer/layouts-lockfile.json (the lockfile attestation's, with its data fields) from upstream, at the commit
# indexer/Cargo.toml pins. Nothing in them is written by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
REV=$(grep -o 'rev = "[0-9a-f]*"' indexer/Cargo.toml | head -1 | grep -o '[0-9a-f]\{40\}')
HEAD=$(git -C reference/pqtlsn rev-parse HEAD)
if [ "$HEAD" != "$REV" ]; then
  echo "reference/pqtlsn is at $HEAD, indexer pins $REV: check out the pinned commit first" >&2
  exit 1
fi
# Each is written beside the old file and moved over it: a generator that fails leaves the old one whole.
# The sentry's instructions, as its crate's own documentation lists them (`* N `Name {fields}` `[accounts]``), the way
# upstream's wire generator reads the account lists of `ix.rs`. Each tag and name must be the program's own dispatch
# (`N => name(` in program.rs), or nothing is written.
NEW=indexer/layouts-sentry.json.new
python3 -I - "$REV" reference/pqtlsn/sol/sentry/src/lib.rs reference/pqtlsn/sol/sentry/src/program.rs > "$NEW" <<'EOF'
import json, re, sys
rev, lib, program = sys.argv[1], open(sys.argv[2]).read(), open(sys.argv[3]).read()
docs = [l[3:].removeprefix(" ") for l in lib.splitlines() if l.startswith("//!")]
items = []
for line in docs:
    if re.match(r"\* \d+ `", line):
        items.append(line)
    elif items and line.startswith("  ") and not items[-1].endswith(";"):
        items[-1] += " " + line.strip()
listed = {}
for item in items:
    m = re.match(r"\* (\d+) `(\w+) \{[^`]*\}` `\[([^\]`]*)\]`", item)
    if not m:
        sys.exit(f"an instruction the generator cannot read: {item[:80]}")
    tag, name, roles = int(m[1]), m[2], [r.strip() for r in m[3].split(",")]
    if tag in listed or not all(roles):
        sys.exit(f"tag {tag} listed twice, or an empty account name")
    listed[tag] = (name, roles)
body = re.search(r"match op \{(.*?)\n\s*_ => Err\(no\(refuse::TERMS\)\),\n", program, re.S)
lines = [l.strip() for l in (body[1] if body else "").splitlines() if l.strip() and not l.strip().startswith("//")]
odd = [l for l in lines if not re.fullmatch(r"\d+ => \w+\(id, a, d\),", l)]
if odd:
    sys.exit(f"a dispatch line the generator cannot read: {odd[0][:80]}")
arms = {int(t): f for t, f in (re.match(r"(\d+) => (\w+)\(", l).groups() for l in lines)}
snake = {t: re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower() for t, (n, _) in listed.items()}
if not listed or snake != arms:
    sys.exit(f"the documented instructions {snake} are not the program's dispatch {arms}")
json.dump({"rev": rev, "tags": {n: t for t, (n, _) in sorted(listed.items())}, "accounts": {n: r for _, (n, r) in sorted(listed.items())}}, sys.stdout, indent=1)
print()
EOF
mv "$NEW" indexer/layouts-sentry.json
# The lockfile attestation's, read the same way but with more of its documentation's forms (scripts/gen-lockfile-layouts.py
# says which; scripts/test-gen-layouts.py tests it on broken copies).
NEW=indexer/layouts-lockfile.json.new
python3 -I scripts/gen-lockfile-layouts.py "$REV" reference/pqtlsn/sol/lockfile/src/lib.rs reference/pqtlsn/sol/lockfile/src/program.rs > "$NEW"
mv "$NEW" indexer/layouts-lockfile.json
NEW=indexer/layouts.json.new
# Run upstream's generator, so that the result is of the pinned code.
# The wire crate lives in upstream's `sol` workspace (sol/wire) since be439d1.
(cd reference/pqtlsn/sol && cargo run -q -p pqtlsn-sol-wire --example layouts -- --json) \
  | python3 -I -c '
import json, re, sys
d = json.load(sys.stdin)
# The TLS layer'"'"'s faults are the program'"'"'s own, not the wire crate'"'"'s: read from its source.
faults = re.search(r"pub mod fault \{(.*?)\n\}", open("reference/pqtlsn/sol/program/src/open.rs").read(), re.S)[1]
json.dump({"rev": sys.argv[1], "tags": d["tags"], "accounts": d["accounts"], "unreleased_event": d["unreleased_event"]["tag"],
           "extract_errors": d["extract_errors"], "faulted": {str(v): k for k, v in d["faulted"].items()},
           "tls_faults": {v: k for k, v in re.findall(r"pub const (\w+): u32 = (\d+);", faults)}}, sys.stdout, indent=1)
print()' "$REV" > "$NEW"
mv "$NEW" indexer/layouts.json
echo "indexer/layouts.json, indexer/layouts-sentry.json and indexer/layouts-lockfile.json from $REV"
