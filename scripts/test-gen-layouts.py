#!/usr/bin/env python3
"""The lockfile attestation's layout generator (gen-lockfile-layouts.py) reads the pinned crate's documentation to the
committed indexer/layouts-lockfile.json, and stops on each broken copy of it: an item, a field, an account, a condition or a
dispatch line it cannot read, or one that does not match the program. The pinned sources come from cargo's own checkout of
the indexer's dependency (`cargo metadata`)."""
import importlib.util, json, re, subprocess, sys
from pathlib import Path

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("gen", ROOT / "scripts/gen-lockfile-layouts.py")
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)

meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--manifest-path", str(ROOT / "Cargo.toml")], check=True, capture_output=True, text=True).stdout)
(crate,) = [p for p in meta["packages"] if p["name"] == "pqtlsn-lockfile-attestation"]
src = Path(crate["manifest_path"]).parent / "src"
LIB, PROGRAM = (src / "lib.rs").read_text(), (src / "program.rs").read_text()
WANT = json.loads((ROOT / "indexer/layouts-lockfile.json").read_text())
# The revision the indexer pins, not the one the checked file names: a stale file must not pass.
REV = re.search(r'pqtlsn-lockfile-attestation = \{[^}]*rev = "([0-9a-f]{40})"', (ROOT / "indexer/Cargo.toml").read_text())[1]
failed = 0


def outcome(lib, program):
    try:
        return gen.parse(REV, lib, program)
    except SystemExit as e:
        return f"stops: {e}"


def expect(name, ok):
    global failed
    failed += not ok
    print(f"{'ok  ' if ok else 'FAIL'}  {name}")


expect("the pinned crate gives the committed layouts", outcome(LIB, PROGRAM) == WANT)

LIB_BREAKS = [
    ("Instructions (`tag u8` first):", "Instructions:"),
    ("* 2 `Fill {index u16, at}`", "* 2 `Fill {index u16, at}"),
    ("* 7 `Sweep", "* 7 Sweep"),
    ("* 3 `Seal", "* 2 `Seal"),
    ("* 3 `Seal", "* 3 `Fill"),
    ("`Fill {index u16, at}`", "`Fill {index u24, at}`"),
    ("`Fill {index u16, at}`", "`Fill {index u16, at, more}`"),
    ("`Fill {index u16, at}`", "`Fill {index u16, index u16, at}`"),
    ("n u8, n x (crate_len u8, crate,", "n u8, m x (crate_len u8, crate,"),
    ("n u8, n x (crate_len u8, crate,", "n u8, n x (crate,"),
    ("n u8, n x (crate_len u8, crate,", "n u8, n x ((crate_len u8, crate,"),
    ("`[payer s,\n//!   attestation w]`", "`[payer x,\n//!   attestation w]`"),
    ("`[attestation w, artifact]`", "`[attestation w, ]`"),
    ("`[attestation w, artifact]`", "`[attestation w, attestation]`"),
    ("and optionally `[authority s]`", "and maybe `[authority s]`"),
    ("and optionally `[authority s]`", "and optionally `[authority s, ]`"),
    ("one `requester_token w` per counted seat", "two `requester_token w` per counted seat"),
    ("one `requester_token w` per counted seat", "one `requester_token q` per counted seat"),
    ("(and for [`YANKED`] `at`, for [`ADVISORY`] `first u16, n u16`)", "(and for [`YANKED`] `at`, for [`ADVISORY`] `first u16, n u24`)"),
    ("(and for [`YANKED`] `at`, for [`ADVISORY`] `first u16, n u16`)", "(and for [`YANKD`] `at`, for [`ADVISORY`] `first u16, n u16`)"),
    ("(and for [`YANKED`] `at`, for [`ADVISORY`] `first u16, n u16`)", "(and for [`YANKED`] `at`, else `first u16, n u16`)"),
    ("(and for [`YANKED`] `at`, for [`ADVISORY`] `first u16, n u16`)", "(and for [`YANKED`] `at`, for [`YANKED`] `first u16, n u16`)"),
    ("`Flag {index u16, kind u8}`", "`Flag {index u16, sort u8}`"),
    ("pub const ADVISORY: u8 = 2;", "pub const ADVISORY: u16 = 2;"),
    ("pub const ADVISORY: u8 = 2;", "pub const ADVISORY: u8 = 1;"),
    # A line that ends an item early leaves the next one without an item to belong to.
    ("`[payer s w, attestation s w, sentry, subject,\n", "`[payer s w, attestation s w, sentry, subject;\n"),
    # An account list in an item's text is one the generator did not read.
    (", anyone, while POSTING:", ", anyone, while POSTING, with `[extra w]`:"),
    ("`[caller s, attestation w, osv_sentry, request]`,\n//!   anyone:", "`[caller s, attestation w, osv_sentry, request]` and `[extra w]`,\n//!   anyone:"),
]
PROGRAM_BREAKS = [
    ("8 => reuse(id, a, d),", "8 => reuse(id, a, d, x),"),
    ("7 => sweep(id, a, d),", "7 => sweeps(id, a, d),"),
    ("8 => reuse(id, a, d),", "8 => reuse(id, a, d),\n        9 => extra(id, a, d),"),
    ("8 => reuse(id, a, d),", ""),
    ("match op {", "match tag {"),
    # Any other tag is refused; a wildcard that runs a handler is a dispatch the layouts do not list.
    ("_ => Err(no(refuse::TERMS)),", "_ => reuse(id, a, d),"),
]
for old, new in LIB_BREAKS:
    got = outcome(LIB.replace(old, new), PROGRAM)
    expect(f"lib.rs {old[:50]!r} -> {new[:50]!r}: {str(got)[:90] if isinstance(got, str) else 'read'}", LIB.count(old) == 1 and isinstance(got, str))
for old, new in PROGRAM_BREAKS:
    got = outcome(LIB, PROGRAM.replace(old, new))
    expect(f"program.rs {old[:40]!r} -> {new[:40]!r}: {str(got)[:90] if isinstance(got, str) else 'read'}", PROGRAM.count(old) == 1 and isinstance(got, str))

print("all noticed" if not failed else f"{failed} failed")
sys.exit(bool(failed))
