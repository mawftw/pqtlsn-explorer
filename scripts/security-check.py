#!/usr/bin/env python3
"""Is the project still safe and alive? Read-only: prints one line per check and changes nothing.

    scripts/security-check.py        exit 0: all fine; 1: something needs a look

Needs `gh`, logged in as the repository's owner, and Python's `yaml`. Checks GitHub's protections and alerts, who and what
has access, what outsiders sent, the workflows, the published pages and data, the program on devnet
against the build our decoder is for, this checkout (secrets, hooks, who committed), the devnet seat's server where
this machine reaches it, and known advisories for every crate and npm package in the lock files (asked of osv.dev by public package name and version).

It grows with the project: workflows, lock files and published pages are found, not listed, and
`coverage` reports a part of the repository that nobody has thought about here yet. A change that
adds such a part adds its checks, and its entry in PARTS, in the same commit.
"""
import base64, hashlib, importlib.util, ipaddress, json, os, random, re, sqlite3, subprocess, sys, tempfile, time, urllib.error, urllib.parse, urllib.request
from collections import Counter
from html.parser import HTMLParser
from pathlib import Path

import yaml

_spec = importlib.util.spec_from_file_location("privacy", Path(__file__).resolve().parent.parent / ".githooks/privacy.py")
privacy = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(privacy)
_spec = importlib.util.spec_from_file_location("scan_published", Path(__file__).resolve().parent / "scan-published.py")
scan_published = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(scan_published)

REPO = "mawftw/pqtlsn-explorer"
OWNER = REPO.split("/")[0]
SITE = "https://mawftw.github.io/pqtlsn-explorer"
ROOT = Path(__file__).resolve().parent.parent
# The top-level folders whose risks this script and the tests cover.
PARTS = {".claude", ".githooks", ".github", "apis", "docs", "indexer", "scripts", "web"}
# Files that bring in other people's code; only the first two kinds are read by `advisories`.
LOCKS = ("Cargo.lock", "package-lock.json")
# Advisories read and judged, each for the one lock file where we judged it: in apis/Cargo.lock they reach only upstream's
# notary crates, which our part of the API measurement uses to verify public signatures and nothing else. The same advisory
# in another lock, another version or another advisory is reported again.
KNOWN = {
    ("apis/Cargo.lock", "rsa", "0.9.10", "RUSTSEC-2023-0071"): "timing of a private-key operation; only public keys are used",
    ("apis/Cargo.lock", "rsa", "0.9.10", "GHSA-c38w-74pg-36hr"): "the same advisory as RUSTSEC-2023-0071",
    ("apis/Cargo.lock", "crypto-bigint", "0.5.5", "RUSTSEC-2026-0387"): "timing on secret integers; only public signatures are verified",
    ("Cargo.lock", "crypto-bigint", "0.5.5", "RUSTSEC-2026-0387"): "timing on secret integers; it comes with upstream's sentry crate (p256 in pqtlsn-attest), and the indexer only decodes: no secret is used",
    ("apis/Cargo.lock", "curve25519-dalek", "4.1.3", "RUSTSEC-2026-0620"): "AVX-512 arithmetic in Ed25519 verification of a server's signature",
    ("apis/Cargo.lock", "fips204", "0.4.6", "RUSTSEC-2026-0682"): "a possible overflow in ML-DSA verification under an attacker-chosen key, no triggering input known; Receipt::verify checks the seat signatures under the keys the receipt carries, which here `pqtlsn notarize` made in the same process on the runner (notarize.rs:696 at 4b7a520)",
    # Upstream's command line client, as the weekly job builds it: the same crates, used by pqtlsn-tls the same way (sigalgs.rs
    # verifies a server's RSA, ECDSA and Ed25519 signatures; no private key of these kinds is made).
    ("upstream 4b7a520 Cargo.lock", "rsa", "0.9.10", "RUSTSEC-2023-0071"): "timing of a private-key operation; only public keys are used",
    ("upstream 4b7a520 Cargo.lock", "rsa", "0.9.10", "GHSA-c38w-74pg-36hr"): "the same advisory as RUSTSEC-2023-0071",
    ("upstream 4b7a520 Cargo.lock", "crypto-bigint", "0.5.5", "RUSTSEC-2026-0387"): "timing on secret integers; only public signatures are verified",
    ("upstream 4b7a520 Cargo.lock", "curve25519-dalek", "4.1.3", "RUSTSEC-2026-0620"): "AVX-512 arithmetic in Ed25519 verification of a server's signature",
    ("upstream 4b7a520 Cargo.lock", "fips204", "0.4.6", "RUSTSEC-2026-0682"): "a possible overflow in ML-DSA verification under an attacker-chosen key, no triggering input known; the weekly job runs only probe and notarize, and notarize verifies seat keys it made itself (notarize.rs:696)",
}
OTHER_DEPS = r"(yarn\.lock|pnpm-lock\.yaml|bun\.lockb?|requirements.*\.txt|pyproject\.toml|uv\.lock|go\.mod|Gemfile|Dockerfile.*|(docker-)?compose.*\.ya?ml|\.gitmodules)"
TRACKED = subprocess.run(["git", "-C", str(ROOT), "ls-files"], capture_output=True, text=True, check=True).stdout.splitlines()
bad = 0


def check(name, ok, detail=""):
    global bad
    bad += not ok
    print(f"{'ok  ' if ok else 'LOOK'}  {name}{': ' + str(detail) if detail else ''}")


def gh(path, paginate=False):
    """A GitHub API answer; None for 404. Any other failure is raised: not knowing is not fine."""
    p = subprocess.run(["gh", "api", f"repos/{REPO}{path}"] + (["--paginate"] if paginate else []), capture_output=True, text=True)
    if p.returncode:
        if "HTTP 404" in p.stderr:
            return None
        raise RuntimeError(p.stderr.strip().split("\n")[0][:200])
    pages = documents(p.stdout)
    return [x for page in pages for x in page] if paginate else (pages or [{}])[0]


def documents(text):
    """The JSON documents in `text`, one after another: a list that has several pages comes as several lists."""
    out, at = [], 0
    while text[at:].strip():
        at += len(text[at:]) - len(text[at:].lstrip())
        d, at = json.JSONDecoder().raw_decode(text, at)
        out.append(d)
    return out


class Page(HTMLParser):
    """What a browser would act on in a page: not what stands in a comment."""

    def __init__(self, html):
        super().__init__()
        self.policy, self.loads, self.entry, self.inline = {}, [], [], False
        self.feed(html)

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "meta" and (a.get("http-equiv") or "").lower() == "content-security-policy" and not self.loads:
            self.policy = {p.split()[0]: " ".join(p.split()[1:]) for p in (a.get("content") or "").split(";") if p.strip()}
        address = a.get("src") or (a.get("href") if tag == "link" else None)
        if tag in ("script", "link", "img", "iframe") and address:
            self.loads.append(address)
        if tag == "script":
            self.inline |= not a.get("src")
            self.entry += [a["src"]] if a.get("src") and a.get("type") == "module" else []


def page_faults(html):
    """What a published page allows that it should not (anything from another site, code written into it), or lacks."""
    page = Page(html)
    faults = [f"the policy does not say {k} 'none'" for k in ("default-src", "base-uri", "form-action") if page.policy.get(k) != "'none'"]
    faults += [f"{k} {v}" for k, v in page.policy.items() if v not in ("'none'", "'self'")]
    faults += ["a script written into the page"] * page.inline + ["no script of its own: it would show nothing"] * (not page.entry)
    return faults + [x for x in page.loads if re.match(r"\s*(\w+:|//)", x)]


def site_faults(published):
    """Secrets and personal data in what the site publishes ({name: text or bytes}), by the commit hooks' own patterns."""
    return scan_published.findings(published)


def workflow_faults(text):
    """What a workflow file does that ours must not."""
    w = yaml.safe_load(text)
    on, steps = w.get(True, w.get("on")), [s for j in w["jobs"].values() for s in j.get("steps", [])]
    faults = [f"job {n} has no time limit" for n, j in w["jobs"].items() if "timeout-minutes" not in j]
    faults += [f"{u} is not pinned to a commit" for u in [s["uses"] for s in steps if "uses" in s] + [j["uses"] for j in w["jobs"].values() if "uses" in j] if not re.search(r"@[0-9a-f]{40}$", u)]
    faults += ["does not start from a read-only token"] * (w.get("permissions") != {"contents": "read"})
    faults += ["a checkout leaves its token behind" for s in steps if s.get("uses", "").startswith("actions/checkout@") and (s.get("with") or {}).get("persist-credentials") is not False]
    faults += [f"runs on {e}: an outsider's code with our rights" for e in ("pull_request_target", "workflow_run") if e in on]
    faults += ["uses a secret"] * ("secrets." in text)
    for line in "\n".join(s.get("run", "") for s in steps).splitlines():
        if re.search(r"\bnpm\s+(ci|i|install)\b", line.split("#")[0]) and "--ignore-scripts" not in line.split("#")[0]:
            faults.append(f"runs npm's install scripts: {line.strip()}")
    return faults


def open_read_only(path, raw):
    """(the database at `path` opened read-only, or None; what is wrong with opening it). Whether it is in WAL mode is read
    from its header (bytes 18-19, 2 for WAL), not asked of SQLite: some builds (macOS) cannot open a WAL database read-only
    at all, others can, and the finding must be the same on both. One that does not open is a finding, never a crash."""
    faults = ["in WAL mode: does not open read-only alone"] * (raw[:16] == b"SQLite format 3\x00" and 2 in raw[18:20])
    try:
        db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
        faults += ["not sound"] * (db.execute("PRAGMA integrity_check").fetchone()[0] != "ok")
    except sqlite3.Error:
        return None, faults + ["does not open read-only"]
    return db, faults


def index_faults(raw, summary, steps):
    """What is wrong with a published index, given the numbers published beside it."""
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "index.db").write_bytes(raw)
        db, faults = open_read_only(f"{d}/index.db", raw)
        if db is None:
            return faults
        n = db.execute("SELECT COUNT(*) FROM tx").fetchone()[0]
        faults += [f"{n} transactions, the page counts {summary['transactions']}"] * (n != summary["transactions"])
        held = dict(db.execute("SELECT name, COUNT(*) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND units IS NOT NULL GROUP BY name"))
        faults += ["not the instructions the page counts"] * (held != {r["step"]: r["count"] for r in steps})
        # Every settlement's log has the program's own word on how the request ended, unless the node cut that log; and every
        # such word stands at an instruction of ours about the same request.
        faults += [f"{n} settlements without their outcome" for (n,) in db.execute("SELECT COUNT(*) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name = 'SETTLE' AND NOT log_cut AND NOT EXISTS (SELECT 1 FROM request_event e WHERE e.tx = ix.tx AND e.pos = ix.pos AND e.settled)") if n]
        faults += [f"{n} outcomes of no instruction" for (n,) in db.execute("SELECT COUNT(*) FROM request_event e WHERE NOT EXISTS (SELECT 1 FROM ix WHERE ix.tx = e.tx AND ix.pos = e.pos AND ix.request = e.request)") if n]
        # SOL only moves: every transaction's changes add up to the fee it paid.
        faults += [f"{n} transactions whose SOL does not add up" for (n,) in db.execute("SELECT COUNT(*) FROM tx WHERE fee <> -(SELECT COALESCE(SUM(delta), 0) FROM sol_change WHERE tx = tx.id)") if n]
        db.close()
    return faults


def program_index_faults(raw, about, rows, with_data=()):
    """What is wrong with the published index of a program built on sol-pqtlsn (the registry sentry's, the lockfile
    attestation's), given what the page says of it (`about`) and its rows: one row for each instruction it holds, and no
    instruction of a successful transaction left undecoded (a name `tag N`, a role `account_N`, data fields `{}` that did not
    parse: the generated layouts no longer fit the program). A failed one may be anything: anyone can send one."""
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "own.db").write_bytes(raw)
        db, faults = open_read_only(f"{d}/own.db", raw)
        if db is None:
            return faults
        n, i = db.execute("SELECT (SELECT COUNT(*) FROM tx), (SELECT COUNT(*) FROM ix)").fetchone()
        faults += [f"{n} transactions, the page counts {about['transactions']}"] * (n != about["transactions"])
        faults += [f"{i} instructions, the page counts {about['instructions']} and lists {len(rows)}"] * (not i == about["instructions"] == len(rows))
        (undecoded,) = db.execute("SELECT COUNT(*) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND (name GLOB 'tag *' OR fields = '{}' OR EXISTS (SELECT 1 FROM json_each(ix.accounts) WHERE key GLOB 'account_[0-9]*'))").fetchone()
        faults += [f"{undecoded} instructions of successful transactions not decoded"] * bool(undecoded)
        # The instructions that carry data (`with_data`) keep what was decoded of it, and a response's place is in its list.
        marks = ",".join("?" * len(with_data))
        (bare,) = db.execute(f"SELECT COUNT(*) FROM ix JOIN tx ON tx.id = ix.tx WHERE ok AND name IN ({marks}) AND (fields IS NULL OR json_valid(fields) = 0 OR fields = '{{}}')", tuple(with_data)).fetchone()
        faults += [f"{bare} instructions of successful transactions without their data"] * bool(bare)
        (beyond,) = db.execute("""SELECT COUNT(*) FROM ix JOIN tx ON tx.id = ix.tx, json_tree(ix.fields) j WHERE ok AND json_valid(ix.fields) AND j.key IN ('at', 'at_a', 'at_b')
            AND NOT COALESCE(json_extract(j.value, '$.index') < json_extract(j.value, '$.n'), 0)""").fetchone()
        faults += [f"{beyond} responses placed beyond their list"] * bool(beyond)
        # The program's own, and the very instructions the page lists, not others of the same number.
        programs = {p for (p,) in db.execute("SELECT DISTINCT program FROM tx")}
        faults += [f"transactions of {sorted(programs - {about.get('program')})}"] * bool(programs - {about.get("program")})
        held = sorted(db.execute("SELECT tx.signature, ix.name FROM ix JOIN tx ON tx.id = ix.tx"))
        faults += ["its instructions are not the ones the page lists"] * (held != sorted((r.get("signature"), r.get("action")) for r in rows))
        db.close()
    return faults


def devnet_faults(doc, deployments):
    """Where upstream's `sol/DEVNET.md` does not say what `indexer/deployment.json` says: each deployment's row (by its name) must
    name its program, the commit it was built from and the executable's SHA-256, and the deployments table its transaction."""
    faults = []
    for name, d in deployments.items():
        rows = [line for line in doc.splitlines() if line.startswith(f"| {name} |")]
        cells = [c.strip(" `") for c in rows[0].split("|")] if rows else []
        if not (rows and d["program"] in rows[0] and d["rev"][:7] in cells and d["sha256"] in cells):
            faults.append(f"{name}: its row does not name {d['program'][:8]}…, {d['rev'][:7]} and its SHA-256")
        if not any(d["deploy_tx"] in line for line in rows[1:]):
            faults.append(f"{name}: no deployment by {d['deploy_tx'][:8]}…")
    return faults


def apis_faults(raw, now):
    """What is wrong with the published API table: stale or dated ahead, measured from anywhere but a GitHub runner, without
    rows, or holding an IP address in any value."""
    runs = json.loads(raw).get("runs") or [{}]
    started = runs[-1].get("started", 0)
    faults = ["not measured within eight days"] * (now - started > 8 * 86400) + ["dated in the future"] * (started > now + 86400)
    faults += ["a run not measured on a GitHub runner"] * any(r.get("where") != "GitHub runner" for r in runs)
    faults += ["a run without measurements"] * any(not r.get("apis") for r in runs)

    def values(v):
        return [x for y in (v.values() if isinstance(v, dict) else v) for x in values(y)] if isinstance(v, (dict, list)) else [str(v)]

    def address(token):
        t = token.strip("[]")
        # With a port after it: 192.0.2.1:443, [2001:db8::1]:443.
        for x in {t, token.rpartition("]")[0].strip("["), t.rpartition(":")[0] if "." in t else t}:
            try:
                ipaddress.ip_address(x)
                return True
            except ValueError:
                pass
        return False

    tokens = {t for s in values(runs) for t in re.findall(r"(?<![\w.:])[0-9A-Fa-f:.\[\]]{7,}(?![\w.:])", s)}
    return faults + ["an IP address in a value"] * any(address(t) for t in tokens)


def wire_commits(manifest, lock):
    """Every commit upstream's crates are asked for and resolved to; a branch or a tag counts as one too."""
    upstream = r"pqtlsn-(?!explorer)[\w-]+"
    asked = re.findall(rf"^{upstream} = (.*)$", manifest, re.M)
    got = re.findall(rf'^name = "{upstream}"\nversion = ".*"\n(?:source = "(.*)")?', lock, re.M)
    commits = {(re.search(r'rev = "(\w+)"', a) or [0, f"asked as {a}"])[1] for a in asked}
    for source in got or [""]:
        m = re.fullmatch(r"git\+https://github\.com/emberian/pqtlsn\?rev=(\w+)#(\w+)", source)
        commits |= set(m.groups()) if m else {"not resolved to a commit"}
    return commits


def fetch(url, data=None, raw=False):
    req = urllib.request.Request(url, json.dumps(data).encode() if data else None, {"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        b = r.read()
        return b if raw else b.decode()


DEVNET = "https://api.devnet.solana.com"


def rpc(method, params):
    """A read-only call to devnet's public endpoint, at most four a second; a refusal for rate is waited out twice."""
    for wait in (0.25, 5, 15):
        time.sleep(wait)
        try:
            answer = json.loads(fetch(DEVNET, {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        except urllib.error.HTTPError as e:
            if e.code == 429:
                continue
            raise
        if "error" in answer:
            raise RuntimeError(f"{method}: {str(answer['error'])[:200]}")
        return answer["result"]
    raise RuntimeError(f"{method}: devnet refused for rate three times")


B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def b58decode(text):
    n = 0
    for ch in text:
        n = n * 58 + B58.index(ch)
    return b"\0" * (len(text) - len(text.lstrip("1"))) + n.to_bytes((n.bit_length() + 7) // 8, "big")


def b58encode(raw):
    n, out = int.from_bytes(raw, "big"), ""
    while n:
        n, r = divmod(n, 58)
        out = B58[r] + out
    return "1" * (len(raw) - len(raw.lstrip(b"\0"))) + out


# A `pqtlsn/request` event's body as upstream's wire crate lays it out (`event::request` at the commit we pin): kind at 0
# (1 concluded, 2 settled), state at 1, code (u32) at 2, request at 7; the value's length at 210, the value from 211, at most
# 128 bytes of it. Read here apart from the indexer's decoder, so that a mistake in either shows as a difference.
REQUEST_EVENT = b"pqtlsn/request"


def chain_reading(tx, program):
    """What a transaction (`getTransaction`, json) says, read apart from the indexer: whether it succeeded, its fee, the first
    data byte (the tag) of each of `program`'s instructions in the order they ran, the token and SOL changes, and the
    `pqtlsn/request` events the program itself logged, each with which of its calls logged it."""
    meta, msg = tx["meta"], tx["transaction"]["message"]
    keys = msg["accountKeys"] + [k for part in ("writable", "readonly") for k in (meta.get("loadedAddresses") or {}).get(part, [])]
    inner = meta.get("innerInstructions") or []
    tags = [d[0] for n, top in enumerate(msg["instructions"]) for ix in [top] + [i for x in inner if x["index"] == n for i in x["instructions"]]
            if keys[ix["programIdIndex"]] == program and (d := b58decode(ix["data"]))]
    pre, post = ({b["accountIndex"]: (b["mint"], int(b["uiTokenAmount"]["amount"])) for b in meta[k] or []} for k in ("preTokenBalances", "postTokenBalances"))
    tokens = sorted((keys[i], (post.get(i) or pre[i])[0], post.get(i, ("", 0))[1] - pre.get(i, ("", 0))[1]) for i in pre.keys() | post.keys())
    sol = sorted((k, b - a) for k, a, b in zip(keys, meta["preBalances"], meta["postBalances"]) if b != a)
    running, calls, events = [], 0, []
    for line in meta.get("logMessages") or []:
        w = line.split(" ")
        if w[:2] == ["Program", "log:"]:
            continue
        if len(w) == 4 and w[0] == "Program" and w[2] == "invoke":
            running.append((w[1], calls))
            calls += w[1] == program
        elif len(w) >= 3 and w[0] == "Program" and (w[2:] == ["success"] or w[2] == "failed:") and running and running[-1][0] == w[1]:
            running.pop()
        elif w[:2] == ["Program", "data:"] and running and running[-1][0] == program:
            try:
                parts = [base64.b64decode(x, validate=True) for x in w[2:]]
            except ValueError:
                continue
            body = parts[1] if len(parts) == 2 and parts[0] == REQUEST_EVENT else b""
            if 211 <= len(body) <= 211 + 128 and len(body) == 211 + body[210] and body[0] in (1, 2):
                events.append((running[-1][1], int(body[0] == 2), body[1], int.from_bytes(body[2:6], "little"), b58encode(body[7:39])))
    ok = meta["err"] is None
    return {"ok": int(ok), "fee": meta["fee"], "tags": tags, "tokens": [x for x in tokens if x[2]], "sol": sol, "events": events if ok else []}


def recount_faults(raw, program, rpc, tags, page=None, most=300):
    """Where a published index is not what the chain says: the transactions that mention `program` up to the index's last
    slot (finalized), and of each (all of them, or `most` chosen at random) whether it succeeded, its fee, its instructions,
    token and SOL changes and request events, read from the transaction itself. `tags`: the generated names of the
    program's instructions. With `page` (the published stats.json), the outcomes it shows are recounted too. A hash
    published beside the index proves nothing here: it comes from the same site."""
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "index.db").write_bytes(raw)
        db, opened = open_read_only(f"{d}/index.db", raw)
        if db is None:
            return opened
        rows = lambda sql: db.execute(sql).fetchall()
        (last,) = db.execute("SELECT MAX(slot) FROM tx").fetchone()
        slots = dict(rows("SELECT signature, slot FROM tx"))
        held = {s: {"ok": ok, "fee": fee, "tags": [], "tokens": [], "sol": [], "events": []} for s, ok, fee in rows("SELECT signature, ok, fee FROM tx")}
        names = rows("SELECT DISTINCT tag, name FROM ix")
        for s, tag in rows("SELECT t.signature, i.tag FROM ix i JOIN tx t ON t.id = i.tx ORDER BY t.id, i.pos"):
            held[s]["tags"].append(tag)
        for s, *x in rows("SELECT t.signature, c.account, c.mint, c.delta FROM token_change c JOIN tx t ON t.id = c.tx ORDER BY 1, 2"):
            held[s]["tokens"].append(tuple(x))
        for s, *x in rows("SELECT t.signature, c.account, c.delta FROM sol_change c JOIN tx t ON t.id = c.tx ORDER BY 1, 2"):
            held[s]["sol"].append(tuple(x))
        for s, *x in rows("SELECT t.signature, e.pos, e.settled, e.state, e.code, e.request FROM request_event e JOIN tx t ON t.id = e.tx ORDER BY 1, 2"):
            held[s]["events"].append(tuple(x))
        db.close()
    # One name a tag, one tag a name, and the generated name where there is one: a tag is what the chain shows.
    by_tag, by_name = {}, {}
    for tag, name in names:
        by_tag.setdefault(tag, set()).add(name)
        by_name.setdefault(name, set()).add(tag)
    generated = {v: k for k, v in tags.items()}
    faults = [f"instructions of tag {t} named {n}" for t, n in names if generated.get(t, n) != n or n in tags and tags[n] != t or n.startswith("tag ") and n != f"tag {t}"]
    faults += [f"tag {t} under several names" for t, n in by_tag.items() if len(n) > 1] + [f"{n} under several tags" for n, t in by_name.items() if len(t) > 1]
    listed, before = {}, None
    while True:
        got = rpc("getSignaturesForAddress", [program, {"limit": 1000, "commitment": "finalized", **({"before": before} if before else {})}])
        listed.update({x["signature"]: (x["slot"], x.get("transactionIndex") or 0) for x in got})
        if len(got) < 1000:
            break
        before = got[-1]["signature"]
    chain = {s for s, (slot, _) in listed.items() if last is not None and slot <= last}
    faults += [f"{n} transactions on the chain up to slot {last} are not in it" for n in [len(chain - held.keys())] if n]
    faults += [f"{n} transactions in it are not on the chain" for n in [len(held.keys() - listed.keys())] if n]
    faults += [f"{n} transactions in it at another slot than the chain's" for n in [sum(listed[s][0] != slot for s, slot in slots.items() if s in listed)] if n]
    both = sorted(chain & held.keys())
    read = both if len(both) <= most else random.sample(both, most)
    if read is not both:
        print(f"info  {program[:8]}…: {most} of {len(both)} transactions read again, chosen at random")
    differ, ended = Counter(), {}
    for s in sorted(read, key=lambda s: listed[s]):
        now = chain_reading(rpc("getTransaction", [s, {"encoding": "json", "maxSupportedTransactionVersion": 1, "commitment": "finalized"}]), program)
        # Two events of one call may be logged in either order.
        differ.update(k for k in now if (sorted(now[k]) != sorted(held[s][k]) if k == "events" else now[k] != held[s][k]))
        for pos, _, state, code, request in now["events"]:
            ended[request] = (state, code)
    faults += [f"{n} transactions whose {k} differ from the chain's" for k, n in sorted(differ.items())]
    if page is not None and read is both:
        faults += outcome_faults(ended, page["requests"], page["outcomes"])
    return faults


# How the page words a request's last logged state (upstream's own words, cut short), and an expired one's code.
WORDS = {3: "released, settled unopened", 4: "fulfilled:", 5: "unanswered:", 6: "no answer:", 7: "expired:", 8: "faulted:", 9: "sealed:"}
EXPIRED = {1: "expired: no committed response", 2: "expired: the seat did not release", 6: "expired: not released, and the chain cannot tell whose fault"}
NOT_LOGGED = ("not settled yet", "released: outcome not known (log cut)", "expired: reason not known (log cut)", "expired: no committed response")


def outcome_faults(ended, requests, outcomes):
    """Where the page's outcomes are not what the program logged. `ended`: each request's last (state, code) on the chain;
    `requests` and `outcomes`: the page's sections. Two requests at one address are left out: the chain's last is the later's."""
    seen = Counter(r["request"] for r in requests)
    wrong = 0
    for r in (r for r in requests if seen[r["request"]] == 1):
        state, code = ended.get(r["request"], (None, None))
        want = NOT_LOGGED if state is None else EXPIRED.get(code, "ended in a way") if state == 7 else WORDS.get(state, "ended in a way")
        wrong += not (r["outcome"] in want if state is None else (r["outcome"] or "").startswith(want))
    faults = [f"{wrong} requests whose outcome is not what the program logged"] * bool(wrong)
    if len(requests) < 200:  # the page lists the newest 200
        faults += [f"{n} requests the program logged are not on the page" for n in [len(ended.keys() - seen.keys())] if n]
        faults += ["the outcomes do not add up to the requests listed"] * (Counter(r["outcome"] for r in requests) != {o["outcome"]: o["requests"] for o in outcomes})
    return faults


def protections():
    s = gh("")["security_and_analysis"]
    for k in ("secret_scanning", "secret_scanning_push_protection"):
        check(k.replace("_", " "), s[k]["status"] == "enabled")
    check("dependency alerts on", gh("/vulnerability-alerts") is not None)
    check("private vulnerability reporting", gh("/private-vulnerability-reporting")["enabled"])
    check("outsiders' workflows need approval", gh("/actions/permissions/fork-pr-contributor-approval")["approval_policy"] == "all_external_contributors")
    w = gh("/actions/permissions/workflow")
    check("workflows get a read-only token", w["default_workflow_permissions"] == "read" and not w["can_approve_pull_request_reviews"])
    rules = {r["type"] for r in gh("/rules/branches/main")}
    check("main cannot be deleted or force-pushed", {"deletion", "non_fast_forward"} <= rules)


def access():
    who = [c["login"] for c in gh("/collaborators", True)]
    check("only the owner has access", who == [OWNER], who)
    for name, path, key in (("deploy keys", "/keys", None), ("webhooks", "/hooks", None), ("repository secrets", "/actions/secrets", "secrets"), ("self-hosted runners", "/actions/runners", "runners")):
        d = gh(path)
        n = len(d[key] if key else d)
        check(f"no {name}", n == 0, n or "")


def judged(alert, versions):
    """Whether an open dependency alert is an advisory judged in KNOWN, for the lock file, package and version it is about."""
    lock, name = alert["dependency"]["manifest_path"], alert["dependency"]["package"]["name"]
    ids = {i["value"] for i in alert["security_advisory"]["identifiers"]} | {alert["security_advisory"]["ghsa_id"]}
    return any((lock, name, versions.get((lock, name)), i) in KNOWN for i in ids)


def alerts():
    check("no open secret alerts", not (a := gh("/secret-scanning/alerts?state=open", True)), [x.get("html_url") for x in a] or "")
    versions = {(f, n): v for f in TRACKED if f.endswith("Cargo.lock") for f, _, n, v in lock_queries(f, (ROOT / f).read_text())[0]}
    a = gh("/dependabot/alerts?state=open", True)
    for x in a:
        if judged(x, versions):
            print(f"info  open dependency alert {x['html_url']}, judged in KNOWN")
    a = [x["html_url"] for x in a if not judged(x, versions)]
    check("no open dependency alerts but judged ones", not a, a or "")
    a = [x for x in gh("/security-advisories", True) if x["state"] in ("triage", "draft")]
    check("no private vulnerability report waiting", not a, [x["html_url"] for x in a] or "")
    # Titles are written by strangers: only links are printed.
    a = [x["html_url"] for x in gh("/issues?state=open", True) if x["user"]["login"] != OWNER]
    check("no issue or pull request from outside waiting", not a, a or "")


def workflows():
    for f in (f for f in TRACKED if f.startswith(".github/workflows/")):
        w = Path(f).name
        # 404: not on GitHub yet. Its file is still checked below.
        runs = (gh(f"/actions/workflows/{w}/runs?branch=main&status=completed&per_page=1") or {"workflow_runs": []})["workflow_runs"]
        check(f"last {w} run succeeded", bool(runs) and runs[0]["conclusion"] == "success", runs[0]["html_url"] if runs else "never ran")
        text = (ROOT / f).read_text()
        faults = workflow_faults(text)
        check(f"{w} is pinned, limited in time, and has no right or secret it does not need", not faults, faults or "")
    n = gh("/actions/workflows/stats.yml/runs?event=schedule&per_page=1")["total_count"]
    print(f"info  GitHub's own schedule has fired {n} times")


def page():
    s = json.loads(fetch(f"{SITE}/stats.json"))["summary"]
    hours = (time.time() - s["last_read"]) / 3600
    check("the page read the chain within two days", hours < 48, f"{hours:.0f} h ago")
    check("no transaction left unread", s["pending"] == 0, s["pending"] or "")
    pages = [""] + [f.removeprefix("web/public/") for f in TRACKED if f.startswith("web/public/") and f.endswith(".html")]
    published = {"stats.json": fetch(f"{SITE}/stats.json"), "apis.json": fetch(f"{SITE}/apis.json")}
    for p in pages:
        html = published[f"/{p}"] = fetch(f"{SITE}/{p}")
        faults = page_faults(html)
        if p.startswith("archive/"):  # frozen as it was built, when the page still wrote its styles inline
            faults = [x for x in faults if x != "style-src 'self' 'unsafe-inline'"]
        check(f"/{p} loads and runs only our own files", not faults, faults or "")
        for x in Page(html).loads if not faults else []:
            # raises if it is not there
            published[x] = fetch(urllib.parse.urljoin(f"{SITE}/{p}", x), raw=True).decode("utf-8", "replace")
    # The open data too: the indexes, and the archive's files.
    for f in ["index.db", "sentry.db", "lockfile.db"] + [f.removeprefix("web/public/") for f in TRACKED if f.startswith("web/public/") and f.endswith((".json", ".db"))]:
        published[f] = fetch(f"{SITE}/{f}", raw=True)
    # Only the kind and the file are printed, never the value.
    found = site_faults(published)
    check("the site publishes no secret, home path, IP address, Windows user path or coordinates", not found, found or "")
    # The words of .git/private-words (this machine only; CI has none): never printed, only the file they are in.
    wf = ROOT / ".git" / "private-words"
    words = [w.strip().casefold() for w in wf.read_text("utf-8").splitlines() if w.strip()] if wf.exists() else []
    hits = sorted({name for name, text in published.items() for w in words if w in (text.decode("utf-8", "replace") if isinstance(text, bytes) else text).casefold()})
    if words:
        check("the site publishes none of the private words", not hits, hits or "")
    else:
        print("info  no .git/private-words here: the site was not searched for them")
    faults = apis_faults(published["apis.json"], time.time())
    check("the API table is this week's, measured on a GitHub runner, with no IP address", not faults, faults or "")
    doc = fetch("https://raw.githubusercontent.com/emberian/pqtlsn/main/sol/DEVNET.md")
    deployments = json.loads((ROOT / "indexer/deployment.json").read_text())
    faults = devnet_faults(doc, deployments) + [f"the page reads {s['program']}"] * (s["program"] != deployments["sol-pqtlsn"]["program"])
    check("upstream's devnet programs are the ones we read, as we expect them", not faults, faults or "")
    sentry = s.get("sentry") or {}
    hours = (time.time() - sentry.get("last_read", 0)) / 3600
    check("the registry sentry's index read the chain within two days, all of it", hours < 48 and sentry.get("pending") == 0 and sentry.get("program") == deployments["registry sentry"]["program"], f"{hours:.0f} h ago, {sentry.get('pending')} left" if sentry else "not on the page")
    lockfile = s.get("lockfile") or {}
    hours = (time.time() - lockfile.get("last_read", 0)) / 3600
    check("the lockfile attestation's index read the chain within two days, all of it", hours < 48 and lockfile.get("pending") == 0 and lockfile.get("program") == deployments["lockfile attestation"]["program"], f"{hours:.0f} h ago, {lockfile.get('pending')} left" if lockfile else "not on the page")


def data():
    """The open data: what a reader downloads is whole, and is what the page says."""
    s, raw = json.loads(fetch(f"{SITE}/stats.json")), fetch(f"{SITE}/index.db", raw=True)
    faults = index_faults(raw, s["summary"], s["steps"])
    said = fetch(f"{SITE}/index.db.sha256").split()[0]
    faults += ["not the file its published SHA-256 names"] * (hashlib.sha256(raw).hexdigest() != said)
    check("the published index is whole, and what the page was drawn from", not faults, faults or "")
    deployments = json.loads((ROOT / "indexer/deployment.json").read_text())
    tags = lambda f: json.loads((ROOT / f"indexer/{f}").read_text())["tags"]
    faults = recount_faults(raw, deployments["sol-pqtlsn"]["program"], rpc, tags("layouts.json"), s)
    check("the published index and the outcomes on the page are what the chain says, recounted from its transactions", not faults, faults or "")
    raw = fetch(f"{SITE}/sentry.db", raw=True)
    faults = program_index_faults(raw, s["summary"]["sentry"], s["sentry"], ("Record", "Contradict"))
    faults += ["not the file its published SHA-256 names"] * (hashlib.sha256(raw).hexdigest() != fetch(f"{SITE}/sentry.db.sha256").split()[0])
    check("the published registry sentry index is whole, decoded, and what the page was drawn from", not faults, faults or "")
    faults = recount_faults(raw, deployments["registry sentry"]["program"], rpc, tags("layouts-sentry.json"))
    check("the published registry sentry index is what the chain says, recounted from its transactions", not faults, faults or "")
    raw = fetch(f"{SITE}/lockfile.db", raw=True)
    lockfile_fields = json.loads((ROOT / "indexer/layouts-lockfile.json").read_text())["fields"]
    faults = program_index_faults(raw, s["summary"]["lockfile"], s["lockfile"], tuple(n for n, f in lockfile_fields.items() if f))
    faults += ["not the file its published SHA-256 names"] * (hashlib.sha256(raw).hexdigest() != fetch(f"{SITE}/lockfile.db.sha256").split()[0])
    check("the published lockfile attestation index is whole, decoded, and what the page was drawn from", not faults, faults or "")
    faults = recount_faults(raw, deployments["lockfile attestation"]["program"], rpc, tags("layouts-lockfile.json"))
    check("the published lockfile attestation index is what the chain says, recounted from its transactions", not faults, faults or "")
    frozen = [f for f in TRACKED if f.startswith("web/public/archive/")]
    changed = [f for f in frozen if hashlib.sha256(fetch(f"{SITE}/{f.removeprefix('web/public/')}", raw=True)).digest() != hashlib.sha256((ROOT / f).read_bytes()).digest()]
    check(f"the archive's {len(frozen)} files are published as committed", not changed, changed or "")


def program():
    """The decoders are for the builds that run: read with another, every number could be wrong. A deployment with no index of
    ours has had no transaction but its deployment, as the page says."""
    deployments = json.loads((ROOT / "indexer/deployment.json").read_text())
    revs = {d["rev"] for d in deployments.values()} | {json.loads((ROOT / f"indexer/{f}").read_text())["rev"] for f in ("layouts.json", "layouts-sentry.json", "layouts-lockfile.json")}
    revs |= wire_commits((ROOT / "indexer/Cargo.toml").read_text(), (ROOT / "Cargo.lock").read_text())
    revs |= wire_commits((ROOT / "apis/Cargo.toml").read_text(), (ROOT / "apis/Cargo.lock").read_text())
    check("the decoders, their layouts and the deployments are of one commit", len(revs) == 1, revs if len(revs) > 1 else "")

    def account(address, **how):
        a = rpc("getAccountInfo", [address, {"commitment": "finalized", **how}])
        return a["value"] and a["value"]["data"]

    for name, d in deployments.items():
        head = account(d["program"], encoding="jsonParsed")
        state = head and account(head["parsed"]["info"]["programData"], encoding="base64")
        b = base64.b64decode(state[0]) if state else b""
        # 45 bytes of the loader's own (the slot at 4), then the executable.
        slot, digest = int.from_bytes(b[4:12], "little"), hashlib.sha256(b[45:]).hexdigest()
        check(f"devnet runs the {name} build we expect", (slot, digest) == (d["deploy_slot"], d["sha256"]), "" if (slot, digest) == (d["deploy_slot"], d["sha256"]) else f"deployed at slot {slot or 'none: closed'} with SHA-256 {digest}, ours is of {d['deploy_slot']}: docs/REDEPLOY.md")
        if "index" not in d:
            got = [x["signature"] for x in rpc("getSignaturesForAddress", [d["program"], {"limit": 2, "commitment": "finalized"}])]
            check(f"the {name} has no transaction but its deployment", got == [d["deploy_tx"]], f"{len(got)} listed" if got != [d["deploy_tx"]] else "")


# Commits from this time on are dated in UTC: a time zone says where the machine is.
UTC_SINCE = 1797128822


def date_faults(log):
    """Commits of `git log --format='%h %ct %ad %cd' --date=format:%z` made since UTC_SINCE and dated outside UTC."""
    rows = [line.split() for line in log.splitlines() if line.strip()]
    return [r[0] for r in rows if len(r) != 4 or not r[1].isdigit() or (int(r[1]) >= UTC_SINCE and r[2:] != ["+0000", "+0000"])]


def checkout():
    """This checkout: the hooks run, nothing committed holds a secret, every commit is under the public name and new ones are
    dated in UTC."""
    git = lambda *a: subprocess.run(["git", "-C", str(ROOT), *a], capture_output=True, text=True).stdout
    hooks = all(os.access(ROOT / ".githooks" / h, os.X_OK) for h in ("pre-commit", "commit-msg", "pre-push", "scan-secrets.sh", "utc-dates.sh", "privacy.py"))
    check("the privacy hooks are on", hooks and git("config", "core.hooksPath").strip() == ".githooks")
    found = [f for f in TRACKED if not f.endswith(".db") and f not in (".githooks/scan-secrets.sh", ".githooks/privacy.py") and subprocess.run([ROOT / ".githooks/scan-secrets.sh", ROOT / f], cwd=ROOT, capture_output=True).returncode]
    check("no secret or personal data in the files", not found, found or "")
    images = [f for f in TRACKED if f.lower().endswith((".jpg", ".jpeg", ".png", ".webp", ".tif", ".tiff", ".heic", ".heif", ".gif"))]
    meta = [f for f in images if privacy.image_metadata((ROOT / f).read_bytes())]
    check("no image carries metadata that can hold a place", not meta, meta or "")
    who = {tuple(x.split("\t")) for x in git("log", "--all", "--format=%an%x09%ae%n%cn%x09%ce").splitlines()}
    strange = [x for x in who if x[0] != OWNER or not x[1].endswith(f"+{OWNER}@users.noreply.github.com")]
    check("every commit is under the public name", bool(who) and not strange, f"{len(strange)} other name(s) or address(es)" if strange else "")
    log = git("log", "--all", "--format=%h %ct %ad %cd", "--date=format:%z")
    late = date_faults(log) if log else ["no commits read"]
    check("every new commit is dated in UTC", not late, late or "")


def lock_queries(name, text):
    """(lock, ecosystem, package, version) of every registry package a Cargo.lock or package-lock.json names, and their sources."""
    if name.endswith("Cargo.lock"):
        crates = [dict(re.findall(r'^(name|version|source) = "(.*)"$', b, re.M)) for b in text.split("[[package]]")[1:]]
        return [(name, "crates.io", p["name"], p["version"]) for p in crates if p.get("source", "").startswith("registry")], {re.split("[?#]", p["source"])[0] for p in crates if "source" in p}
    npm = {k: v for k, v in json.loads(text)["packages"].items() if k}
    return [(name, "npm", k.rpartition("node_modules/")[2], v["version"]) for k, v in npm.items()], {"/".join(v.get("resolved", "no source").split("/")[:3]) for v in npm.values()}


def advisories():
    q, sources = [], set()
    for f in (f for f in TRACKED if Path(f).name in LOCKS):
        more, src = lock_queries(f, (ROOT / f).read_text())
        q, sources = q + more, sources | src
    strange = sources - {"registry+https://github.com/rust-lang/crates.io-index", "git+https://github.com/emberian/pqtlsn", "https://registry.npmjs.org"}
    check("dependencies come only from crates.io, npm and upstream", not strange, strange or "")
    # The weekly measurement also runs upstream's own command line client, built with upstream's lock at the commit we pin.
    rev = re.search(r'rev = "([0-9a-f]{40})"', (ROOT / "apis/Cargo.toml").read_text())[1]
    upstream = f"upstream {rev[:7]} Cargo.lock"
    q += lock_queries(upstream, fetch(f"https://raw.githubusercontent.com/emberian/pqtlsn/{rev}/Cargo.lock"))[0]
    found = json.loads(fetch("https://api.osv.dev/v1/querybatch", {"queries": [{"package": {"ecosystem": e, "name": n}, "version": v} for _, e, n, v in q]}))["results"]
    hits = {(f, n, v, x["id"]) for (f, _, n, v), r in zip(q, found) for x in r.get("vulns", [])}
    for k in sorted(hits & KNOWN.keys()):
        print(f"info  {' '.join(k)}, judged: {KNOWN[k]}")
    new = sorted(" ".join(k) for k in hits - KNOWN.keys())
    check(f"no known advisory in {len(q)} dependencies, upstream's client included", len(found) == len(q) and not new, new or "")


def coverage():
    """What the project grew that this script does not look at yet."""
    new = {f.split("/")[0] for f in TRACKED if "/" in f} - PARTS
    check("every part of the repository is covered", not new, f"add checks for {sorted(new)}, then list them in PARTS" if new else "")
    deps = [f for f in TRACKED if re.fullmatch(OTHER_DEPS, Path(f).name)]
    check("every dependency file is covered", not deps, deps or "")
    # A server of our own is a new way in. A test's fake server, below `#[cfg(test)]`, is not.
    code = {f: (ROOT / f).read_text(errors="replace").split("#[cfg(test)]")[0] for f in TRACKED if re.search(r"\.(rs|ts|mjs|js|py|sh)$", f) and f != "scripts/security-check.py" and not f.startswith("web/public/")}
    listens = [f for f, t in code.items() if re.search(r"(Tcp|Udp|Unix)Listener|UdpSocket|createServer|axum::|http\.server|0\.0\.0\.0", t)]
    check("nothing of ours listens on the network", not listens, listens or "")


# The devnet seat's server (ideas of the seat plan, step 12), reached through the `seat` alias of ~/.ssh/config where one is
# set; skipped where none is. Only what is read below is printed: kinds, ports and modes, never the server's address.
SEAT_SSH = "seat"
# The v0.1.0 release's aarch64 binaries, as its SHA256SUMS lists them and as we rebuilt them byte for byte.
SEAT_BINARIES = {
    "/usr/local/bin/pqtlsn": "cfd095a755949bf9ba816b03d438916380cd00e8e8e60237b59a9ab4debacf88",
    "/usr/local/bin/pqtlsn-sol": "3f625ef825844973a8c2b9f805b7d097b6fb5e065de381b404cefe185e7619ec",
}
SEAT_SSHD = {"passwordauthentication": "no", "kbdinteractiveauthentication": "no", "permitrootlogin": "no", "pubkeyauthentication": "yes",
             "allowusers": "ops", "x11forwarding": "no", "allowtcpforwarding": "no", "allowagentforwarding": "no",
             "allowstreamlocalforwarding": "no", "permittunnel": "no", "maxauthtries": "3"}
# The seat watch's scripts (ideas of the seat plan, "Keeping seat-1 running"), as installed in /usr/local/lib/pqtlsn.
SEAT_LIB = {
    "/usr/local/lib/pqtlsn/mask.sed": "91da48cab5f8c11a1a742f27be31669bfe4ce4dd03fc6605e30fa42b2f9aea6e",
    "/usr/local/lib/pqtlsn/seat-host-check": "b22a517acf624c3f11910fb674f56b0486166edc7a060878f76dd1140074181b",
    "/usr/local/lib/pqtlsn/seat-watch-note": "706acbab975eadc6c5fc8548e9263d380f0e945c7f0f81ce88ab362674bfdfa0",
    "/usr/local/lib/pqtlsn/seat-watch-run": "282c3f8c0866cd6185edb765839df79d0b09a89ca94797503c4a9c68f9705304",
}
SEAT_PORTS = {"22/tcp", "47910/tcp"}
# Listening outside loopback beyond those: the DHCP clients (v4, v6) that give the server its address; ufw lets in only their replies.
SEAT_CLIENTS = {"udp/68", "udp/546"}
# Read-only, as root (ops's sudo): one "key value" line for each fact.
SEAT_FACTS = r"""
sshd -T | awk '{print "sshd." $1, $2}'
ufw status verbose | awk '/^Status:/{print "ufw.status", $2} /^Default:/{sub(/^Default: */, ""); print "ufw.default", $0} / ALLOW IN /{p=$1; if (p !~ /\//) p=p "/tcp"; print "ufw.allow", p}'
ss -Htlnu | awk '{a=$5; sub(/:[0-9]+$/, "", a); port=$5; sub(/.*:/, "", port); if (a !~ /^(127\.|\[::1\]|::1)/) print "listen", $1 "/" port}'
for u in seat seat-signer seat-watch; do echo "shell.$u $(getent passwd $u | cut -d: -f7)"; done
echo "signer.home $(stat -c '%a %U' ~seat-signer)"
find ~seat-signer/.config -type d ! -perm 700 -printf 'signer.loose dir\n' -o -type f ! -perm 600 -printf 'signer.loose file\n'
find ~seat-signer -mindepth 1 | while read -r f; do sudo -u seat test -r "$f" && echo "signer.readable_by_seat x"; sudo -u seat-watch test -r "$f" && echo "signer.readable_by_watch x"; done
echo "watch.home $(stat -c '%a %U' ~seat-watch)"
grep -q '^keypair' ~seat-watch/.config/pqtlsn-sol/profiles.toml && echo "watch.keypair x"
sudo -u seat-watch test -r ~seat/.config/pqtlsn-sol/devnet.json && echo "payer.readable_by_watch x"
echo "payer $(stat -c '%a %U' ~seat/.config/pqtlsn-sol/devnet.json)"
sudo -u seat-signer test -r ~seat/.config/pqtlsn-sol/devnet.json && echo "payer.readable_by_signer x"
echo "upgrades.periodic $(apt-config dump APT::Periodic::Unattended-Upgrade | sed -n 's/.*"\(.*\)";/\1/p')"
echo "upgrades.unit $(systemctl is-enabled unattended-upgrades)"
grep -q 'pqtlsn-seat' /etc/needrestart/conf.d/50-seat.conf && echo "needrestart.seat yes"
sha256sum /usr/local/bin/pqtlsn /usr/local/bin/pqtlsn-sol | awk '{print "bin." $2, $1}'
for u in pqtlsn-seat pqtlsn-seat-signer pqtlsn-seat-watch; do echo "unit.$u $(systemctl show -P User $u.service) $(systemctl is-active $u.service) $(systemctl is-enabled $u.service)"; done
echo "group.seat-sock $(getent group seat-sock | cut -d: -f4)"
[ -S /run/pqtlsn-seat-signer/signer.sock ] && echo "socket $(stat -c '%a %U %G' /run/pqtlsn-seat-signer/signer.sock)"
echo "timer.pqtlsn-seat-host $(systemctl is-active pqtlsn-seat-host.timer) $(systemctl is-enabled pqtlsn-seat-host.timer)"
sha256sum /usr/local/lib/pqtlsn/* | awk '{print "lib." $2, $1}'
find /usr/local/lib/pqtlsn \( ! -user root -o -perm /022 \) -printf 'lib.loose x\n'
L=/var/log/pqtlsn-seat-watch/status.log
echo "watch.log $(stat -c '%a %U' $L)"
echo "watch.last $(grep ' status ' $L | tail -n 1 | awk '{print $3}')"
echo "watch.addresses $({ cat $L; journalctl -u pqtlsn-seat-watch --since -7d -o cat; } | grep -c -E '([0-9]{1,3}\.){3}[0-9]{1,3}|\b([0-9a-fA-F]{1,4}:){4,7}[0-9a-fA-F]{1,4}\b|\b[0-9a-fA-F]{1,4}(:[0-9a-fA-F]{1,4})*::')"
"""


def seat_facts(text):
    """{key: [values]} from SEAT_FACTS's output."""
    facts = {}
    for line in text.splitlines():
        k, _, v = line.strip().partition(" ")
        if k:
            facts.setdefault(k, []).append(v.strip())
    return facts


def server_faults(facts, password_refused):
    """What is wrong with the seat's server, from its facts and whether a login without a key was refused."""
    one = lambda k: (facts.get(k) or [""])[0]
    faults = [f"sshd {k} is {one('sshd.' + k) or 'unset'}, not {v}" for k, v in SEAT_SSHD.items() if one("sshd." + k) != v]
    faults += ["a login without a key is not refused"] * (not password_refused)
    faults += ["ufw is not active"] * (one("ufw.status") != "active")
    faults += ["ufw lets in what it is not asked"] * (not one("ufw.default").startswith("deny (incoming)"))
    allowed = set(facts.get("ufw.allow", []))
    faults += [f"ufw allows {sorted(allowed)}, not {sorted(SEAT_PORTS)}"] * (allowed != SEAT_PORTS)
    listening = {p for p in facts.get("listen", []) if p.startswith("tcp/") or p.startswith("udp/")}
    stray = sorted(p for p in listening if f"{p.split('/')[1]}/{p.split('/')[0]}" not in SEAT_PORTS and p not in SEAT_CLIENTS)
    faults += [f"listening outside loopback beyond 22 and 47910: {stray}"] * bool(stray)
    faults += [f"{u} can log in ({one('shell.' + u) or 'no such user'})" for u in ("seat", "seat-signer", "seat-watch") if one("shell." + u) != "/usr/sbin/nologin"]
    faults += [f"the signer's home is {one('signer.home') or 'missing'}, not 700 seat-signer"] * (one("signer.home") != "700 seat-signer")
    faults += [f"{len(facts.get('signer.loose', []))} of the signer's files or folders are not owner-only"] * bool(facts.get("signer.loose"))
    faults += [f"the seat user can read {len(facts.get('signer.readable_by_seat', []))} of the signer's files"] * bool(facts.get("signer.readable_by_seat"))
    faults += [f"the payer keypair is {one('payer') or 'missing'}, not 600 seat"] * (one("payer") != "600 seat")
    faults += ["the signer can read the payer keypair"] * bool(facts.get("payer.readable_by_signer"))
    # The watch reads the chain only: a user of its own that can read neither the payer nor the signer's files.
    faults += [f"the watch's home is {one('watch.home') or 'missing'}, not 700 seat-watch"] * (one("watch.home") != "700 seat-watch")
    faults += ["the watch can read the payer keypair"] * bool(facts.get("payer.readable_by_watch"))
    faults += [f"the watch can read {len(facts.get('signer.readable_by_watch', []))} of the signer's files"] * bool(facts.get("signer.readable_by_watch"))
    faults += ["the watch's profile names a keypair"] * bool(facts.get("watch.keypair"))
    faults += [f"{f} is not the watch's script we wrote" for f, h in SEAT_LIB.items() if one("lib." + f) != h]
    faults += [f"/usr/local/lib/pqtlsn has {k} we did not put there" for k in sorted(set(k[4:] for k in facts if k.startswith("lib./")) - set(SEAT_LIB))]
    faults += ["a watch script is writable by someone other than root"] * bool(facts.get("lib.loose"))
    faults += [f"the watch's log is {one('watch.log') or 'missing'}, not 640 seat-watch"] * (one("watch.log") != "640 seat-watch")
    faults += [f"the watch's lines hold {one('watch.addresses')} addresses"] * (one("watch.addresses") != "0")
    faults += [f"the host check's timer is {one('timer.pqtlsn-seat-host') or 'missing'}, not active and enabled"] * (one("timer.pqtlsn-seat-host") != "active enabled")
    faults += ["unattended upgrades are off"] * (one("upgrades.periodic") != "1" or one("upgrades.unit") != "enabled")
    faults += ["needrestart may restart the seat"] * (one("needrestart.seat") != "yes")
    faults += [f"{b} is not the v0.1.0 release's" for b, h in SEAT_BINARIES.items() if one("bin." + b) != h]
    # The signer's socket: the group of the seat and the signer alone, 0660 (the signer makes it 0600, which keeps the seat
    # out; its own uid check still serves only those two).
    members = set(filter(None, one("group.seat-sock").split(",")))
    faults += [f"the socket's group seat-sock has {sorted(members) or 'no members'}, not seat and seat-signer"] * (members != {"seat", "seat-signer"})
    signer_up = one("unit.pqtlsn-seat-signer").split()[1:2] == ["active"]
    faults += [f"the signer's socket is {one('socket') or 'missing'}, not 660 seat-signer seat-sock"] * (signer_up and one("socket") != "660 seat-signer seat-sock")
    for unit, user in (("pqtlsn-seat", "seat"), ("pqtlsn-seat-signer", "seat-signer"), ("pqtlsn-seat-watch", "seat-watch")):
        u = one("unit." + unit).split()
        faults += [f"{unit} does not run as {user}"] * (not u or u[0] != user)
        # The seat stays up (the user, 2026-12-14): all three start on boot; the watch runs.
        faults += [f"{unit} does not start on boot"] * (len(u) < 3 or u[2] != "enabled")
        faults += [f"{unit} is not running"] * (unit == "pqtlsn-seat-watch" and u[1:2] != ["active"])
        # Running, the seat answers its port.
        faults += [f"{unit} runs but nothing listens on 47910"] * (unit == "pqtlsn-seat" and len(u) > 1 and u[1] == "active" and "tcp/47910" not in listening)
    return faults


def server():
    conf = subprocess.run(["ssh", "-G", SEAT_SSH], capture_output=True, text=True).stdout
    if f"hostname {SEAT_SSH}\n" in conf or not conf:
        print("info  no seat server set up on this machine (no `seat` alias): not checked")
        return
    p = subprocess.run(["ssh", "-T", "-o", "ControlPath=none", SEAT_SSH, "sudo -n bash -s"], input=SEAT_FACTS, capture_output=True, text=True, timeout=120)
    # Its error text may name the address: only its exit code is reported.
    if p.returncode or not p.stdout:
        check("the seat's server could be read", False, f"ssh exit {p.returncode}")
        return
    # A login offering no key must be refused by the server, whatever the client's own settings say.
    q = subprocess.run(["ssh", "-T", "-o", "ControlPath=none", "-o", "PubkeyAuthentication=no", "-o", "PreferredAuthentications=password,keyboard-interactive",
                        "-o", "BatchMode=yes", "-o", "NumberOfPasswordPrompts=0", SEAT_SSH, "true"], capture_output=True, text=True, timeout=60)
    refused = q.returncode != 0 and "Permission denied (publickey)" in q.stderr
    faults = server_faults(seat_facts(p.stdout), refused)
    check("the seat's server: key-only login, no forwarding, only 22 and 47910, keys owner-only and apart, updates on, release binaries, its watch", not faults, faults or "")
    units = {u: one.split()[1:] for u, one in ((k[5:], v[0]) for k, v in seat_facts(p.stdout).items() if k.startswith("unit."))}
    print(f"info  seat units (active, enabled): {units}")
    print(f"info  the seat watch's last verdict: {seat_facts(p.stdout).get('watch.last', [''])[0] or 'none yet (healthy since it started)'}")


if __name__ == "__main__":
    for part in (protections, access, alerts, workflows, page, data, program, checkout, advisories, coverage, server):
        try:
            part()
        except Exception as e:  # a check that cannot run is something to look at, not a pass
            check(f"{part.__name__} could not be checked", False, f"{type(e).__name__}: {e}")
    print("all fine" if not bad else f"{bad} to look at")
    sys.exit(bool(bad))
