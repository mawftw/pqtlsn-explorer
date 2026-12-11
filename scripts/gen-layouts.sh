#!/bin/bash
# Regenerate indexer/layouts.json (instruction tags and account lists) from upstream's wire crate, at
# the commit indexer/Cargo.toml pins. Nothing in it is written by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
REV=$(grep -o 'rev = "[0-9a-f]*"' indexer/Cargo.toml | head -1 | grep -o '[0-9a-f]\{40\}')
HEAD=$(git -C reference/pqtlsn rev-parse HEAD)
if [ "$HEAD" != "$REV" ]; then
  echo "reference/pqtlsn is at $HEAD, indexer pins $REV: check out the pinned commit first" >&2
  exit 1
fi
(cd reference/pqtlsn && cargo run -q -p pqtlsn-sol-wire --example layouts -- --json) \
  | python3 -I -c 'import json,sys; d=json.load(sys.stdin); json.dump({"rev": sys.argv[1], "tags": d["tags"], "accounts": d["accounts"], "create_request_retired": d["create_request_retired"]}, sys.stdout, indent=1); print()' "$REV" \
  > indexer/layouts.json
echo "indexer/layouts.json from $REV"
