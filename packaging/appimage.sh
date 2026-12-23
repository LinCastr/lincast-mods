#!/bin/sh
# Makes the AppImage from a compiled program: appimage.sh <program> <output.AppImage>
# The tools are pinned by checksum. Needs curl and x86_64.
set -eu
bin=$(realpath "$1") out=$(realpath -m "$2") here=$(dirname "$(realpath "$0")")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fetch() { # <address> <sha256> <file>
    curl -fsSL -o "$tmp/$3" "$1"
    echo "$2  $tmp/$3" | sha256sum -c --quiet
}
fetch https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
    ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 appimagetool
fetch https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
    2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d runtime
chmod +x "$tmp/appimagetool"

app=$tmp/AppDir
install -Dm755 "$bin" "$app/usr/bin/lincast-mods"
install -Dm644 "$here/lincast-mods.desktop" "$app/lincast-mods.desktop"
install -Dm644 "$here/../assets/lincast-mods.svg" "$app/lincast-mods.svg"
install -Dm644 "$here/../LICENSE" "$app/usr/share/licenses/lincast-mods/LICENSE"
ln -s usr/bin/lincast-mods "$app/AppRun"
ARCH=x86_64 "$tmp/appimagetool" --appimage-extract-and-run --no-appstream --runtime-file "$tmp/runtime" "$app" "$out"
