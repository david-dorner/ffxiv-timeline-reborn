#!/usr/bin/env bash
# Starts a built app on virtual displays, saves a screenshot and exercises the
# image export.
#
#   scripts/smoke-linux.sh PROGRAM SHOT.png [FIXTURE.fftl]
#
# PROGRAM is the AppImage or the plain executable. No GPU is used: the app
# renders on Mesa's lavapipe Vulkan driver.
#
# 1. Wayland: a headless sway session (needs sway and grim). SHOT.png is a
#    screenshot of the window. Mesa 23.2 (Ubuntu 22.04) presents nothing to an
#    X server without a GPU, so the screenshot cannot be taken from Xvfb.
# 2. X11: Xvfb (needs xvfb-run and xdotool). Switches to Simple view and clicks
#    Save as PNG; SHOT-export.png is what the app wrote. The window itself may
#    be black here, only the written image is checked.
#
# Fails when the app exits early, the screenshot is blank or the exported
# image is missing. Environment: SMOKE_WAIT seconds to let the window draw
# (default 12); SMOKE_TMP, the folder for the temporary files (default /tmp).
# Each subshell sets its own display variables on purpose.
# shellcheck disable=SC2030,SC2031
set -euo pipefail

prog="$1"; shot="$2"; fixture="${3:-}"
wait_s="${SMOKE_WAIT:-12}"
work="$(mktemp -d -p "${SMOKE_TMP:-${TMPDIR:-/tmp}}")"
sway_pid=""
trap '[ -z "$sway_pid" ] || kill "$sway_pid" 2>/dev/null || true; rm -rf "$work"' EXIT
mkdir -p "$work/data" "$work/clip" "$work/rt"
chmod 700 "$work/rt"
mkdir -p "$(dirname "$shot")"
shot="$(cd "$(dirname "$shot")" && pwd)/$(basename "$shot")"
export_png="${shot%.png}-export.png"
[ -z "$fixture" ] || { cp "$fixture" "$work/open.fftl"; fixture="$work/open.fftl"; }

# lavapipe is the CPU Vulkan driver of Mesa
icd="$(find /usr/share/vulkan/icd.d -name "lvp_icd*.json" 2>/dev/null | head -n 1)"
[ -z "$icd" ] || export VK_ICD_FILENAMES="$icd"

# The app's environment: private data, no real clipboard, dialogs answered.
export FFXIV_TIMELINE_DATA_DIR="$work/data"
export FFXIV_TIMELINE_CLIPBOARD_DIR="$work/clip"
export FFXIV_TIMELINE_DIALOG_ANSWER=ok
export FFXIV_TIMELINE_DIALOG_PATH="$export_png"
[ -z "$fixture" ] || export FFXIV_TIMELINE_OPEN="$fixture"
# Without FUSE (containers, CI) an AppImage must unpack itself first.
export APPIMAGE_EXTRACT_AND_RUN=1

fail_log() {
  echo "$1" >&2
  tail -n 40 "$work/app.log" >&2 || true
  exit 1
}

# 1. Wayland screenshot
cat > "$work/sway.conf" <<CONF
output HEADLESS-1 resolution 1600x1000 position 0 0
default_border none
for_window [title="FFXIV Timeline.*"] floating enable, move position center
CONF
(
  unset DISPLAY WAYLAND_DISPLAY
  export XDG_RUNTIME_DIR="$work/rt"
  export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=1
  exec sway -c "$work/sway.conf" > "$work/sway.log" 2>&1
) &
sway_pid=$!
for _ in $(seq 1 100); do
  compgen -G "$work/rt/wayland-[0-9]" > /dev/null && break
  sleep 0.1
done
socket="$(basename "$(compgen -G "$work/rt/wayland-[0-9]" | head -n 1)")"
[ -n "$socket" ] || { cat "$work/sway.log" >&2; echo "sway did not start" >&2; exit 1; }
(
  unset DISPLAY
  export XDG_RUNTIME_DIR="$work/rt" WAYLAND_DISPLAY="$socket"
  "$prog" > "$work/app.log" 2>&1 &
  pid=$!
  sleep "$wait_s"
  kill -0 "$pid" 2>/dev/null || fail_log "the app exited before the screenshot"
  grim "$shot"
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
)
kill "$sway_pid" 2>/dev/null || true
sway_pid=""

# A blank frame means the window never drew: more than a handful of colours.
colours="$(identify -format '%k' "$shot")"
echo "screenshot $shot has $colours colours"
[ "$colours" -gt 16 ] || fail_log "the screenshot looks blank"

# 2. Simple view and Save as PNG on X11. The positions are relative to the
# window and tuned for its default size.
inner="$work/inner.sh"
cat > "$inner" <<INNER
#!/usr/bin/env bash
set -u
unset WAYLAND_DISPLAY
"$prog" > "$work/app-x11.log" 2>&1 &
pid=\$!
sleep $wait_s
if ! kill -0 \$pid 2>/dev/null; then
  echo "the app exited on X11" >&2
  tail -n 40 "$work/app-x11.log" >&2
  exit 1
fi
win=\$(xdotool search --onlyvisible --name "FFXIV Timeline" | tail -n 1)
eval "\$(xdotool getwindowgeometry --shell "\$win")"
xdotool mousemove \$((X + 376)) \$((Y + 212)) click 1
sleep 3
xdotool mousemove \$((X + 506)) \$((Y + 339)) click 1
sleep 10
kill \$pid 2>/dev/null || true
wait \$pid 2>/dev/null || true
INNER
chmod +x "$inner"
xvfb-run -a -s "-screen 0 1600x1000x24" "$inner"

[ -s "$export_png" ] || fail_log "Save as PNG wrote no image"
echo "exported image $export_png: $(identify -format '%wx%h' "$export_png")"
