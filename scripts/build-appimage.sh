#!/usr/bin/env bash
# Builds the AppImage from a release build of the app.
#
#   scripts/build-appimage.sh --version 2.2.0 [--binary PATH] [--out DIR]
#
# Output: <out>/FFXIV-Timeline_<version>_<arch>.AppImage, arch being the
# machine this runs on (x86_64 or aarch64). Build on the oldest glibc you want
# to support. The system's own libvulkan, Mesa, Wayland, xkbcommon and X11
# libraries are used, nothing of them is bundled.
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

# Pinned tools: the AppImage tool and its runtime, checked against these sums.
tool_version=1.9.1
runtime_version=20251108
case "$arch" in
  x86_64)
    tool_sha=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
  aarch64)
    tool_sha=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime_sha=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
  *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac

work="$root/target/appimage-$arch"
rm -rf "$work"
mkdir -p "$work/tools" "$out"
out="$(cd "$out" && pwd)"

fetch() { # url file sha256
  if [ ! -f "$2" ]; then curl -fsSL --retry 3 -o "$2" "$1"; fi
  echo "$3  $2" | sha256sum -c - >/dev/null || { echo "wrong checksum for $2" >&2; rm -f "$2"; exit 1; }
}
cache="${APPIMAGE_TOOL_CACHE:-$root/target/appimage-tools}"
mkdir -p "$cache"
fetch "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-$arch.AppImage" \
  "$cache/appimagetool-$arch.AppImage" "$tool_sha"
fetch "https://github.com/AppImage/type2-runtime/releases/download/$runtime_version/runtime-$arch" \
  "$cache/runtime-$arch" "$runtime_sha"
chmod +x "$cache/appimagetool-$arch.AppImage"

appdir="$work/FFXIV-Timeline.AppDir"
lin="$root/installer/linux"
install -Dm755 "$binary" "$appdir/usr/bin/ffxiv-timeline"
if command -v strip >/dev/null; then strip "$appdir/usr/bin/ffxiv-timeline" || true; fi
install -Dm644 "$lin/io.github.david_dorner.FFXIVTimelineReborn.desktop" "$appdir/usr/share/applications/io.github.david_dorner.FFXIVTimelineReborn.desktop"
install -Dm644 "$lin/io.github.david_dorner.FFXIVTimelineReborn.desktop" "$appdir/io.github.david_dorner.FFXIVTimelineReborn.desktop"
install -Dm644 "$lin/io.github.david_dorner.FFXIVTimelineReborn.metainfo.xml" "$appdir/usr/share/metainfo/io.github.david_dorner.FFXIVTimelineReborn.appdata.xml"
cp -R "$lin/icons" "$appdir/usr/share/icons"
install -Dm644 "$lin/icons/hicolor/256x256/apps/io.github.david_dorner.FFXIVTimelineReborn.png" "$appdir/io.github.david_dorner.FFXIVTimelineReborn.png"
ln -s io.github.david_dorner.FFXIVTimelineReborn.png "$appdir/.DirIcon"
install -Dm644 "$root/LICENSE" "$appdir/usr/share/licenses/ffxiv-timeline/LICENSE"
for f in "$root"/crates/app/assets/fonts/OFL-*.txt; do
  install -Dm644 "$f" "$appdir/usr/share/licenses/ffxiv-timeline/$(basename "$f")"
done
cat > "$appdir/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/ffxiv-timeline" "$@"
RUN
chmod +x "$appdir/AppRun"

asset="FFXIV-Timeline_${version}_${arch}.AppImage"
# The tool is itself an AppImage; extract-and-run avoids needing FUSE here.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$arch" "$cache/appimagetool-$arch.AppImage" \
  --runtime-file "$cache/runtime-$arch" "$appdir" "$out/$asset"
chmod +x "$out/$asset"
echo "Built $out/$asset"
