#!/usr/bin/env python3
"""Hostile input for privacy.py. The addresses, paths and places below are built at run time, so this file holds none."""
import importlib.util
import os
import subprocess
import sys
sys.dont_write_bytecode = True
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("privacy", HERE / "privacy.py")
p = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)
d, c = ".", ":"
v4 = d.join(["81", "64", "12", "7"])  # an address that is not set aside for anything
v6 = c.join(["2a02", "2f0d", "1", "", "9"])
lat, lon = "41" + d + "0082", "28" + d + "9784"
failures = []


def expect(kind, text, want):
    got = sorted({k for k, _ in p.find(text)})
    if got != want:
        failures.append(f"{kind}: {text!r} gave {got}, wanted {want}")


# Each is found, however it is written.
for t in [v4, f"was {v4}.", f"{v4}:443", f"http://{v4}/x", f"({v4})", "0" + v4.replace(d, d + "0", 1),
          v4.replace(d, "[.]"), v4.replace(d, " (.) "), v4.replace(d, "[dot]"), f"ip={v4}\n",
          v6, v6.upper(), f"[{v6}]:8080", "fe80" + c * 2 + "1%eth0", c * 2 + "ffff" + c + v4, "x " + v6 + " y"]:
    expect("ip", t, ["ip address"])
# Set aside or not addresses: not found.
for t in ["127.0.0.1", d.join("0" * 4) + ":47910", "::1", "192.0.2.17", "198.51.100.1", "203.0.113.250", "2001:db8::5",
          "v1.2.3.4x", "1.2.3", "requests/2.32.3/json", "1.2.3.4.5", "999.1.1.1", "std::net::IpAddr", "Self::new",
          "dead::beef", "12:34:56", "aa:bb:cc:dd:ee:ff", "10.1038/nature12373", "slot 532480927"]:
    expect("not ip", t, [])
# Windows user folders, in the forms a log or a JSON string carries them.
for t in ["C:" + "\\Users\\someone\\Desktop", "c:" + "/users/someone", "D:" + "\\\\Users\\\\someone", "/mnt/c/Us" + "ers/someone/x",
          "/mnt/d/Us" + "ers/someone", "path=C:" + "\\Users\\x"]:
    expect("windows", t, ["windows user path"])
for t in ["C:" + "\\Program Files\\x", "/mnt/data/x", "Users of the page"]:
    expect("not windows", t, [])
# Places.
for t in [f"{lat}, {lon}", f"{lat},{lon}", f"-33{d}8688 151{d}2093", f"geo:{lat},{lon}", f"@{lat},{lon},15z",
          f"lat: 41{d}01", f'"latitude": {lat}', f"lng=28{d}97", "41°00" + "'29.5\"N 28°58'43.4\"E", f"41{d}01° N, 28{d}98° E",
          f"[{lon}, {lat}]"]:
    expect("coordinates", t, ["coordinates"])
for t in ["1.082", "seconds 5.5, 25.4", "0.25, 0.30", "fees 635.93 4", "123.4567, 456.7890", "version 2.32.3",
          "rate 1.082 at 02:50"]:
    expect("not coordinates", t, [])
# It reports the kind and the line, never the value.
out = subprocess.run([sys.executable, "-I", HERE / "privacy.py", "/dev/stdin"], input=f"a\nb {v4}\n", capture_output=True, text=True)
if out.returncode != 1 or out.stdout.strip() != "ip address (line 2)" or v4 in out.stdout + out.stderr:
    failures.append(f"command line: {out.returncode} {out.stdout!r}")

# Images: metadata found, then stripped.
png = b"\x89PNG\r\n\x1a\n"
chunk = lambda t, b: len(b).to_bytes(4, "big") + t + b + b"\0\0\0\0"
clean_png = png + chunk(b"IHDR", bytes(13)) + chunk(b"IDAT", b"x") + chunk(b"IEND", b"")
jpeg = lambda *segs: b"\xff\xd8" + b"".join(m + (len(b) + 2).to_bytes(2, "big") + b for m, b in segs) + b"\xff\xda\x00\x02picture\xff\xd9"
cases = {
    "jpeg exif": jpeg((b"\xff\xe0", b"JFIF\0"), (b"\xff\xe1", b"Exif\0\0GPSLatitude")),
    "jpeg xmp": jpeg((b"\xff\xe1", b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>")),
    "jpeg comment and iptc": jpeg((b"\xff\xed", b"Photoshop 3.0\0")),
    "png exif": png + chunk(b"IHDR", bytes(13)) + chunk(b"eXIf", b"MM\0*") + chunk(b"IEND", b""),
    "png text": png + chunk(b"IHDR", bytes(13)) + chunk(b"tEXt", b"Location\0x") + chunk(b"IEND", b""),
}
for name, data in cases.items():
    if not p.image_metadata(data):
        failures.append(f"image {name}: metadata not found")
    elif p.image_metadata(p.strip(data)):
        failures.append(f"image {name}: still there after strip: {p.image_metadata(p.strip(data))}")
if p.image_metadata(clean_png) or p.strip(clean_png) != clean_png:
    failures.append("a clean PNG was flagged or changed")
if not p.image_metadata(b"RIFF\0\0\0\0WEBPVP8XEXIF") or not p.image_metadata(b"MM\0*tiff"):
    failures.append("WebP or TIFF metadata not found")

# The pre-commit hook refuses an image with metadata, and lets the stripped one in.
with tempfile.TemporaryDirectory() as tmp:
    run = lambda *a: subprocess.run(["git", *a], cwd=tmp, capture_output=True, text=True)
    run("init", "-q")
    run("config", "core.hooksPath", str(HERE))
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.org", GIT_COMMITTER_NAME="t",
               GIT_COMMITTER_EMAIL="t@example.org", TZ="UTC")
    Path(tmp, "a.jpg").write_bytes(cases["jpeg exif"])
    run("add", "a.jpg")
    if subprocess.run(["git", "commit", "-qm", "image"], cwd=tmp, env=env, capture_output=True).returncode == 0:
        failures.append("pre-commit let an image with EXIF in")
    Path(tmp, "a.jpg").write_bytes(p.strip(cases["jpeg exif"]))
    run("add", "a.jpg")
    r = subprocess.run(["git", "commit", "-qm", "image"], cwd=tmp, env=env, capture_output=True, text=True)
    if r.returncode != 0:
        failures.append(f"pre-commit refused a stripped image: {r.stderr.strip()}")
    Path(tmp, "b.txt").write_text(f"server {v4}\n")
    run("add", "b.txt")
    if subprocess.run(["git", "commit", "-qm", "text"], cwd=tmp, env=env, capture_output=True).returncode == 0:
        failures.append("pre-commit let an IP address in")

# Private words: in this repository's .git, and in the .git of the repository the hooks belong to (a work clone that
# borrows them). Matched without regard to case, Turkish letters included. The word is made up.
word = "Zar" + "növağa"
with tempfile.TemporaryDirectory() as home, tempfile.TemporaryDirectory() as clone:
    import shutil
    shutil.copytree(HERE, Path(home, ".githooks"), ignore=shutil.ignore_patterns("__pycache__"))
    for d in (home, clone):
        subprocess.run(["git", "init", "-q"], cwd=d)
    Path(home, ".git", "private-words").write_text(word + "\n")
    subprocess.run(["git", "config", "core.hooksPath", str(Path(home, ".githooks"))], cwd=clone)
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.org", GIT_COMMITTER_NAME="t",
               GIT_COMMITTER_EMAIL="t@example.org", TZ="UTC")
    for i, text in enumerate([f"we met in {word}", f"we met in {word.upper()}", "nothing here"]):
        Path(clone, f"{i}.txt").write_text(text + "\n")
        subprocess.run(["git", "add", f"{i}.txt"], cwd=clone)
        ok = subprocess.run(["git", "commit", "-qm", f"t{i}"], cwd=clone, env=env, capture_output=True).returncode == 0
        if ok != (text == "nothing here"):
            failures.append(f"private word in a borrowing clone: {text!r} {'let in' if ok else 'refused'}")
        if not ok:
            subprocess.run(["git", "rm", "-q", "--cached", f"{i}.txt"], cwd=clone)

print("\n".join(failures) or "all found")
sys.exit(1 if failures else 0)
