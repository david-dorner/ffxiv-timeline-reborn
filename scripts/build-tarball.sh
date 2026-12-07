#!/usr/bin/env bash
# Builds the .tar.gz from a release build of the app.
#
#   scripts/build-tarball.sh --version 2.2.0 [--binary PATH] [--out DIR]
#
# Output: <out>/FFXIV-Timeline_<version>_linux-<arch>.tar.gz holding one folder
# with the executable, desktop file, icons, licences and an install.sh that
# installs for the current user.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
arch="$(uname -m)"
binary="$root/target/release/ffxiv-timeline"
out="$root/dist"
version=""

while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="${2#v}"; shift 2 ;;
    --binary) binary="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[ -n "$version" ] || { echo "--version is required" >&2; exit 2; }
[ -x "$binary" ] || { echo "the executable '$binary' does not exist" >&2; exit 1; }
case "$arch" in x86_64|aarch64) ;; *) echo "unsupported architecture: $arch" >&2; exit 1 ;; esac

lin="$root/installer/linux"
name="FFXIV-Timeline_${version}_linux-${arch}"
stage="$root/target/tarball-$arch"
rm -rf "$stage"
mkdir -p "$stage/$name/licenses" "$out"
out="$(cd "$out" && pwd)"
dir="$stage/$name"

install -m755 "$binary" "$dir/ffxiv-timeline"
if command -v strip >/dev/null; then strip "$dir/ffxiv-timeline" || true; fi
install -m644 "$lin/io.github.david_dorner.FFXIVTimelineReborn.desktop" "$dir/"
install -m644 "$lin/io.github.david_dorner.FFXIVTimelineReborn.metainfo.xml" "$dir/"
cp -R "$lin/icons" "$dir/icons"
install -m644 "$root/LICENSE" "$dir/licenses/LICENSE"
for f in "$root"/crates/app/assets/fonts/OFL-*.txt; do install -m644 "$f" "$dir/licenses/"; done

cat > "$dir/install.sh" <<'INS'
#!/bin/sh
# Installs FFXIV Timeline Reborn for the current user (no root needed).
# PREFIX defaults to ~/.local; the program goes to $PREFIX/bin.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
install -Dm755 "$here/ffxiv-timeline" "$prefix/bin/ffxiv-timeline"
install -Dm644 "$here/io.github.david_dorner.FFXIVTimelineReborn.desktop" "$prefix/share/applications/io.github.david_dorner.FFXIVTimelineReborn.desktop"
install -Dm644 "$here/io.github.david_dorner.FFXIVTimelineReborn.metainfo.xml" "$prefix/share/metainfo/io.github.david_dorner.FFXIVTimelineReborn.metainfo.xml"
(cd "$here/icons" && find hicolor -type f) | while read -r f; do
  install -Dm644 "$here/icons/$f" "$prefix/share/icons/$f"
done
echo "Installed to $prefix. Make sure $prefix/bin is on your PATH."
INS
chmod +x "$dir/install.sh"
cat > "$dir/README.txt" <<TXT
FFXIV Timeline Reborn ${version} (Linux ${arch})

Run ./ffxiv-timeline directly, or ./install.sh to install it for your user.
This build does not update itself: the app tells you when a new version is out.
It needs a Vulkan capable driver (or Mesa lavapipe) and Wayland or X11.
Licences are in the licenses folder.
TXT

epoch="${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2>/dev/null || date +%s)}"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" \
  -C "$stage" -cf - "$name" | gzip -n -9 > "$out/$name.tar.gz"
echo "Built $out/$name.tar.gz"
