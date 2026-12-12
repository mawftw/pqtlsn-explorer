#!/usr/bin/env python3
"""Is the project still safe and alive? Read-only: prints one line per check and changes nothing.

    scripts/security-check.py        exit 0: all fine; 1: something needs a look

Needs `gh`, logged in as the repository's owner. Checks GitHub's protections and alerts, who and what
has access, what outsiders sent, the workflows, the published page, and known advisories for every
crate and npm package in the lock files (asked of osv.dev by public package name and version).

It grows with the project: workflows, lock files and published pages are found, not listed, and
`coverage` reports a part of the repository that nobody has thought about here yet. A change that
adds such a part adds its checks, and its entry in PARTS, in the same commit.
"""
import json, re, subprocess, sys, time, urllib.error, urllib.request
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
    p = subprocess.run(["gh", "api", f"repos/{REPO}{path}"] + (["--paginate", "--slurp"] if paginate else []), capture_output=True, text=True)
    if p.returncode:
        if "HTTP 404" in p.stderr:
            return None
        raise RuntimeError(p.stderr.strip()[:200])
    if not p.stdout.strip():
        return {}
    d = json.loads(p.stdout)
    return [x for page in d for x in page] if paginate else d


def has_policy(url):
    try:
        return "Content-Security-Policy" in fetch(url)
    except urllib.error.HTTPError:
        return False  # not published yet, or gone


def fetch(url, data=None):
    req = urllib.request.Request(url, json.dumps(data).encode() if data else None, {"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read().decode()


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
    n = gh("/actions/workflows/stats.yml/runs?event=schedule&per_page=1")["total_count"]
    print(f"info  GitHub's own schedule has fired {n} times")


def page():
    s = json.loads(fetch(f"{SITE}/stats.json"))["summary"]
    hours = (time.time() - s["last_read"]) / 3600
    check("the page read the chain within two days", hours < 48, f"{hours:.0f} h ago")
    check("no transaction left unread", s["pending"] == 0, s["pending"] or "")
    pages = [""] + [f.removeprefix("web/public/") for f in TRACKED if f.startswith("web/public/") and f.endswith(".html")]
    bare = [p for p in pages if not has_policy(f"{SITE}/{p}")]
    check(f"all {len(pages)} published pages have a content security policy", not bare, bare or "")
    doc = fetch("https://raw.githubusercontent.com/emberian/pqtlsn/main/sol/DEVNET.md")
    m = re.search(r"^\| sol-pqtlsn \|.*?([1-9A-HJ-NP-Za-km-z]{32,44})", doc, re.M)
    check("upstream's devnet program is the one we read", bool(m) and m[1] == s["program"], m[1] if m else "not found in DEVNET.md")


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


for part in (protections, access, alerts, workflows, page, advisories, coverage):
    try:
        part()
    except Exception as e:  # a check that cannot run is something to look at, not a pass
        check(f"{part.__name__} could not be checked", False, f"{type(e).__name__}: {e}")
print("all fine" if not bad else f"{bad} to look at")
sys.exit(bool(bad))
