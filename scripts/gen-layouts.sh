#!/bin/bash
# Regenerate indexer/layouts.json (instruction tags, account lists, the missing-release event's tag) from upstream, at
# the commit indexer/Cargo.toml pins. Nothing in it is written by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
REV=$(grep -o 'rev = "[0-9a-f]*"' indexer/Cargo.toml | head -1 | grep -o '[0-9a-f]\{40\}')
HEAD=$(git -C reference/pqtlsn rev-parse HEAD)
if [ "$HEAD" != "$REV" ]; then
  echo "reference/pqtlsn is at $HEAD, indexer pins $REV: check out the pinned commit first" >&2
  exit 1
fi
# Run upstream's generator rather than take its committed explorer/layouts.json, which can lag behind the
# code (at 0e45890 its COMMIT lacks an account).
# The wire crate lives in upstream's `sol` workspace (sol/wire) since be439d1.
(cd reference/pqtlsn/sol && cargo run -q -p pqtlsn-sol-wire --example layouts -- --json) \
  | python3 -I -c 'import json,sys; d=json.load(sys.stdin); json.dump({"rev": sys.argv[1], "tags": d["tags"], "accounts": d["accounts"], "unreleased_event": d["unreleased_event"]["tag"]}, sys.stdout, indent=1); print()' "$REV" \
  > indexer/layouts.json
echo "indexer/layouts.json from $REV"
