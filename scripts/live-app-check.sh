#!/bin/zsh
# Real-app click-through check for Local AI Harness 2 (macOS).
#
# Builds the real desktop app (a debug build with the screens inside it) and
# starts it with LAH_E2E_DRIVE=1. The app then clicks and types through its own
# screens with the real 2B model, the way a person would (app/src/ui/e2e-drive.ts):
# chat, the five X-ray tabs, a word rewrite, the brain scan, building and
# testing a brain dial, Compare, a Controls change found and undone in History,
# an assistant with a memory note, adding the 2B file as "your own model"
# (testing and removing it), and a Download button for a model that is not
# downloaded (never clicked). Each check is recorded as pass or fail with
# details; window pictures go to docs/screenshots-v2/real-app/.
#
# Everything the app writes goes to a temp data folder, removed at the end.
# Model files are hard linked, never copied. Version 1's folders are only read.
# Nothing is downloaded.
#
# THE SCREEN MUST BE UNLOCKED and the window visible: a locked screen freezes the
# window. The script stops at once if the screen is locked, and keeps the display
# awake while it runs.
#
# Use (from anywhere): scripts/live-app-check.sh
# Result: docs/screenshots-v2/real-app/live-app-check.json and the pictures.
set -u
setopt null_glob
REPO="$(cd "$(dirname "$0")/.." && pwd)"
V1_MODELS="$HOME/Library/Application Support/com.localaiharness.app/models"
SMALL="qwen3.5-2b"
OUT="$REPO/docs/screenshots-v2/real-app"

screen_locked() {
  [ "$(ioreg -n Root -d1 2>/dev/null | grep -c '"CGSSessionScreenIsLocked"=Yes')" != "0" ]
}
if screen_locked; then
  echo "The screen is locked, so the app window cannot run the check. Unlock the Mac and run this again."
  exit 2
fi
# Keep the display awake for up to 25 minutes, ending with this script.
caffeinate -d -t 1500 -w $$ &

if ! ls "$V1_MODELS/$SMALL"/*.gguf >/dev/null 2>&1; then
  echo "The small model ($SMALL) is not installed in version 1's models folder, so this check cannot run."
  exit 1
fi
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
export CARGO_INCREMENTAL=0

echo "Building the app (debug build with the screens inside it)"
LOG=$(mktemp /tmp/lah2-live-build.XXXXXX)
(cd "$REPO/app" && npx tauri build --debug --no-bundle > "$LOG" 2>&1)
BUILT=$?
BIN="$REPO/target/debug/local-ai-harness-2"
if [ $BUILT -ne 0 ] || [ ! -x "$BIN" ]; then
  echo "The build failed. Last lines:"; tail -20 "$LOG"; rm -f "$LOG"; exit 1
fi
rm -f "$LOG"
rm -rf "$REPO/target/debug/incremental"
if screen_locked; then
  echo "The screen locked during the build. Unlock the Mac and run this again."
  exit 2
fi

T=$(mktemp -d /tmp/lah2-live.XXXXXX)
mkdir -p "$T/models/$SMALL" "$T/own"
MODEL_FILE=""
for f in "$V1_MODELS/$SMALL"/*.gguf; do
  ln "$f" "$T/models/$SMALL/"
  # A second hard link for "add your own model", outside the models folder.
  [ -z "$MODEL_FILE" ] && { ln "$f" "$T/own/$(basename "$f")"; MODEL_FILE="$T/own/$(basename "$f")"; }
done
mkdir -p "$OUT"
rm -f "$OUT"/*.png "$OUT/live-app-check.json"

echo "Running the click-through. A window opens and closes by itself (about 5 to 15 minutes). Keep the screen on and do not use the window."
env LAH_DATA_DIR="$T" LAH_DEFAULT_MODEL="$SMALL" LAH_LLAMA_SERVER="$REPO/target/debug/llama-server" \
  LAH_BRAIN="$REPO/target/debug/lah-brain" LAH_E2E_DRIVE=1 LAH_E2E_EXIT=1 LAH_E2E_SHOTS="$OUT" \
  LAH_E2E_MODEL_FILE="$MODEL_FILE" RUST_LOG=info "$BIN" > "$T/app.log" 2>&1 &
APP=$!
for i in $(seq 1 1440); do kill -0 $APP 2>/dev/null || break; sleep 1; done
if kill -0 $APP 2>/dev/null; then
  echo "The app was still open after 24 minutes, so it was closed."
  kill $APP; sleep 3
fi

STATUS=1
if [ -f "$T/e2e-result.json" ]; then
  # The added model was only listed in place: its file must still be there.
  python3 -I - "$T/e2e-result.json" "$MODEL_FILE" "$OUT/live-app-check.json" <<'PY'
import json, os, sys
r = json.load(open(sys.argv[1]))
model_file = sys.argv[2]
kept = os.path.isfile(model_file)
r["checks"].append({"name": "The removed model's file is still on disk", "ok": kept,
                    "detail": ("still there" if kept else "MISSING") + f" ({os.path.basename(model_file)}, {os.path.getsize(model_file) if kept else 0} bytes)", "seconds": 0})
r["ok"] = bool(r.get("finished")) and all(c["ok"] for c in r["checks"])
json.dump(r, open(sys.argv[3], "w"), indent=2)
print("Result:", "every check passed" if r["ok"] else "SOME CHECKS FAILED" if r.get("finished") else "the run did not finish")
for c in r["checks"]:
    print("  ", "pass" if c["ok"] else "FAIL", "|", c["name"], f"| {c['seconds']} s |", str(c["detail"])[:300])
sys.exit(0 if r["ok"] else 1)
PY
  STATUS=$?
else
  echo "No result was written. If the screen was locked or asleep, unlock it and run this again. Last app log lines:"
  tail -20 "$T/app.log"
fi
echo "Pictures: $(ls "$OUT"/*.png 2>/dev/null | wc -l | tr -d ' ') in $OUT"
cp "$T/app.log" /tmp/lah2-live-app.log 2>/dev/null && echo "App log: /tmp/lah2-live-app.log"
rm -rf "$T"
exit $STATUS
