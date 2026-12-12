#!/usr/bin/env python3
"""Is the project still safe and alive? Read-only: prints one line per check and changes nothing.

    scripts/security-check.py        exit 0: all fine; 1: something needs a look

Needs `gh`, logged in as the repository's owner. Checks GitHub's protections and alerts, who and what
has access, what outsiders sent, the workflows, the published page, and known advisories for every
crate and npm package in the lock files (asked of osv.dev by public package name and version).
"""
import json, re, subprocess, sys, time, urllib.request
from pathlib import Path

REPO = "mawftw/pqtlsn-explorer"
OWNER = REPO.split("/")[0]
SITE = "https://mawftw.github.io/pqtlsn-explorer"
ROOT = Path(__file__).resolve().parent.parent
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
    for w in ("ci.yml", "stats.yml"):
        runs = [r for r in gh(f"/actions/workflows/{w}/runs?branch=main&status=completed&per_page=1")["workflow_runs"]]
        check(f"last {w} run succeeded", bool(runs) and runs[0]["conclusion"] == "success", runs[0]["html_url"] if runs else "never ran")
    n = gh("/actions/workflows/stats.yml/runs?event=schedule&per_page=1")["total_count"]
    print(f"info  GitHub's own schedule has fired {n} times")


def page():
    s = json.loads(fetch(f"{SITE}/stats.json"))["summary"]
    hours = (time.time() - s["last_read"]) / 3600
    check("the page read the chain within two days", hours < 48, f"{hours:.0f} h ago")
    check("no transaction left unread", s["pending"] == 0, s["pending"] or "")
    check("the page has its content security policy", "Content-Security-Policy" in fetch(f"{SITE}/"))
    doc = fetch("https://raw.githubusercontent.com/emberian/pqtlsn/main/sol/DEVNET.md")
    m = re.search(r"^\| sol-pqtlsn \|.*?([1-9A-HJ-NP-Za-km-z]{32,44})", doc, re.M)
    check("upstream's devnet program is the one we read", bool(m) and m[1] == s["program"], m[1] if m else "not found in DEVNET.md")


def advisories():
    crates = [dict(re.findall(r'^(name|version|source) = "(.*)"$', b, re.M)) for b in (ROOT / "Cargo.lock").read_text().split("[[package]]")[1:]]
    q = [("crates.io", p["name"], p["version"]) for p in crates if p.get("source", "").startswith("registry")]
    npm = json.loads((ROOT / "web/package-lock.json").read_text())["packages"]
    q += [("npm", k.rpartition("node_modules/")[2], v["version"]) for k, v in npm.items() if k]
    found = json.loads(fetch("https://api.osv.dev/v1/querybatch", {"queries": [{"package": {"ecosystem": e, "name": n}, "version": v} for e, n, v in q]}))["results"]
    hits = [f"{n} {v} {x['id']}" for (_, n, v), r in zip(q, found) for x in r.get("vulns", [])]
    check(f"no known advisory in {len(q)} dependencies", len(found) == len(q) and not hits, hits or "")


for part in (protections, access, alerts, workflows, page, advisories):
    try:
        part()
    except Exception as e:  # a check that cannot run is something to look at, not a pass
        check(f"{part.__name__} could not be checked", False, f"{type(e).__name__}: {e}")
print("all fine" if not bad else f"{bad} to look at")
sys.exit(bool(bad))
