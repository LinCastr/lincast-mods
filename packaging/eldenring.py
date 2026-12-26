#!/usr/bin/env python3
"""Makes what the app needs to know about the files of ELDEN RING, from Smithbox (https://github.com/vawser/Smithbox,
GPL-3.0-or-later, by Vawser and its contributors):

- assets/eldenring.txt.gz: the fields of each table (param) in regulation.bin, which `src/regulation.rs` needs to join the
  tables of several mods. Only what the app uses stays: the type and the name of each field, and the versions of the
  game that have it.
- assets/eldenring-versions.zst: what changed in the tables from each version of the game to the next one, a line of
  JSON for each, for `src/upgrade.rs`.
- assets/eldenring-keys.txt: the public keys that the game reads its archives with, for `src/archive.rs`.

    packaging/eldenring.py <folder of Smithbox>

Python 3.14 or newer.
"""

import base64
import gzip
import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ET
from compression import zstd

ASSETS = pathlib.Path(__file__).parent.parent / "assets"


def fields(root):
    for f in root.iter("Field"):
        what = " ".join(f.get("Def").split("=")[0].split())
        first, removed = f.get("FirstVersion", ""), f.get("RemovedVersion", "")
        yield f"{what} @{first}-{removed}" if first or removed else what


def save(name, data, what):
    (ASSETS / name).write_bytes(data)
    print(f"{name}: {what}, {len(data)} bytes")


def definitions(folder):
    out, seen = [], set()
    for p in sorted(folder.glob("*.xml")):
        root = ET.parse(p).getroot()
        name = root.findtext("ParamType")
        if name in seen:
            sys.exit(f"{p}: {name} is there twice")
        seen.add(name)
        out += [f">{name}", *fields(root)]
    save("eldenring.txt.gz", gzip.compress("\n".join(out).encode(), 9, mtime=0), f"{len(seen)} tables, {len(out) - len(seen)} fields")


def versions(folder):
    all_ = sorted((json.loads(p.read_text()) for p in folder.glob("*.json")), key=lambda d: d["FromVersion"])
    for a, b in zip(all_, all_[1:]):
        if a["ToVersion"] != b["FromVersion"]:
            sys.exit(f"nothing goes from {a['ToVersion']} to {b['FromVersion']}")
    # The versions come first: the app reads only the lines that it needs.
    lines = [f"{d['FromVersion']} {d['ToVersion']} " + json.dumps({k: v for k, v in d.items() if k not in ("Format", "Game", "Generator")}, separators=(",", ":")) for d in all_]
    options = {zstd.CompressionParameter.compression_level: 19, zstd.CompressionParameter.window_log: 25}
    save("eldenring-versions.zst", zstd.compress("\n".join(lines).encode(), options=options), f"{all_[0]['FromVersion']} to {all_[-1]['ToVersion']}")


def der(data, at):
    """An integer of a key: its value, and where the next one is."""
    size, at = data[at + 1], at + 2
    if size & 0x80:
        n = size & 0x7F
        size, at = int.from_bytes(data[at : at + n]), at + n
    return int.from_bytes(data[at : at + size]), at + size


def keys(source):
    part = source.read_text().split("EldenRingKeys =", 1)[1].split("};", 1)[0]
    out = []
    for name, pem in re.findall(r'\["(Data\d|DLC)"\] =\s*@"-----BEGIN RSA PUBLIC KEY-----(.*?)-----END', part, re.S):
        data = base64.b64decode(pem)
        n, at = der(data, 4)
        out.append(f"{name} {n:x} {der(data, at)[0]:x}")
    save("eldenring-keys.txt", ("\n".join(out) + "\n").encode(), f"{len(out)} keys")


def main():
    src = pathlib.Path(sys.argv[1]) / "src"
    tables = src / "Smithbox.Data/Assets/PARAM/ER"
    definitions(tables / "Defs")
    versions(tables / "Upgrader Diffs")
    keys(src / "Andre/Andre.Formats/Util/ArchiveKeys.cs")


if __name__ == "__main__":
    main()
