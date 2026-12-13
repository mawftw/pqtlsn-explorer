#!/usr/bin/env python3
"""Where someone is: IP addresses, Windows user paths, coordinates, and image metadata that can carry a place.

Used by scan-secrets.sh (the lines a commit adds), by pre-commit (images a commit adds) and by
scripts/security-check.py (what the site publishes). Prints only the kind of finding and its line, never the value.

  privacy.py FILE           text: exit 1 and "kind (line N)" for each finding
  privacy.py --image FILE   an image: exit 1 if it carries EXIF, XMP, GPS, text or comment metadata
  privacy.py --strip FILE   remove that metadata from a JPEG or PNG in place
"""
import ipaddress
import re
import sys

# Addresses that name no one: loopback, any, and the ranges set aside for documentation (RFC 5737, RFC 3849).
ALLOWED = {ipaddress.ip_address(a) for a in ("127.0.0.1", "::1", "::")} | {ipaddress.IPv4Address(0)}  # and any
DOCS = [ipaddress.ip_network(n) for n in ("192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24", "2001:db8::/32")]

# Written to slip past a scan: 192[.]0[.]2[.]1, 192(.)0(.)2(.)1, 192 dot 0 dot 2 dot 1.
DEFANGED = re.compile(r"\s*(?:\[\.\]|\(\.\)|\[dot\]|\(dot\)|\{\.\})\s*", re.I)
V4 = re.compile(r"(?<![\w.])(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?!\w)(?!\.\d)")
V6 = re.compile(r"(?<![\w:.])\[?([0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7}(?::\d{1,3}(?:\.\d{1,3}){3})?)\]?(?![\w:])")
WINDOWS = re.compile(r"\b[A-Za-z]:(?:\\{1,2}|/)Users(?:\\{1,2}|/)[^\\/\s\"']+|/mnt/[A-Za-z]/Users/[^/\s\"']+", re.I)
NUM = r"[-+]?\d{1,3}\.\d+"
PAIR = re.compile(rf"(?<![\w.])({NUM})\s*°?\s*([NS])?\s*[,;/ ]\s*({NUM})\s*°?\s*([EW])?(?![\w.])", re.I)
NAMED = re.compile(r"\b(?:lat|latitude|lon|lng|long|longitude)[\"']?\s*[:=]\s*[\"']?[-+]?\d{1,3}\.\d{2,}", re.I)
DMS = re.compile(r"\d{1,3}\s*°\s*\d{1,2}\s*['′]\s*(?:\d{1,2}(?:\.\d+)?\s*[\"″]\s*)?[NSEW]\b", re.I)


def _named(a):
    a = ipaddress.ip_address(a)
    a = getattr(a, "ipv4_mapped", None) or a
    return a not in ALLOWED and not any(a in n for n in DOCS)


def ip_addresses(text):
    text = DEFANGED.sub(".", text)
    found = []
    for m in V4.finditer(text):
        parts = [int(p) for p in m.groups()]  # an address written with leading zeros is still one
        if all(p <= 255 for p in parts) and _named(".".join(map(str, parts))):
            found.append(m.start())
    for m in V6.finditer(text):
        token = m.group(1)
        if token.count(":") < 2 or not re.search(r"\d", token):
            continue  # Rust paths (Self::new, dead::beef) and times (12:34:56) are not addresses
        try:
            if _named(token):
                found.append(m.start())
        except ValueError:
            pass
    return found


def windows_paths(text):
    return [m.start() for m in WINDOWS.finditer(text)]


def coordinates(text):
    found = [m.start() for m in NAMED.finditer(text)] + [m.start() for m in DMS.finditer(text)]
    for m in PAIR.finditer(text):
        lat, ns, lon, ew = m.groups()
        decimals = min(len(lat.split(".")[1]), len(lon.split(".")[1]))
        # Four decimals is about ten metres; with N/S and E/W written, two are enough to mean a place.
        if abs(float(lat)) <= 90 and abs(float(lon)) <= 180 and (decimals >= 4 or (ns and ew and decimals >= 2)):
            found.append(m.start())
    return found


KINDS = (("ip address", ip_addresses), ("windows user path", windows_paths), ("coordinates", coordinates))


def find(text):
    """[(kind, line)] for every place-revealing thing in text."""
    starts = [0] + [m.end() for m in re.finditer("\n", text)]
    line = lambda pos: sum(1 for s in starts if s <= pos)
    return sorted({(kind, line(p)) for kind, f in KINDS for p in f(text)}, key=lambda x: (x[1], x[0]))


def image_metadata(data):
    """Names of metadata blocks in an image that can carry a place or a person: EXIF, XMP, IPTC, text, comments."""
    found = set()
    if b"Exif\x00\x00" in data[:1 << 20] or data[:4] in (b"II*\x00", b"MM\x00*"):
        found.add("EXIF")
    if b"http://ns.adobe.com/xap/1.0/" in data or b"<x:xmpmeta" in data:
        found.add("XMP")
    if b"GPSLatitude" in data or b"exif:GPS" in data:
        found.add("GPS")
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        found |= {c.decode() for c in _png_chunks(data) if c in (b"eXIf", b"tEXt", b"iTXt", b"zTXt", b"tIME")}
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP" and (b"EXIF" in data or b"XMP " in data):
        found.add("WebP metadata")
    if data[:2] == b"\xff\xd8" and (b"Photoshop 3.0" in data or b"\xff\xed" in data[:65536]):
        found.add("IPTC")
    if data[:2] == b"\xff\xd8" and 0xFE in _jpeg_markers(data):
        found.add("comment")
    if data[:6] in (b"GIF87a", b"GIF89a") and 0xFE in _gif_extensions(data):
        found.add("comment")
    return sorted(found)


def _jpeg_markers(data):
    """The markers of a JPEG's segments before the picture itself (0xFE: comment)."""
    i = 2
    while i + 4 <= len(data) and data[i] == 0xFF and data[i + 1] != 0xDA:
        yield data[i + 1]
        i += 2 + int.from_bytes(data[i + 2:i + 4], "big")


def _gif_extensions(data):
    """The labels of a GIF's extension blocks (0xFE: comment)."""
    table = lambda flags: 3 << ((flags & 7) + 1) if flags & 0x80 else 0
    i = 13 + table(data[10]) if len(data) > 10 else len(data)
    while i < len(data):
        if data[i] == 0x21 and i + 1 < len(data):  # an extension: its label, then data sub-blocks
            yield data[i + 1]
            i += 2
        elif data[i] == 0x2C and i + 9 < len(data):  # an image: its descriptor, colour table, code size, sub-blocks
            i += 11 + table(data[i + 9])
        else:
            return
        while i < len(data) and data[i]:
            i += data[i] + 1
        i += 1


def _png_chunks(data):
    i = 8
    while i + 8 <= len(data):
        n = int.from_bytes(data[i:i + 4], "big")
        yield data[i + 4:i + 8]
        i += 12 + n


def strip(data):
    """The image without its metadata: JPEG keeps only what draws it, PNG drops its text, time and EXIF chunks."""
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        out, i = bytearray(data[:8]), 8
        while i + 8 <= len(data):
            n = int.from_bytes(data[i:i + 4], "big")
            if data[i + 4:i + 8] not in (b"eXIf", b"tEXt", b"iTXt", b"zTXt", b"tIME"):
                out += data[i:i + 12 + n]
            i += 12 + n
        return bytes(out)
    if data[:2] == b"\xff\xd8":
        out, i = bytearray(b"\xff\xd8"), 2
        while i + 4 <= len(data) and data[i] == 0xFF:
            marker = data[i + 1]
            if marker == 0xDA:  # start of scan: the picture itself, to the end
                return bytes(out + data[i:])
            n = int.from_bytes(data[i + 2:i + 4], "big")
            if not (0xE1 <= marker <= 0xEF or marker == 0xFE):  # APP1..APP15 and comments go; APP0 (JFIF) stays
                out += data[i:i + 2 + n]
            i += 2 + n
        raise ValueError("not a JPEG this can read")
    raise ValueError("only JPEG and PNG are stripped here: convert the image to PNG first")


def main(argv):
    if len(argv) == 3 and argv[1] in ("--image", "--strip"):
        data = open(argv[2], "rb").read()
        if argv[1] == "--strip":
            open(argv[2], "wb").write(strip(data))
            data = open(argv[2], "rb").read()
        meta = image_metadata(data)
        for m in meta:
            print(f"image metadata: {m}")
        return 1 if meta else 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    found = find(open(argv[1], encoding="utf-8", errors="replace").read())
    for kind, line in found:
        print(f"{kind} (line {line})")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
