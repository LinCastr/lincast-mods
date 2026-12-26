#!/usr/bin/env python3
"""Makes assets/eldenring.txt.gz: the fields of each table (param) in the regulation.bin of ELDEN RING, which
`src/regulation.rs` needs to join the tables of several mods.

They come from the definitions of Smithbox (https://github.com/vawser/Smithbox, GPL-3.0-or-later, by Vawser and
its contributors), folder src/Smithbox.Data/Assets/PARAM/ER/Defs. Only what the app uses stays: the type and the
name of each field, and the versions of the game that have it.

    packaging/eldenring.py <folder Defs>
"""

import gzip
import pathlib
import sys
import xml.etree.ElementTree as ET


def fields(root):
    for f in root.iter("Field"):
        what = " ".join(f.get("Def").split("=")[0].split())
        first, removed = f.get("FirstVersion", ""), f.get("RemovedVersion", "")
        yield f"{what} @{first}-{removed}" if first or removed else what


def main():
    out, seen = [], set()
    for p in sorted(pathlib.Path(sys.argv[1]).glob("*.xml")):
        root = ET.parse(p).getroot()
        name = root.findtext("ParamType")
        if name in seen:
            sys.exit(f"{p}: {name} is there twice")
        seen.add(name)
        out += [f">{name}", *fields(root)]
    to = pathlib.Path(__file__).parent.parent / "assets/eldenring.txt.gz"
    to.write_bytes(gzip.compress("\n".join(out).encode(), 9, mtime=0))
    print(f"{len(seen)} tables, {len(out) - len(seen)} fields, {to.stat().st_size} bytes")


if __name__ == "__main__":
    main()
