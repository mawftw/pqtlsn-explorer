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

# What the site publishes, the indexes included, is held to the commit hooks' patterns. The samples are built at run time, so
# this file holds none of them; an address set aside for documentation is no one's, for the hooks and the site alike.
d, s = ".", "\\"
SAMPLES = ["gh" + "p_" + "a1B2" * 9, "-----BEGIN " + "PRIVATE KEY-----", "/ho" + "me/someone/x", "C:" + s + "Users" + s + "someone" + s + "x", d.join(["81", "64", "12", "7"])]


def db_with(text):
    with tempfile.TemporaryDirectory() as t:
        db = sqlite3.connect(f"{t}/i.db")
        db.executescript("CREATE TABLE ix (fields TEXT);")
        db.execute("INSERT INTO ix VALUES (?)", (text,))
        db.commit()
        db.close()
        return Path(f"{t}/i.db").read_bytes()


HERE = '{"url": "https://a.example/HERE", "from": "192.0.2.17"}'
expect("site privacy, the page", [], lambda t: c.site_faults({"/": f"<html><body><p>{t}</p></body></html>"}), HERE, [("HERE", x) for x in SAMPLES])
expect("site privacy, an index", [], lambda t: c.site_faults({"index.db": db_with(t)}), HERE, [("HERE", x) for x in SAMPLES])
expect("site privacy, a data file", [], lambda t: c.site_faults({"stats.json": t}), HERE, [("HERE", x) for x in SAMPLES])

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

# An index that does not open read-only is a finding, not a crash: one that is no database at all, and a WAL one on a
# build that cannot open WAL read-only (macOS's: its open fails with "unable to open database file", as here).
expect("an index that is no database", ["does not open read-only"], lambda t: c.index_faults(t.encode(), {"transactions": 3}, []), "not a database " * 100, [])


def wal_where_it_does_not_open(script):
    real = c.sqlite3.connect
    def refuse(target, *a, **k):
        if "mode=ro" in str(target):
            raise c.sqlite3.OperationalError("unable to open database file")
        return real(target, *a, **k)
    c.sqlite3.connect = refuse
    try:
        return index(script)
    finally:
        c.sqlite3.connect = real


expect("a WAL index where WAL does not open read-only", ["in WAL mode: does not open read-only alone", "does not open read-only"], wal_where_it_does_not_open, "PRAGMA journal_mode = WAL;", [])


def own_index(script):
    with tempfile.TemporaryDirectory() as d:
        db = sqlite3.connect(f"{d}/s.db")
        db.executescript("""CREATE TABLE tx (id INTEGER PRIMARY KEY, ok, program, signature); CREATE TABLE ix (tx, pos, name, accounts, fields);
            INSERT INTO tx VALUES (1, 1, 'S', 'a'), (2, 1, 'S', 'b'), (3, 0, 'S', 'c');
            INSERT INTO ix VALUES (1, 0, 'Record', '{"caller": "A", "request": "R"}', '{"at": {"index": 0, "n": 1}}'), (2, 0, 'Track', '{"payer": "A"}', NULL),
                (2, 1, 'Track', '{"payer": "A"}', NULL), (3, 0, 'tag 9', '{"account_0": "A"}', '{}');""" + script)
        db.close()
        rows = [{"signature": s, "action": a} for s, a in (("a", "Record"), ("b", "Track"), ("b", "Track"), ("c", "tag 9"))]
        return c.program_index_faults(Path(f"{d}/s.db").read_bytes(), {"program": "S", "transactions": 3, "instructions": 4}, rows, ("Record", "Contradict"))


# The index of a program built on sol-pqtlsn (the sentry's, the lockfile attestation's): a failed transaction may hold
# anything; a successful one must be decoded whole, its data fields included.
expect("own index", [], own_index, "SELECT 1;", [("SELECT 1", "UPDATE ix SET fields = '{}' WHERE tx = 1"), ("SELECT 1", "DELETE FROM ix WHERE tx = 2 AND pos = 1"), ("SELECT 1", "DELETE FROM tx WHERE id = 3"), ("SELECT 1", "PRAGMA journal_mode = WAL"),
    ("SELECT 1", "UPDATE ix SET name = 'tag 7' WHERE tx = 1"), ("SELECT 1", """UPDATE ix SET accounts = '{"caller": "A", "account_6": "B"}' WHERE tx = 1"""),
    ("SELECT 1", "INSERT INTO ix VALUES (1, 1, 'Record', '{}', NULL)"), ("SELECT 1", "UPDATE tx SET program = 'T' WHERE id = 2"),
    ("SELECT 1", "UPDATE tx SET signature = 'z' WHERE id = 1"), ("SELECT 1", "UPDATE ix SET name = 'Contradict' WHERE tx = 1"),
    ("SELECT 1", "UPDATE ix SET fields = NULL WHERE tx = 1"), ("SELECT 1", """UPDATE ix SET fields = '{"at": {"index": 3, "n": 1}}' WHERE tx = 1"""),
    ("SELECT 1", """UPDATE ix SET fields = '{"at": {"index": 0}}' WHERE tx = 1""")])

DEPLOYMENTS = {"registry sentry": {"program": "9Lr7roZL", "rev": "4b7a520dff", "sha256": "c202b8", "deploy_tx": "4qi7M6Wv"}}
DOC = """| | address | built from | SHA-256 of the `.so` | size |
| registry sentry | [`9Lr7roZL`](https://explorer.solana.com/address/9Lr7roZL?cluster=devnet) | `4b7a520` | `c202b8` | 75,752 B |
| program | deployed by | transaction |
| registry sentry | the same | [4qi7M6Wv…](https://explorer.solana.com/tx/4qi7M6Wv?cluster=devnet) |
"""
expect("DEVNET rows", [], lambda t: c.devnet_faults(t, DEPLOYMENTS), DOC, [("`9Lr7roZL`](https://explorer.solana.com/address/9Lr7roZL?", "`9Lr7roZM`](https://explorer.solana.com/address/9Lr7roZM?"),
    ("`4b7a520`", "`1b44a7f`"), ("`c202b8`", "`51dd05`"), ("4qi7M6Wv…](https://explorer.solana.com/tx/4qi7M6Wv?", "aX1jrVtW…](https://explorer.solana.com/tx/aX1jrVtW?"), ("| registry sentry | [", "| sentry | ["), ("| registry sentry | the same", "| registry sentry, the same")])

# A published index recounted against the chain, here two recorded devnet transactions (the indexer's own fixtures) behind
# a recorded RPC. The index changed and its SHA-256 published anew must not pass: that hash comes from the same site.
OLD = "aQTLjz5u3FJMd2y1qZiMadaHktSoXUfqzrMCMX7cQwS"
FIX = [json.loads((ROOT / f"indexer/tests/fixtures/{n}.json").read_text()) for n in ("settle", "failed")]
LATER = {"signature": "5" * 88, "slot": FIX[0]["slot"] + 1}  # after the index's last slot: not yet its to hold


def recorded(method, params):
    if method == "getSignaturesForAddress":
        return [LATER] + [{"signature": t["transaction"]["signatures"][0], "slot": t["slot"], "transactionIndex": t["transactionIndex"]} for t in FIX]
    return next(t for t in FIX if t["transaction"]["signatures"][0] == params[0])


MINT, ASKED = "BZJ9BuNDntUS6Kg5pDkA9y2UDeuHyvMbw7YXsF9QMeBB", "hMaJVDnZJKc7JuQ6RXDQY4Ba4kptyoy4fZteo2TZT5n"
UNANSWERED = "unanswered: the server answered, but not the question asked"
PAGE = {"requests": [{"request": ASKED, "outcome": UNANSWERED}], "outcomes": [{"outcome": UNANSWERED, "requests": 1}]}


def recounted(script, page=PAGE):
    with tempfile.TemporaryDirectory() as d:
        db = sqlite3.connect(f"{d}/i.db")
        db.executescript(f"""CREATE TABLE tx (id INTEGER PRIMARY KEY, signature, slot, ok, fee); CREATE TABLE ix (tx, pos, tag, name);
            CREATE TABLE token_change (tx, account, mint, delta); CREATE TABLE sol_change (tx, account, delta); CREATE TABLE request_event (tx, pos, settled, state, code, request);
            INSERT INTO tx VALUES (1, '{FIX[0]["transaction"]["signatures"][0]}', {FIX[0]["slot"]}, 1, 5000), (2, '{FIX[1]["transaction"]["signatures"][0]}', {FIX[1]["slot"]}, 0, 5000);
            INSERT INTO ix VALUES (1, 0, 12, 'SETTLE');
            INSERT INTO token_change VALUES (1, '3nc3xPn1fws6Q5gyP9PWujVVa1TYgeKQ9keRfKBiJsRR', '{MINT}', -286230000), (1, '79aKMZQ3dj4nV6m4ru9Hi9ERnE2tEzn2M2QSoTzS4vL6', '{MINT}', 9120000),
                (1, 'BwwD89eQpZofoX36FxLjqY1ZLkoa8sqxjbYZ6E1ALVuG', '{MINT}', 186910000), (1, 'GrAtjm8G5L6JEbRVWJhVif9nNayfHw617591RfZZDD4P', '{MINT}', 90200000);
            INSERT INTO sol_change VALUES (1, '9jCYhUZSQg3PJha4Bh5r9QgfcdNiLquG2s3R5oFuYZcn', -5000), (2, '4L2m9w6m5QmNZv3XgRKiNKLBgNXPXQYv8pZfmeKBRwBo', -5000);
            INSERT INTO request_event VALUES (1, 0, 1, 5, 46, '{ASKED}');""" + script)
        db.close()
        raw = Path(f"{d}/i.db").read_bytes()
    # Only the file is given: a SHA-256 published anew beside it would name it whatever was changed.
    return c.recount_faults(raw, OLD, recorded, json.loads((ROOT / "indexer/layouts.json").read_text())["tags"], page)


expect("recount", [], recounted, "SELECT 1;", [("SELECT 1", x) for x in (
    "UPDATE request_event SET code = code + 1", "UPDATE request_event SET state = 4", "DELETE FROM request_event", f"INSERT INTO request_event VALUES (1, 0, 0, 5, 46, '{ASKED}')",
    "UPDATE token_change SET delta = delta * 10", "DELETE FROM token_change WHERE delta < 0", "UPDATE sol_change SET delta = delta * 10", "DELETE FROM sol_change WHERE tx = 2",
    "UPDATE tx SET ok = 1", "UPDATE tx SET fee = 50000 WHERE id = 1", "DELETE FROM tx WHERE id = 2", "INSERT INTO tx VALUES (3, 'x', 1, 1, 5000)", f"UPDATE tx SET slot = {FIX[0]['slot'] + 1} WHERE id = 1",
    "UPDATE ix SET tag = 13, name = 'CLOSE_REQUEST'", "UPDATE ix SET name = 'CLOSE_REQUEST'", "UPDATE ix SET name = 'tag 12'", "DELETE FROM ix", "INSERT INTO ix VALUES (2, 0, 12, 'SETTLE')")])
expect("recount, the page's outcomes", [], lambda t: recounted("SELECT 1;", json.loads(t)), json.dumps(PAGE), [
    (f'"outcome": "{UNANSWERED}"}}]', '"outcome": "fulfilled: the server\'s response answered every query"}]'), (UNANSWERED, "expired: no committed response"),
    ('"requests": 1', '"requests": 2'), (ASKED, "x" + ASKED[1:]), (f'"requests": [{{"request": "{ASKED}", "outcome": "{UNANSWERED}"}}]', '"requests": []')])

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

# The same for the indexes of the registry sentry and the lockfile attestation: each its own step, its own file, its block in
# the published summary.
SENTRY = "9Lr7roZLtrFMox8ryiiAb8Zm9VQdgejm9E76hBgGQq1P"
LOCKFILE = "3APsKsVfativarp96qeeGXC9GBB9A72pJfcVNQgXSnYX"


def restore_own(case, step_name, key, var, program, file):
    step = next(s["run"] for s in c.yaml.safe_load((ROOT / ".github/workflows/stats.yml").read_text())["jobs"]["build"]["steps"] if s.get("name", "").startswith(step_name))
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        db = sqlite3.connect(d / "web.db")
        db.executescript("CREATE TABLE tx (id); INSERT INTO tx VALUES (1), (2);")
        db.close()
        digest = c.hashlib.sha256((d / "web.db").read_bytes()).hexdigest()
        block = lambda program, n: f'{{"summary":{{"program":"{OURS}","{key}":{{"program":"{program}","transactions":{n}}}}}}}'
        # Another program's block alone: the sentry's where the lockfile attestation's is looked for, and the other way.
        other = "lockfile" if key == "sentry" else "sentry"
        code, stats, named = {"ours": (200, block(program, 2), digest), "nothing yet": (404, "x", ""), "none published": (200, f'{{"summary":{{"program":"{OURS}"}}}}', digest),
                              "another's": (200, block(program[:-1] + "Q", 2), digest), "the other's block only": (200, block(program, 2).replace(f'"{key}"', f'"{other}"'), digest),
                              "down": (503, "x", ""), "not JSON": (200, "<html>", digest),
                              "shorter": (200, block(program, 3), digest), "other bytes": (200, block(program, 2), "0" * 64)}[case]
        (d / "web.stats").write_text(stats)
        (d / "curl").write_text(f'''#!/bin/bash
case "$*" in
  *stats.json*) cp web.stats published.json; printf {code} ;;
  *sha256*) echo "{named}  {file}" ;;
  *{file}*) cp web.db published-{file} ;;
esac
''')
        (d / "curl").chmod(0o755)
        ran = subprocess.run(["bash", "-e", "-c", step], cwd=d, env={"PATH": f"{d}:{os.environ['PATH']}", "SITE": "https://site", var: program}, capture_output=True).returncode
        return "stops" if ran else "goes on from it" if (d / file).exists() else "reads from the start"


for label, args in {"sentry": ("Without a cached sentry index", "sentry", "SENTRY", SENTRY, "sentry.db"),
                    "lockfile": ("Without a cached lockfile index", "lockfile", "LOCKFILE", LOCKFILE, "lockfile.db")}.items():
    for case, want in {"ours": "goes on from it", "nothing yet": "reads from the start", "none published": "reads from the start", "another's": "reads from the start",
                       "the other's block only": "reads from the start"}.items():
        expect(f"start from the published {label} index, {case}", want, lambda case: restore_own(case, *args), case, [])
    for case in ("down", "not JSON", "shorter", "other bytes"):
        expect(f"start from the published {label} index, {case}", "stops", lambda case: restore_own(case, *args), case, [])

# The step that refuses to publish fewer transactions of a program than the page shows.
grow_step = next(s["run"] for s in c.yaml.safe_load((ROOT / ".github/workflows/stats.yml").read_text())["jobs"]["build"]["steps"] if s.get("name", "").startswith("Never publish fewer"))


def grow(case):
    page = lambda b, s, l: json.dumps({"summary": {"program": "B", "transactions": b, "sentry": {"program": "S", "transactions": s}, "lockfile": {"program": "L", "transactions": l}}})
    code, published = {"same": (200, page(86, 24, 14)), "more now": (200, page(80, 20, 10)), "nothing yet": (404, "x"), "down": (503, "x"),
                       "base shorter": (200, page(87, 24, 14)), "sentry shorter": (200, page(86, 25, 14)), "lockfile shorter": (200, page(86, 24, 15)),
                       "another program": (200, page(86, 24, 14).replace('"L"', '"M"').replace("14}", "99}")), "none published": (200, '{"summary": {"program": "B", "transactions": 86}}')}[case]
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "web/public").mkdir(parents=True)
        (d / "web/public/stats.json").write_text(page(86, 24, 14))
        (d / "web.stats").write_text(published)
        (d / "curl").write_text(f'#!/bin/bash\ncp web.stats published.json; printf {code}\n')
        (d / "curl").chmod(0o755)
        ran = subprocess.run(["bash", "-e", "-c", grow_step], cwd=d, env={"PATH": f"{d}:{os.environ['PATH']}", "SITE": "https://site"}, capture_output=True).returncode
        return "stops" if ran else "publishes"


for case in ("same", "more now", "nothing yet", "another program", "none published"):
    expect(f"publish only more, {case}", "publishes", grow, case, [])
for case in ("down", "base shorter", "sentry shorter", "lockfile shorter"):
    expect(f"publish only more, {case}", "stops", grow, case, [])

# The step that scans every file about to be published, the way the security check scans the site.
steps = c.yaml.safe_load((ROOT / ".github/workflows/stats.yml").read_text())["jobs"]["build"]["steps"]
names = [s.get("name", s.get("uses", "")) for s in steps]
scan_at = next((i for i, n in enumerate(names) if n.startswith("Refuse to publish a secret")), len(names))
expect("the privacy scan comes before the page is uploaded", True, lambda _: scan_at < next(i for i, n in enumerate(names) if n.startswith("actions/upload-pages-artifact")), "", [])


def publish(text, where="built"):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "web/dist/assets").mkdir(parents=True)
        (d / "scripts").symlink_to(ROOT / "scripts")
        (d / "web/dist/index.html").write_text("<p>x</p>")
        (d / "web/dist/assets/a.js").write_text(f"let a = {text!r}" if where == "built" else "let a = 1")
        (d / "web/dist/index.db").write_bytes(db_with(text if where == "chain" else "x"))
        (d / "web/dist/stats.json").write_text(text if where == "chain" else "{}")
        # With no such step, everything is published.
        ran = subprocess.run(["bash", "-e", "-c", steps[scan_at]["run"]], cwd=d, capture_output=True).returncode if scan_at < len(steps) else 0
        return "stops" if ran else "publishes"


expect("publish only what passes the privacy scan", "publishes", publish, HERE, [("HERE", x) for x in SAMPLES])
# Chain data, which anyone can write, never stops publishing (security-check.py's `data` reports it).
for i, x in enumerate(SAMPLES):
    expect(f"chain data does not stop publishing, sample {i}", "publishes", lambda t: publish(t, "chain"), x, [])

# The seat's server, from the facts its read-only script prints: a sound server, then each thing that must not pass.
SERVER = """sshd.passwordauthentication no
sshd.kbdinteractiveauthentication no
sshd.permitrootlogin no
sshd.pubkeyauthentication yes
sshd.allowusers ops
sshd.x11forwarding no
sshd.allowtcpforwarding no
sshd.allowagentforwarding no
sshd.allowstreamlocalforwarding no
sshd.permittunnel no
sshd.maxauthtries 3
ufw.status active
ufw.default deny (incoming), allow (outgoing), disabled (routed)
ufw.allow 22/tcp
ufw.allow 47910/tcp
listen udp/68
listen tcp/22
shell.seat /usr/sbin/nologin
shell.seat-signer /usr/sbin/nologin
shell.seat-watch /usr/sbin/nologin
signer.home 700 seat-signer
watch.home 700 seat-watch
payer 600 seat
upgrades.periodic 1
upgrades.unit enabled
needrestart.seat yes
bin./usr/local/bin/pqtlsn cfd095a755949bf9ba816b03d438916380cd00e8e8e60237b59a9ab4debacf88
bin./usr/local/bin/pqtlsn-sol 3f625ef825844973a8c2b9f805b7d097b6fb5e065de381b404cefe185e7619ec
unit.pqtlsn-seat seat inactive enabled
unit.pqtlsn-seat-signer seat-signer inactive enabled
unit.pqtlsn-seat-watch seat-watch active enabled
group.seat-sock seat,seat-signer
timer.pqtlsn-seat-host active enabled
lib./usr/local/lib/pqtlsn/mask.sed 91da48cab5f8c11a1a742f27be31669bfe4ce4dd03fc6605e30fa42b2f9aea6e
lib./usr/local/lib/pqtlsn/seat-host-check b22a517acf624c3f11910fb674f56b0486166edc7a060878f76dd1140074181b
lib./usr/local/lib/pqtlsn/seat-watch-note 706acbab975eadc6c5fc8548e9263d380f0e945c7f0f81ce88ab362674bfdfa0
lib./usr/local/lib/pqtlsn/seat-watch-run 282c3f8c0866cd6185edb765839df79d0b09a89ca94797503c4a9c68f9705304
watch.log 640 seat-watch
watch.last
watch.addresses 0
"""
expect("seat server", [], lambda t: c.server_faults(c.seat_facts(t), True), SERVER, [
    ("passwordauthentication no", "passwordauthentication yes"), ("kbdinteractiveauthentication no", "kbdinteractiveauthentication yes"),
    ("permitrootlogin no", "permitrootlogin prohibit-password"), ("allowusers ops", "allowusers ops seat"), ("x11forwarding no", "x11forwarding yes"),
    ("allowtcpforwarding no", "allowtcpforwarding yes"), ("allowagentforwarding no", "allowagentforwarding yes"), ("permittunnel no", "permittunnel yes"),
    ("allowstreamlocalforwarding no", "allowstreamlocalforwarding all"), ("maxauthtries 3", "maxauthtries 6"), ("sshd.pubkeyauthentication yes\n", ""),
    ("ufw.status active", "ufw.status inactive"), ("deny (incoming)", "allow (incoming)"), ("ufw.allow 47910/tcp", "ufw.allow 47910/tcp\nufw.allow 8080/tcp"),
    ("ufw.allow 22/tcp\n", ""), ("listen tcp/22", "listen tcp/22\nlisten tcp/5432"), ("listen udp/68", "listen udp/53"),
    ("shell.seat /usr/sbin/nologin", "shell.seat /bin/bash"), ("shell.seat-signer /usr/sbin/nologin\n", ""),
    ("signer.home 700 seat-signer", "signer.home 750 seat-signer"), ("signer.home 700 seat-signer", "signer.home 700 seat"),
    ("payer 600 seat", "payer 600 seat\nsigner.loose file"), ("payer 600 seat", "payer 600 seat\nsigner.readable_by_seat x"),
    ("payer 600 seat", "payer 644 seat"), ("payer 600 seat", "payer 600 seat\npayer.readable_by_signer x"), ("payer 600 seat\n", ""),
    ("upgrades.periodic 1", "upgrades.periodic 0"), ("upgrades.unit enabled", "upgrades.unit disabled"), ("needrestart.seat yes\n", ""),
    ("cfd095a755949bf9", "cfd095a755949bf8"), ("bin./usr/local/bin/pqtlsn-sol 3f6", "bin./usr/local/bin/pqtlsn-sol 0f6"),
    ("unit.pqtlsn-seat seat inactive", "unit.pqtlsn-seat root inactive"), ("unit.pqtlsn-seat-signer seat-signer", "unit.pqtlsn-seat-signer seat"),
    ("unit.pqtlsn-seat seat inactive", "unit.pqtlsn-seat seat active"), ("group.seat-sock seat,seat-signer", "group.seat-sock seat,seat-signer,ops"),
    ("group.seat-sock seat,seat-signer", "group.seat-sock seat"), ("group.seat-sock seat,seat-signer\n", ""),
    ("shell.seat-watch /usr/sbin/nologin", "shell.seat-watch /bin/sh"), ("watch.home 700 seat-watch", "watch.home 755 seat-watch"),
    ("watch.home 700 seat-watch\n", ""), ("watch.log 640 seat-watch", "watch.log 640 seat-watch\nwatch.keypair x"),
    ("watch.log 640 seat-watch", "watch.log 640 seat-watch\npayer.readable_by_watch x"), ("watch.log 640 seat-watch", "watch.log 640 seat-watch\nsigner.readable_by_watch x"),
    ("unit.pqtlsn-seat seat inactive enabled", "unit.pqtlsn-seat seat inactive disabled"), ("unit.pqtlsn-seat-signer seat-signer inactive enabled", "unit.pqtlsn-seat-signer seat-signer inactive disabled"),
    ("unit.pqtlsn-seat-watch seat-watch active enabled", "unit.pqtlsn-seat-watch seat-watch inactive enabled"), ("unit.pqtlsn-seat-watch seat-watch active enabled", "unit.pqtlsn-seat-watch seat active enabled"),
    ("unit.pqtlsn-seat-watch seat-watch active enabled", "unit.pqtlsn-seat-watch seat-watch active disabled"), ("unit.pqtlsn-seat-watch seat-watch active enabled\n", ""),
    ("timer.pqtlsn-seat-host active enabled", "timer.pqtlsn-seat-host inactive enabled"), ("timer.pqtlsn-seat-host active enabled\n", ""),
    ("mask.sed 91da", "mask.sed 81da"), ("lib./usr/local/lib/pqtlsn/seat-watch-run 282c3f8c0866cd6185edb765839df79d0b09a89ca94797503c4a9c68f9705304\n", ""),
    ("watch.log 640 seat-watch", "watch.log 640 seat-watch\nlib./usr/local/lib/pqtlsn/extra 00"), ("watch.log 640 seat-watch", "watch.log 640 seat-watch\nlib.loose x"),
    ("watch.log 640 seat-watch", "watch.log 644 seat-watch"), ("watch.log 640 seat-watch", "watch.log  "), ("watch.addresses 0", "watch.addresses 2"), ("watch.addresses 0\n", "")])
UP = SERVER.replace("seat-signer inactive", "seat-signer active") + "socket 660 seat-signer seat-sock\n"
expect("seat server, the signer running", [], lambda t: c.server_faults(c.seat_facts(t), True), UP, [
    ("socket 660 seat-signer seat-sock", "socket 600 seat-signer seat-signer"), ("socket 660 seat-signer seat-sock", "socket 666 seat-signer seat-sock"),
    ("socket 660 seat-signer seat-sock", "socket 660 seat-signer ops"), ("socket 660 seat-signer seat-sock\n", "")])
expect("seat server running, answering its port", [], lambda t: c.server_faults(c.seat_facts(t), True), SERVER.replace("unit.pqtlsn-seat seat inactive", "unit.pqtlsn-seat seat active") + "listen tcp/47910\n", [])
expect("seat server, a login without a key", [], lambda t: c.server_faults(c.seat_facts(t), t == SERVER), SERVER, [("ops", "ops ")])

print("all noticed" if not failed else f"{failed} failed")
sys.exit(bool(failed))
