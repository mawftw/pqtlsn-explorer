#!/usr/bin/env python3
"""The security check must notice what it is there to notice: each of its readers gets a good input, which must pass,
and the same one broken, which must not. Offline."""
import importlib.util, json, os, sqlite3, subprocess, sys, tempfile
from pathlib import Path

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("check", ROOT / "scripts/security-check.py")
c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(c)
failed = 0


def expect(name, good, reader, text, breaks):
    """`reader` finds nothing in `text`, and something once any of `breaks` (old, new) is applied."""
    global failed
    for what, found in [("as it is", reader(text) == good)] + [(f"{old!r} -> {new!r}", text.count(old) > 0 and reader(text.replace(old, new)) != good) for old, new in breaks]:
        failed += not found
        print(f"{'ok  ' if found else 'FAIL'}  {name}: {what[:110]}")


META = """<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; base-uri 'none'; form-action 'none'">"""
SCRIPT = '<script type="module" src="./a.js"></script>'
expect("page", [], c.page_faults, f"<html><head>{META}{SCRIPT}</head><body><p>x</p></body></html>", [
    (META, f"<!-- {META} -->"), (META + SCRIPT, SCRIPT + META), ("base-uri 'none'; ", ""), ("; form-action 'none'", ""), ("script-src 'self'", "script-src 'self' 'unsafe-inline'"),
    (SCRIPT, ""), (SCRIPT, f"<!-- {SCRIPT} -->"), ("<p>x</p>", "<script>1</script>"), ("<p>x</p>", '<img src="//example.org/x">'), ("./a.js", "https://example.org/a.js"),
])

for f in ("stats.yml", "ci.yml"):
    text = (ROOT / ".github/workflows" / f).read_text()
    expect(f, [], c.workflow_faults, text, [
        ("          persist-credentials: false", "          # persist-credentials: false"), ("npm ci --ignore-scripts", "npm ci # --ignore-scripts"),
        ("    timeout-minutes: 30\n" if f == "ci.yml" else "    timeout-minutes: 15\n", ""), ("actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1", "actions/checkout@v7"),
        ("permissions:\n  contents: read", "permissions:\n  contents: write"), ("\non:\n", "\non:\n  pull_request_target:\n"), ("runs-on: ubuntu-latest", "runs-on: ubuntu-latest\n    env: {A: '${{ secrets.A }}'}"),
    ])
expect("a job's name", [], c.workflow_faults, "permissions: {contents: read}\non: push\njobs:\n  build-page:\n    timeout-minutes: 1\n    steps: []\n", [("    timeout-minutes: 1\n", "")])

LOG = f"aaa {c.UTC_SINCE} +0000 +0000\nbbb {c.UTC_SINCE - 1} -0700 -0700\n"
expect("commit dates", [], c.date_faults, LOG, [("aaa 1797128822 +0000 +0000", "aaa 1797128822 -0700 +0000"), ("aaa 1797128822 +0000 +0000", "aaa 1797128822 +0000 +0300"), ("+0000 +0000\n", "+0000\n")])

APIS = '{"runs": [{"where": "GitHub runner", "started": 1797128822, "upstream": "1b44a7f", "apis": [{"url": "https://a.example/v1.2.3.4x/19.3.1", "bytes": 1353, "name": "2026-12-13"}]}]}'
expect("API table", [], lambda t: c.apis_faults(t, 1797128822 + 86400), APIS, [
    ("GitHub runner", "a laptop"), ("1797128822", "1796000000"), ("1797128822", "1799000000"), ('"bytes"', '"seen_from": "198.51.100.7", "bytes"'), ('"bytes"', '"seen_from": "2001:db8::1", "bytes"'),
    ('"bytes"', '"seen_from": "[2001:db8::1]", "bytes"'), ('"bytes"', '"seen_from": "a 192.0.2.1:443", "bytes"'), ('"runs": [{', '"runs": [{"where": "x"}, {'), ('"apis": [{"url": "https://a.example/v1.2.3.4x/19.3.1", "bytes": 1353, "name": "2026-12-13"}]', '"apis": []'),
])
LOCK2 = 'name = "rsa"\nversion = "0.9.10"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'
expect("lock reading", ([("x/Cargo.lock", "crates.io", "rsa", "0.9.10")], {"registry+https://github.com/rust-lang/crates.io-index"}), lambda t: c.lock_queries("x/Cargo.lock", t), f"[[package]]\n{LOCK2}", [("0.9.10", "0.9.11"), ("registry+", "git+")])

ALERT = {"dependency": {"manifest_path": "apis/Cargo.lock", "package": {"name": "rsa"}}, "security_advisory": {"ghsa_id": "GHSA-c38w-74pg-36hr", "identifiers": [{"type": "CVE", "value": "CVE-2023-49092"}]}}
VERSIONS = {("apis/Cargo.lock", "rsa"): "0.9.10"}
expect("judged alert", True, lambda t: c.judged(json.loads(t), VERSIONS), json.dumps(ALERT), [("apis/Cargo.lock", "Cargo.lock"), ('"rsa"', '"rsb"'), ("GHSA-c38w-74pg-36hr", "GHSA-xxxx-xxxx-xxxx")])
expect("judged alert, other version", False, lambda t: c.judged(json.loads(t), {("apis/Cargo.lock", "rsa"): "0.9.11"}), json.dumps(ALERT), [])

MANIFEST = 'pqtlsn-sol-wire = { git = "https://github.com/emberian/pqtlsn", rev = "aaa" }\n'
LOCK = 'name = "pqtlsn-sol-wire"\nversion = "0.1.0"\nsource = "git+https://github.com/emberian/pqtlsn?rev=aaa#aaa"\n'
expect("wire crate", {"aaa"}, lambda t: c.wire_commits(*t.split("---\n")), f"{MANIFEST}---\n{LOCK}", [('rev = "aaa"', 'branch = "main"'), ("?rev=aaa", "?branch=main"), ("#aaa", "#bbb"), ("emberian/pqtlsn?", "someone/pqtlsn?")])


def index(script):
    with tempfile.TemporaryDirectory() as d:
        db = sqlite3.connect(f"{d}/i.db")
        db.executescript("CREATE TABLE tx (id INTEGER PRIMARY KEY, ok, log_cut, fee); CREATE TABLE sol_change (tx, account, delta); CREATE TABLE ix (tx, name, units, pos, request); CREATE TABLE request_event (tx, pos, settled, request); INSERT INTO tx VALUES (1, 1, 0, 5), (2, 1, 0, 5), (3, 0, 0, 5); INSERT INTO sol_change VALUES (1, 'P', -9), (1, 'Q', 4), (2, 'P', -5), (3, 'P', -5); INSERT INTO ix VALUES (1, 'SETTLE', 5, 0, 'A'), (2, 'SETTLE', 6, 1, 'B'), (3, 'SETTLE', 7, 0, 'A'); INSERT INTO request_event VALUES (1, 0, 1, 'A'), (2, 1, 1, 'B');" + script)
        db.close()
        return c.index_faults(Path(f"{d}/i.db").read_bytes(), {"transactions": 3}, [{"step": "SETTLE", "count": 2}])


expect("index", [], index, "SELECT 1;", [("SELECT 1", "DELETE FROM ix"), ("SELECT 1", "DELETE FROM tx WHERE id = 3"), ("SELECT 1", "UPDATE ix SET name = 'SEAL' WHERE tx = 1"), ("SELECT 1", "PRAGMA journal_mode = WAL"),
    ("SELECT 1", "DELETE FROM request_event WHERE tx = 1"), ("SELECT 1", "UPDATE request_event SET request = 'B'"), ("SELECT 1", "INSERT INTO request_event VALUES (2, 0, 0, 'B')"),
    ("SELECT 1", "DELETE FROM sol_change WHERE account = 'Q'"), ("SELECT 1", "DELETE FROM sol_change WHERE tx = 3")])

def sentry_index(script):
    with tempfile.TemporaryDirectory() as d:
        db = sqlite3.connect(f"{d}/s.db")
        db.executescript("""CREATE TABLE tx (id INTEGER PRIMARY KEY, ok, program, signature); CREATE TABLE ix (tx, pos, name, accounts);
            INSERT INTO tx VALUES (1, 1, 'S', 'a'), (2, 1, 'S', 'b'), (3, 0, 'S', 'c');
            INSERT INTO ix VALUES (1, 0, 'Record', '{"caller": "A", "request": "R"}'), (2, 0, 'Track', '{"payer": "A"}'), (2, 1, 'Track', '{"payer": "A"}'),
                (3, 0, 'tag 9', '{"account_0": "A"}');""" + script)
        db.close()
        rows = [{"signature": s, "action": a} for s, a in (("a", "Record"), ("b", "Track"), ("b", "Track"), ("c", "tag 9"))]
        return c.sentry_faults(Path(f"{d}/s.db").read_bytes(), {"program": "S", "transactions": 3, "instructions": 4}, rows)


# A failed transaction may hold anything; a successful one must be decoded whole.
expect("sentry index", [], sentry_index, "SELECT 1;", [("SELECT 1", "DELETE FROM ix WHERE tx = 2 AND pos = 1"), ("SELECT 1", "DELETE FROM tx WHERE id = 3"), ("SELECT 1", "PRAGMA journal_mode = WAL"),
    ("SELECT 1", "UPDATE ix SET name = 'tag 7' WHERE tx = 1"), ("SELECT 1", """UPDATE ix SET accounts = '{"caller": "A", "account_6": "B"}' WHERE tx = 1"""),
    ("SELECT 1", "INSERT INTO ix VALUES (1, 1, 'Record', '{}')"), ("SELECT 1", "UPDATE tx SET program = 'T' WHERE id = 2"),
    ("SELECT 1", "UPDATE tx SET signature = 'z' WHERE id = 1"), ("SELECT 1", "UPDATE ix SET name = 'Contradict' WHERE tx = 1")])

DEPLOYMENTS = {"registry sentry": {"program": "9Lr7roZL", "rev": "4b7a520dff", "sha256": "c202b8", "deploy_tx": "4qi7M6Wv"}}
DOC = """| | address | built from | SHA-256 of the `.so` | size |
| registry sentry | [`9Lr7roZL`](https://explorer.solana.com/address/9Lr7roZL?cluster=devnet) | `4b7a520` | `c202b8` | 75,752 B |
| program | deployed by | transaction |
| registry sentry | the same | [4qi7M6Wv…](https://explorer.solana.com/tx/4qi7M6Wv?cluster=devnet) |
"""
expect("DEVNET rows", [], lambda t: c.devnet_faults(t, DEPLOYMENTS), DOC, [("`9Lr7roZL`](https://explorer.solana.com/address/9Lr7roZL?", "`9Lr7roZM`](https://explorer.solana.com/address/9Lr7roZM?"),
    ("`4b7a520`", "`1b44a7f`"), ("`c202b8`", "`51dd05`"), ("4qi7M6Wv…](https://explorer.solana.com/tx/4qi7M6Wv?", "aX1jrVtW…](https://explorer.solana.com/tx/aX1jrVtW?"), ("| registry sentry | [", "| sentry | ["), ("| registry sentry | the same", "| registry sentry, the same")])

# The step that starts from the published index, with a web of our own behind `curl`.
step = next(s["run"] for s in c.yaml.safe_load((ROOT / ".github/workflows/stats.yml").read_text())["jobs"]["build"]["steps"] if s.get("name", "").startswith("Without a cached index"))
OURS = "aQTLjz5u3FJMd2y1qZiMadaHktSoXUfqzrMCMX7cQwS"


def restore(case):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        db = sqlite3.connect(d / "web.db")
        db.executescript("CREATE TABLE tx (id); INSERT INTO tx VALUES (1), (2);")
        db.close()
        digest = c.hashlib.sha256((d / "web.db").read_bytes()).hexdigest()
        code, stats, named = {"ours": (200, f'{{"summary":{{"program":"{OURS}","transactions":2}}}}', digest), "nothing yet": (404, "x", ""), "another's": (200, f'{{"summary":{{"program":"{OURS[:-1]}T","transactions":2}}}}', digest),
                              "down": (503, "x", ""), "empty": (200, "{}", digest), "not JSON": (200, "<html>", digest), "odd program": (200, '{"summary":{"program":"null"}}', digest),
                              "shorter": (200, f'{{"summary":{{"program":"{OURS}","transactions":3}}}}', digest), "other bytes": (200, f'{{"summary":{{"program":"{OURS}","transactions":2}}}}', "0" * 64)}[case]
        (d / "web.stats").write_text(stats)
        (d / "curl").write_text(f'''#!/bin/bash
case "$*" in
  *stats.json*) cp web.stats published.json; printf {code} ;;
  *sha256*) echo "{named}  index.db" ;;
  *index.db*) cp web.db published.db ;;
esac
''')
        (d / "curl").chmod(0o755)
        ran = subprocess.run(["bash", "-e", "-c", step], cwd=d, env={"PATH": f"{d}:{os.environ['PATH']}", "SITE": "https://site", "PROGRAM": OURS}, capture_output=True).returncode
        return "stops" if ran else "goes on from it" if (d / "index.db").exists() else "reads from the start"


for case, want in {"ours": "goes on from it", "nothing yet": "reads from the start", "another's": "reads from the start"}.items():
    expect(f"start from the published index, {case}", want, restore, case, [])
for case in ("down", "empty", "not JSON", "odd program", "shorter", "other bytes"):
    expect(f"start from the published index, {case}", "stops", restore, case, [])

# The same for the registry sentry's index: its own step, its own file, its block in the published summary.
sentry_step = next(s["run"] for s in c.yaml.safe_load((ROOT / ".github/workflows/stats.yml").read_text())["jobs"]["build"]["steps"] if s.get("name", "").startswith("Without a cached sentry index"))
SENTRY = "9Lr7roZLtrFMox8ryiiAb8Zm9VQdgejm9E76hBgGQq1P"


def restore_sentry(case):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        db = sqlite3.connect(d / "web.db")
        db.executescript("CREATE TABLE tx (id); INSERT INTO tx VALUES (1), (2);")
        db.close()
        digest = c.hashlib.sha256((d / "web.db").read_bytes()).hexdigest()
        block = lambda program, n: f'{{"summary":{{"program":"{OURS}","sentry":{{"program":"{program}","transactions":{n}}}}}}}'
        code, stats, named = {"ours": (200, block(SENTRY, 2), digest), "nothing yet": (404, "x", ""), "none published": (200, f'{{"summary":{{"program":"{OURS}"}}}}', digest),
                              "another's": (200, block(SENTRY[:-1] + "Q", 2), digest), "down": (503, "x", ""), "not JSON": (200, "<html>", digest),
                              "shorter": (200, block(SENTRY, 3), digest), "other bytes": (200, block(SENTRY, 2), "0" * 64)}[case]
        (d / "web.stats").write_text(stats)
        (d / "curl").write_text(f'''#!/bin/bash
case "$*" in
  *stats.json*) cp web.stats published.json; printf {code} ;;
  *sha256*) echo "{named}  sentry.db" ;;
  *sentry.db*) cp web.db published-sentry.db ;;
esac
''')
        (d / "curl").chmod(0o755)
        ran = subprocess.run(["bash", "-e", "-c", sentry_step], cwd=d, env={"PATH": f"{d}:{os.environ['PATH']}", "SITE": "https://site", "SENTRY": SENTRY}, capture_output=True).returncode
        return "stops" if ran else "goes on from it" if (d / "sentry.db").exists() else "reads from the start"


for case, want in {"ours": "goes on from it", "nothing yet": "reads from the start", "none published": "reads from the start", "another's": "reads from the start"}.items():
    expect(f"start from the published sentry index, {case}", want, restore_sentry, case, [])
for case in ("down", "not JSON", "shorter", "other bytes"):
    expect(f"start from the published sentry index, {case}", "stops", restore_sentry, case, [])

print("all noticed" if not failed else f"{failed} failed")
sys.exit(bool(failed))
