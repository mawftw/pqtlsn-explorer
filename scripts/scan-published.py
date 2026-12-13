#!/usr/bin/env python3
"""Secrets and personal data in what the site publishes, by the commit hooks' own patterns (.githooks/scan-secrets.sh, which
runs privacy.py too): a page, a data file and a commit are held to the same. A binary file (an SQLite index) is read as
text with what does not decode replaced, as the hooks' scan stops at the first byte that is not UTF-8.

    scripts/scan-published.py FILE...     exit 1 and "kind in FILE" for each finding: only the kind, never the value

Used by scripts/security-check.py on the published site and by the stats workflow on the files it is about to publish.
"""
import re, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def findings(published):
    """["kind in name"] for every finding in `published` ({name: text or bytes}), sorted."""
    found = set()
    with tempfile.TemporaryDirectory() as d:
        f = Path(d) / "published"
        for name, text in published.items():
            f.write_text(text.decode("utf-8", "replace") if isinstance(text, bytes) else text, "utf-8")
            p = subprocess.run([ROOT / ".githooks/scan-secrets.sh", f], cwd=ROOT, capture_output=True, text=True)
            kinds = {m[1] for m in re.finditer(r"^(.+) \(line \d+\)$", p.stderr, re.M)}
            if p.returncode and not kinds:
                kinds = {"a scan that did not run"}
            found |= {f"{k} in {name}" for k in kinds}
    return sorted(found)


if __name__ == "__main__":
    found = findings({f: Path(f).read_bytes() for f in sys.argv[1:]})
    print("\n".join(found) or f"nothing found in {len(sys.argv) - 1} files")
    sys.exit(bool(found) or len(sys.argv) < 2)
