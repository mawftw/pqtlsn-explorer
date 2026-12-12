#!/bin/bash
# Freeze the deployment indexer/deployment.json names under web/public/archive/<program>/: its index read to
# the program's last transaction, its stats, and the stats page as it is now, with a note that it is an
# archive. Run it before anything else of a redeploy is followed (docs/REDEPLOY.md): it needs the decoder
# the deployment was read with. Writes nothing when a step fails.
set -euo pipefail
cd "$(dirname "$0")/.."
RPC=${RPC:-https://api.devnet.solana.com}
SITE=${SITE:-https://mawftw.github.io/pqtlsn-explorer}
PROGRAM=$(jq -er .program indexer/deployment.json)
OUT=web/public/archive/$PROGRAM
if [ -e "$OUT" ]; then echo "$OUT is there already: an archive is never overwritten" >&2; exit 1; fi
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT

# From the published index: the endpoint may no longer serve old transactions.
curl -fsSL --retry 3 -o "$W/index.db" "$SITE/index.db"
curl -fsSL --retry 3 -o "$W/published.json" "$SITE/stats.json"
if [ "$(jq -r .summary.program "$W/published.json")" != "$PROGRAM" ]; then
  echo "the published page is not of $PROGRAM" >&2; exit 1
fi
[ "$(sqlite3 "$W/index.db" 'PRAGMA integrity_check')" = ok ]
cargo run -q --release -p pqtlsn-explorer-indexer --bin backfill -- --rpc "$RPC" --program "$PROGRAM" --db "$W/index.db" > /dev/null
cargo run -q --release -p pqtlsn-explorer-indexer --bin stats -- --db "$W/index.db" --json > "$W/stats.json"
if [ "$(jq -r .summary.program "$W/stats.json")" != "$PROGRAM" ]; then
  echo "the published index holds another program: $(jq -r .summary.program "$W/stats.json")" >&2; exit 1
fi
if [ "$(jq .summary.pending "$W/stats.json")" != 0 ]; then
  echo "some transactions were not returned by the endpoint: run this again later" >&2; exit 1
fi
[ "$(jq .summary.transactions "$W/stats.json")" -ge "$(jq .summary.transactions "$W/published.json")" ]

(cd web && PAGES=1 npx vite build --outDir "$W/page" --emptyOutDir --logLevel warn)
python3 -I - "$W" "$PROGRAM" <<'PY'
import datetime, json, pathlib, sys
w, program = pathlib.Path(sys.argv[1]), sys.argv[2]
s = json.loads((w / "stats.json").read_text())["summary"]
day = lambda t: datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d")


def put(text, old, new, times=1):
    assert text.count(old) == times, f"{old!r}: {text.count(old)} times"
    return text.replace(old, new)


html = (w / "page" / "stats.html").read_text()
html = put(html, "<title>pqtlsn stats</title>", f"<title>pqtlsn stats: archive of {program[:5]}…</title>")
html = put(html, '<main class="frame">', f"""<main class="frame">
      <p class="note">
        <b>Archive.</b> This deployment of sol-pqtlsn (program {program}) is no longer the one upstream runs on
        devnet. This page and its <a href="index.db">index</a> are what we kept, read on {day(s["last_read"])} up
        to the program's last transaction, at slot {s["last_slot"]:,}. The current deployment is on
        <a href="../../">the stats page</a>.
      </p>""")
(w / "page" / "index.html").write_text(html.replace('href="archive/', 'href="../'))
(w / "page" / "stats.html").unlink()

page = pathlib.Path("web/stats.html")
text = page.read_text()
mark = "kept frozen with their index:\n"
link = f'          <a href="archive/{program}/">{program[:5]}…</a> ({day(s["first_time"])} to {day(s["last_time"])}),\n'
(w / "stats.html").write_text(put(text, mark, mark + link))
PY
rm -rf "$W/page/archive"
cp "$W/stats.json" "$W/page/stats.json"
sqlite3 "$W/index.db" "VACUUM INTO '$W/page/index.db'"
[ "$(sqlite3 -readonly "$W/page/index.db" 'SELECT COUNT(*) FROM tx')" = "$(jq .summary.transactions "$W/stats.json")" ]
if grep -r -a -l -E '/Users/|/home/' "$W/page" --exclude=stats.json --exclude=index.db; then echo "a local path is in the page" >&2; exit 1; fi

# The footer first: the page is the last step, so a failure leaves no archive that blocks another try.
cp web/stats.html "$W/before.html"
cp "$W/stats.html" web/stats.html
if ! cp -R "$W/page" "$OUT"; then rm -rf "$OUT"; cp "$W/before.html" web/stats.html; exit 1; fi
echo "$OUT: $(jq -r '.summary | "\(.transactions) transactions, \(.requests) requests, slot \(.last_slot)"' "$OUT/stats.json")"
