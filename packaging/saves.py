#!/usr/bin/env python3
"""Makes assets/saves.txt.gz, where the games keep their saves, from the manifest of Ludusavi.

    curl -LO https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml
    python3 packaging/saves.py manifest.yaml

One line per game: its Steam AppID, and the places. "w " is for the game in Proton and "l " for a Linux one. The start
of a path is "game/", "home/" (Linux) or a folder of the Windows user. "*" and "?" match any name. Needs PyYAML.
"""
import gzip
import re
import sys

import yaml

WINDOWS = {
    "<home>": "",
    "<winDocuments>": "Documents/",
    "<winAppData>": "AppData/Roaming/",
    "<winLocalAppData>": "AppData/Local/",
    "<winLocalAppDataLow>": "AppData/LocalLow/",
    "<base>": "game/",
}
LINUX = {"<home>": "home/", "<xdgConfig>": "home/.config/", "<xdgData>": "home/.local/share/", "<base>": "game/"}
# Folders of many programs: never a place by themselves.
SHARED = re.compile(
    r"(game|home|Documents|Saved Games|AppData|(home/)?\.(config|local|cache)|home/\.local/share|home/\.config/unity3d"
    r"|AppData/(Roaming|Local|LocalLow)|(Documents|AppData/\w+)/(My Games|Packages|Temp|Unity|Microsoft|Steam))",
    re.I,
)
# Of the game or of its mods, and not only saves.
NOT_SAVES = re.compile(r"game/(data|bin|content|documents|resources|assets)|.*/(local)?mods(/.*)?|.* \(.*mode\)", re.I)


def place(path, starts):
    start, slash, rest = path.partition("/")
    if start not in starts or not slash:
        return None
    # The rest of a path under the number of the user: any number.
    rest = re.sub(r"<(storeUserId|storeGameId|osUserName)>", "*", rest).rstrip("/")
    parts = (starts[start] + rest).split("/")
    bad = any(p in ("", ".", "..", "**") or re.search(r'[<>\[\]|\t\n:"\\]', p) for p in parts)
    fixed = []
    for p in parts:
        if re.search(r"[*?]", p):
            break
        fixed.append(p)
    whole = "/".join(parts)
    # "*" right inside a shared folder would match everybody's.
    if bad or SHARED.fullmatch(whole) or NOT_SAVES.fullmatch(whole) or (len(fixed) < len(parts) and SHARED.fullmatch("/".join(fixed)) and "*" == parts[len(fixed)].strip(".")):
        return None
    return whole


def main():
    with open(sys.argv[1], encoding="utf-8") as f:
        games = yaml.load(f, Loader=getattr(yaml, "CSafeLoader", yaml.SafeLoader))
    lines = {}
    for g in games.values():
        appid = ((g or {}).get("steam") or {}).get("id")
        if not appid:
            continue
        found = set()
        for path, d in (g.get("files") or {}).items():
            if "save" not in ((d or {}).get("tags") or []):
                continue
            when = [w for w in (d.get("when") or [{}]) if w.get("store", "steam") == "steam"]
            for os, letter, starts in (("windows", "w", WINDOWS), ("linux", "l", LINUX)):
                if any(w.get("os", os) == os for w in when):
                    p = place(path, starts)
                    if p and not (os == "windows" and p.startswith(".")):
                        found.add(f"{letter} {p}")
        if found:
            lines.setdefault(int(appid), set()).update(found)
    text = "".join(f"{appid}\t" + "\t".join(sorted(l)) + "\n" for appid, l in sorted(lines.items()))
    with open("assets/saves.txt.gz", "wb") as f, gzip.GzipFile(fileobj=f, mode="wb", compresslevel=9, mtime=0, filename="") as z:
        z.write(text.encode())
    print(len(lines), "games,", len(text), "bytes")


if __name__ == "__main__":
    main()
