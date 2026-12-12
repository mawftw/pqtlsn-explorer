#!/usr/bin/env python3
"""Is the project still safe and alive? Read-only: prints one line per check and changes nothing.

    scripts/security-check.py        exit 0: all fine; 1: something needs a look

Needs `gh`, logged in as the repository's owner. Checks GitHub's protections and alerts, who and what
has access, what outsiders sent, the workflows, the published pages and data, the program on devnet
against the build our decoder is for, this checkout (secrets, hooks, who committed), and known advisories
for every crate and npm package in the lock files (asked of osv.dev by public package name and version).

It grows with the project: workflows, lock files and published pages are found, not listed, and
`coverage` reports a part of the repository that nobody has thought about here yet. A change that
adds such a part adds its checks, and its entry in PARTS, in the same commit.
"""
import base64, hashlib, json, re, sqlite3, subprocess, sys, tempfile, time, urllib.error, urllib.request
from pathlib import Path

REPO = "mawftw/pqtlsn-explorer"
OWNER = REPO.split("/")[0]
SITE = "https://mawftw.github.io/pqtlsn-explorer"
ROOT = Path(__file__).resolve().parent.parent
# The top-level folders whose risks this script and the tests cover.
PARTS = {".claude", ".githooks", ".github", "docs", "indexer", "scripts", "wasm", "web"}
# Files that bring in other people's code; only the first two kinds are read by `advisories`.
LOCKS = ("Cargo.lock", "package-lock.json")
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


def page_faults(html):
    """What a published page allows that it should not: anything from another site, or code written into it."""
    policy = re.search(r'http-equiv="Content-Security-Policy" content="([^"]*)"', html)
    rules = dict((p.split(None, 1) + [""])[:2] for p in (policy[1].replace("&#39;", "'") if policy else "").split(";") if p.strip())
    faults = [] if rules.get("default-src") == "'none'" else ["no policy that starts from nothing"]
    faults += [f"{k} {v}" for k, v in rules.items() if v not in ("'none'", "'self'")]
    faults += ["a script written into the page"] * bool(re.search(r"<script(?![^>]*\ssrc=)", html, re.I))
    return faults + re.findall(r"""<(?:script|link|img|iframe)\b[^>]*?(?:src|href)=["']((?:https?:)?//[^"']+)""", html, re.I)


def fetch(url, data=None, raw=False):
    req = urllib.request.Request(url, json.dumps(data).encode() if data else None, {"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        b = r.read()
        return b if raw else b.decode()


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


def alerts():
    for name, path in (("secret alerts", "/secret-scanning/alerts?state=open"), ("dependency alerts", "/dependabot/alerts?state=open")):
        a = gh(path, True)
        check(f"no open {name}", not a, [x.get("html_url") for x in a] or "")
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
        loose = [u for u in re.findall(r"uses:\s*(\S+)", text) if not re.search(r"@[0-9a-f]{40}$", u)]
        check(f"{w} pins every action to a commit", not loose, loose or "")
        check(f"{w} starts from a read-only token", re.search(r"^permissions:\n  contents: read\n(?! )", text, re.M) is not None)
        check(f"{w} leaves no token in the checkout", text.count("actions/checkout@") == text.count("persist-credentials: false"))
        check(f"{w} runs no outsider's code with our rights", not re.search(r"pull_request_target|workflow_run", text))
        check(f"{w} uses no secret", "secrets." not in text)
        jobs = re.split(r"^  (?=\w+:\n)", text.split("\njobs:\n")[1], flags=re.M)[1:]
        endless = [j.split(":")[0] for j in jobs if not re.search(r"^    timeout-minutes:", j, re.M)]
        check(f"{w} gives every job a time limit", not endless, endless or "")
        scripts = [x for x in re.findall(r"^.*\bnpm (?:ci|i|install)\b.*$", text, re.M) if "--ignore-scripts" not in x]
        check(f"{w} runs no install script from npm", not scripts, scripts or "")
    n = gh("/actions/workflows/stats.yml/runs?event=schedule&per_page=1")["total_count"]
    print(f"info  GitHub's own schedule has fired {n} times")


def page():
    s = json.loads(fetch(f"{SITE}/stats.json"))["summary"]
    hours = (time.time() - s["last_read"]) / 3600
    check("the page read the chain within two days", hours < 48, f"{hours:.0f} h ago")
    check("no transaction left unread", s["pending"] == 0, s["pending"] or "")
    pages = [""] + [f.removeprefix("web/public/") for f in TRACKED if f.startswith("web/public/") and f.endswith(".html")]
    for p in pages:
        faults = page_faults(fetch(f"{SITE}/{p}"))
        if p.startswith("archive/"):  # frozen as it was built, when the page still wrote its styles inline
            faults = [x for x in faults if x != "style-src 'self' 'unsafe-inline'"]
        check(f"/{p} loads and runs only our own files", not faults, faults or "")
    doc = fetch("https://raw.githubusercontent.com/emberian/pqtlsn/main/sol/DEVNET.md")
    m = re.search(r"^\| sol-pqtlsn \|.*?([1-9A-HJ-NP-Za-km-z]{32,44})", doc, re.M)
    check("upstream's devnet program is the one we read", bool(m) and m[1] == s["program"], m[1] if m else "not found in DEVNET.md")


def data():
    """The open data: what a reader downloads is whole, and is what the page says."""
    s = json.loads(fetch(f"{SITE}/stats.json"))["summary"]
    with tempfile.NamedTemporaryFile(suffix=".db") as f:
        f.write(fetch(f"{SITE}/index.db", raw=True))
        f.flush()
        db = sqlite3.connect(f"file:{f.name}?mode=ro", uri=True)
        check("the published index is sound", db.execute("PRAGMA integrity_check").fetchone()[0] == "ok")
        n = db.execute("SELECT COUNT(*) FROM tx").fetchone()[0]
        check("the published index holds what the page counts", n == s["transactions"], f"{n} and {s['transactions']}" if n != s["transactions"] else "")
        db.close()
    frozen = [f for f in TRACKED if f.startswith("web/public/archive/")]
    changed = [f for f in frozen if hashlib.sha256(fetch(f"{SITE}/{f.removeprefix('web/public/')}", raw=True)).digest() != hashlib.sha256((ROOT / f).read_bytes()).digest()]
    check(f"the archive's {len(frozen)} files are published as committed", not changed, changed or "")


def program():
    """The decoder is for the build that runs: read with another, every number could be wrong."""
    d = json.loads((ROOT / "indexer/deployment.json").read_text())
    revs = {d["rev"], json.loads((ROOT / "indexer/layouts.json").read_text())["rev"], *re.findall(r'pqtlsn-sol-wire = \{[^}]*rev = "(\w+)"', (ROOT / "indexer/Cargo.toml").read_text())}
    check("the decoder, its layouts and the deployment are of one commit", len(revs) == 1, revs if len(revs) > 1 else "")

    def account(address, **how):
        a = json.loads(fetch("https://api.devnet.solana.com", {"jsonrpc": "2.0", "id": 1, "method": "getAccountInfo", "params": [address, {"commitment": "finalized", **how}]}))
        return a["result"]["value"] and a["result"]["value"]["data"]

    head = account(d["program"], encoding="jsonParsed")
    state = head and account(head["parsed"]["info"]["programData"], encoding="base64", dataSlice={"offset": 4, "length": 8})
    slot = int.from_bytes(base64.b64decode(state[0]), "little") if state else None
    check("devnet runs the build we decode", slot == d["deploy_slot"], "" if slot == d["deploy_slot"] else f"deployed at slot {slot or 'none: closed'}, ours is of {d['deploy_slot']}: docs/REDEPLOY.md")


def checkout():
    """This checkout: the hooks run, nothing committed holds a secret, and every commit is under the public name."""
    git = lambda *a: subprocess.run(["git", "-C", str(ROOT), *a], capture_output=True, text=True).stdout
    check("the privacy hooks are on", git("config", "core.hooksPath").strip() == ".githooks")
    found = [f for f in TRACKED if not f.endswith(".db") and f != ".githooks/scan-secrets.sh" and subprocess.run([ROOT / ".githooks/scan-secrets.sh", ROOT / f], cwd=ROOT, capture_output=True).returncode]
    check("no secret or personal data in the files", not found, found or "")
    strange = {e for e in git("log", "--all", "--format=%ae%n%ce").split() if not e.endswith(f"+{OWNER}@users.noreply.github.com")}
    check("every commit is under the public name", not strange, f"{len(strange)} other address(es)" if strange else "")


def advisories():
    q, sources = [], set()
    for f in (f for f in TRACKED if Path(f).name in LOCKS):
        if f.endswith("Cargo.lock"):
            crates = [dict(re.findall(r'^(name|version|source) = "(.*)"$', b, re.M)) for b in (ROOT / f).read_text().split("[[package]]")[1:]]
            q += [("crates.io", p["name"], p["version"]) for p in crates if p.get("source", "").startswith("registry")]
            sources |= {re.split("[?#]", p["source"])[0] for p in crates if "source" in p}
        else:
            npm = {k: v for k, v in json.loads((ROOT / f).read_text())["packages"].items() if k}
            q += [("npm", k.rpartition("node_modules/")[2], v["version"]) for k, v in npm.items()]
            sources |= {"/".join(v.get("resolved", "no source").split("/")[:3]) for v in npm.values()}
    strange = sources - {"registry+https://github.com/rust-lang/crates.io-index", "git+https://github.com/emberian/pqtlsn", "https://registry.npmjs.org"}
    check("dependencies come only from crates.io, npm and upstream", not strange, strange or "")
    found = json.loads(fetch("https://api.osv.dev/v1/querybatch", {"queries": [{"package": {"ecosystem": e, "name": n}, "version": v} for e, n, v in q]}))["results"]
    hits = [f"{n} {v} {x['id']}" for (_, n, v), r in zip(q, found) for x in r.get("vulns", [])]
    check(f"no known advisory in {len(q)} dependencies", len(found) == len(q) and not hits, hits or "")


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


for part in (protections, access, alerts, workflows, page, data, program, checkout, advisories, coverage):
    try:
        part()
    except Exception as e:  # a check that cannot run is something to look at, not a pass
        check(f"{part.__name__} could not be checked", False, f"{type(e).__name__}: {e}")
print("all fine" if not bad else f"{bad} to look at")
sys.exit(bool(bad))
