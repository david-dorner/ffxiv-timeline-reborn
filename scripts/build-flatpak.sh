#!/usr/bin/env bash
# Builds the Flatpak bundle from a release build of the app.
#
#   scripts/build-flatpak.sh --version 2.2.0 [--binary PATH] [--out DIR]
#
# Output: <out>/FFXIV-Timeline_<version>_<arch>.flatpak, arch being the machine
# this runs on (x86_64 or aarch64). Needs flatpak and flatpak-builder; the
# freedesktop runtime and SDK are installed from Flathub for the user when
# missing. The prebuilt binary is packaged as is.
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

id=io.github.david_dorner.FFXIVTimelineReborn
lin="$root/installer/linux"
work="$root/target/flatpak-$arch"
rm -rf "$work"
mkdir -p "$work/payload/licenses" "$out"
out="$(cd "$out" && pwd)"

desktop-file-validate "$lin/$id.desktop"
appstreamcli validate --no-net "$lin/$id.metainfo.xml"

install -m755 "$binary" "$work/payload/ffxiv-timeline"
if command -v strip >/dev/null; then strip "$work/payload/ffxiv-timeline" || true; fi
install -m644 "$lin/$id.desktop" "$lin/$id.metainfo.xml" "$work/payload/"
cp -R "$lin/icons" "$work/payload/icons"
install -m644 "$root/LICENSE" "$work/payload/licenses/LICENSE"
for f in "$root"/crates/app/assets/fonts/OFL-*.txt; do install -m644 "$f" "$work/payload/licenses/"; done
cp "$lin/flatpak/$id.yml" "$work/"

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
(
  cd "$work"
  # No FUSE needed: the build only copies files.
  flatpak-builder --user --force-clean --disable-rofiles-fuse \
    --install-deps-from=flathub --repo=repo --default-branch=stable \
    build "$id.yml"
)

asset="FFXIV-Timeline_${version}_${arch}.flatpak"
flatpak build-bundle --arch="$arch" \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$work/repo" "$out/$asset" "$id" stable
echo "Built $out/$asset"
