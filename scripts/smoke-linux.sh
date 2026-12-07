#!/usr/bin/env bash
# Starts a built app on a virtual display and saves a screenshot.
#
#   scripts/smoke-linux.sh PROGRAM SHOT.png [FIXTURE.fftl]
#
# PROGRAM is the AppImage or the plain executable. Needs xvfb-run, xdotool,
# ImageMagick (import) and Mesa's lavapipe Vulkan driver; no GPU is used.
# Besides SHOT.png (the start screen) it saves SHOT-simple.png (after switching
# to Simple view) and SHOT-export.png (what Save as PNG wrote). Fails when the
# app exits early, a screenshot is blank or the exported image is missing.
# Environment: SMOKE_WAIT seconds to let the window draw (default 12).
set -euo pipefail

prog="$1"; shot="$2"; fixture="${3:-}"
wait_s="${SMOKE_WAIT:-12}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/data" "$work/clip"
mkdir -p "$(dirname "$shot")"
shot="$(cd "$(dirname "$shot")" && pwd)/$(basename "$shot")"
base="${shot%.png}"
[ -z "$fixture" ] || { cp "$fixture" "$work/open.fftl"; fixture="$work/open.fftl"; }

inner="$work/inner.sh"
cat > "$inner" <<INNER
#!/usr/bin/env bash
set -u
export FFXIV_TIMELINE_DATA_DIR="$work/data"
export FFXIV_TIMELINE_CLIPBOARD_DIR="$work/clip"
export FFXIV_TIMELINE_DIALOG_ANSWER=ok
export FFXIV_TIMELINE_DIALOG_PATH="$base-export.png"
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
import -window "\$(xdotool search --onlyvisible --name "FFXIV Timeline" | tail -n 1)" "$base-window.png" || true
xwininfo -root -tree >&2 || true
vulkaninfo --summary >&2 || true
# Simple view and Save as PNG: click the toggle and the button (positions are
# relative to the window, tuned for its default size).
win=\$(xdotool search --onlyvisible --name "FFXIV Timeline" | tail -n 1)
eval "\$(xdotool getwindowgeometry --shell "\$win")"
xdotool mousemove \$((X + 376)) \$((Y + 212)) click 1
sleep 3
import -window root "$base-simple.png"
xdotool mousemove \$((X + 506)) \$((Y + 339)) click 1
sleep 10
kill \$pid 2>/dev/null || true
wait \$pid 2>/dev/null || true
INNER
chmod +x "$inner"

# lavapipe is the CPU Vulkan driver of Mesa
icd="$(find /usr/share/vulkan/icd.d -name "lvp_icd*.json" 2>/dev/null | head -n 1)"
[ -z "$icd" ] || export VK_ICD_FILENAMES="$icd"
unset WAYLAND_DISPLAY
xvfb-run -a -s "-screen 0 ${SMOKE_SCREEN:-1600x1000x24}" "$inner"

[ -s "$base-export.png" ] || { echo "Save as PNG wrote no image" >&2; tail -n 40 "$work/app.log" >&2 || true; exit 1; }

# A blank frame means the window never drew: more than a handful of colours.
colours="$(identify -format '%k' "$shot")"
echo "screenshot $shot has $colours colours"
[ "$colours" -gt 16 ] || { echo "the screenshot looks blank" >&2; tail -n 40 "$work/app.log" >&2 || true; exit 1; }
