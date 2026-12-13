#!/bin/bash
# Regenerate indexer/layouts.json (instruction tags, account lists, the missing-release event's tag, the names of the
# reasons a request ended for) from upstream, at the commit indexer/Cargo.toml pins. Nothing in it is written by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
REV=$(grep -o 'rev = "[0-9a-f]*"' indexer/Cargo.toml | head -1 | grep -o '[0-9a-f]\{40\}')
HEAD=$(git -C reference/pqtlsn rev-parse HEAD)
if [ "$HEAD" != "$REV" ]; then
  echo "reference/pqtlsn is at $HEAD, indexer pins $REV: check out the pinned commit first" >&2
  exit 1
fi
# Written beside the old file and moved over it: a generator that fails leaves the old one whole.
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
echo "indexer/layouts.json from $REV"
