#!/usr/bin/env bash
# Starts the installed Flatpak the way scripts/smoke-linux.sh starts a plain
# executable: it forwards the smoke test's environment into the sandbox and
# opens the test's folder (SMOKE_TMP) and the folder of the exported image.
set -euo pipefail
args=()
for v in FFXIV_TIMELINE_DATA_DIR FFXIV_TIMELINE_CLIPBOARD_DIR FFXIV_TIMELINE_DIALOG_ANSWER \
         FFXIV_TIMELINE_DIALOG_PATH FFXIV_TIMELINE_OPEN; do
  [ -z "${!v:-}" ] || args+=("--env=$v=${!v}")
done
exec flatpak run --user --filesystem="$SMOKE_TMP" --filesystem="$(dirname "$FFXIV_TIMELINE_DIALOG_PATH")" \n  "${args[@]}" io.github.david_dorner.FFXIVTimelineReborn
