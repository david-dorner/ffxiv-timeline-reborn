#!/usr/bin/env bash
# Starts a built app on a virtual display and saves a screenshot.
#
#   scripts/smoke-linux.sh PROGRAM SHOT.png [FIXTURE.fftl]
#
# PROGRAM is the AppImage or the plain executable. Needs xvfb-run, ImageMagick
# (import) and Mesa's lavapipe Vulkan driver; no GPU is used. Fails when the
# app exits early or the screenshot is blank. Environment: SMOKE_WAIT seconds
# to let the window draw (default 12).
set -euo pipefail

prog="$1"; shot="$2"; fixture="${3:-}"
wait_s="${SMOKE_WAIT:-12}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/data" "$work/clip"
shot="$(cd "$(dirname "$shot")" && pwd)/$(basename "$shot")"
[ -z "$fixture" ] || { cp "$fixture" "$work/open.fftl"; fixture="$work/open.fftl"; }

inner="$work/inner.sh"
cat > "$inner" <<INNER
#!/usr/bin/env bash
set -u
export FFXIV_TIMELINE_DATA_DIR="$work/data"
export FFXIV_TIMELINE_CLIPBOARD_DIR="$work/clip"
export FFXIV_TIMELINE_DIALOG_ANSWER=ok
[ -z "$fixture" ] || export FFXIV_TIMELINE_OPEN="$fixture"
# Without FUSE (containers, CI) an AppImage must unpack itself first.
export APPIMAGE_EXTRACT_AND_RUN=1
"$prog" > "$work/app.log" 2>&1 &
pid=\$!
sleep $wait_s
if ! kill -0 \$pid 2>/dev/null; then
  echo "the app exited before the screenshot" >&2
  tail -n 40 "$work/app.log" >&2
  exit 1
fi
import -window root "$shot"
kill \$pid 2>/dev/null || true
wait \$pid 2>/dev/null || true
INNER
chmod +x "$inner"

# lavapipe is the CPU Vulkan driver of Mesa
icd="$(find /usr/share/vulkan/icd.d -name "lvp_icd*.json" 2>/dev/null | head -n 1)"
[ -z "$icd" ] || export VK_ICD_FILENAMES="$icd"
unset WAYLAND_DISPLAY
xvfb-run -a -s "-screen 0 1600x1000x24" "$inner"

# A blank frame means the window never drew: more than a handful of colours.
colours="$(identify -format '%k' "$shot")"
echo "screenshot $shot has $colours colours"
[ "$colours" -gt 16 ] || { echo "the screenshot looks blank" >&2; tail -n 40 "$work/app.log" >&2 || true; exit 1; }
