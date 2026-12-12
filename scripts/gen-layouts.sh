#!/bin/bash
# Regenerate indexer/layouts.json (instruction tags, account lists, the silent event's tag) from upstream, at
# the commit indexer/Cargo.toml pins. Nothing in it is written by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
REV=$(grep -o 'rev = "[0-9a-f]*"' indexer/Cargo.toml | head -1 | grep -o '[0-9a-f]\{40\}')
HEAD=$(git -C reference/pqtlsn rev-parse HEAD)
if [ "$HEAD" != "$REV" ]; then
  echo "reference/pqtlsn is at $HEAD, indexer pins $REV: check out the pinned commit first" >&2
  exit 1
fi
# The tag of the event the program logs for a seat that never released: defined in the program
# crate, not the wire crate, so read from its source at the same commit.
SILENT=$(grep -o 'pub const SILENT_EVENT: &\[u8\] = b"[^"]*"' reference/pqtlsn/sol/program/src/process.rs | grep -o 'b"[^"]*"' | tr -d 'b"')
if [ -z "$SILENT" ]; then echo "SILENT_EVENT not found in sol/program/src/process.rs" >&2; exit 1; fi
# The wire crate lives in upstream's `sol` workspace (sol/wire) since be439d1.
(cd reference/pqtlsn/sol && cargo run -q -p pqtlsn-sol-wire --example layouts -- --json) \
  | python3 -I -c 'import json,sys; d=json.load(sys.stdin); json.dump({"rev": sys.argv[1], "tags": d["tags"], "accounts": d["accounts"], "silent_event": sys.argv[2]}, sys.stdout, indent=1); print()' "$REV" "$SILENT" \
  > indexer/layouts.json
echo "indexer/layouts.json from $REV"
