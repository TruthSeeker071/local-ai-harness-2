#!/usr/bin/env bash
# End-to-end smoke test of the command line app and the brain tool on one small GGUF chat model.
# For CI (macOS and Linux) and for local use. scripts/ci-smoke.ps1 is the same for Windows.
#
# Usage: scripts/ci-smoke.sh /path/to/small-model.gguf
#
# Needs: the staged sidecars (scripts/fetch-llama-server.sh or fetch-llama-server-linux.sh, which also
# build lah-brain) and the command line app (cargo build -p harness-cli; this script builds it when
# target/debug/harness2 is missing). Overrides: HARNESS2, LAH_LLAMA_SERVER, LAH_BRAIN.
#
# Every step prints PASS or FAIL; the exit code is 1 when any step failed. Everything runs in a
# fresh temporary data folder (LAH_DATA_DIR), which is deleted at the end.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODEL="${1:-}"
[[ -n "$MODEL" && -f "$MODEL" ]] || { echo "usage: scripts/ci-smoke.sh /path/to/small-model.gguf" >&2; exit 2; }
MODEL="$(cd "$(dirname "$MODEL")" && pwd)/$(basename "$MODEL")"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lah-smoke.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
export LAH_DATA_DIR="$WORK/data"
mkdir -p "$LAH_DATA_DIR"

BIN="$ROOT/app/src-tauri/binaries"
case "$(uname -s)" in
  Darwin)
    TRIPLE="aarch64-apple-darwin"
    # The app bundle layout: sidecars in Contents/MacOS, libraries in Contents/Frameworks
    # (llama-server and lah-brain look there through @executable_path/../Frameworks).
    LAYOUT="$WORK/Smoke.app/Contents"
    mkdir -p "$LAYOUT/MacOS" "$LAYOUT/Frameworks"
    cp "$BIN/llama-server-$TRIPLE" "$LAYOUT/MacOS/llama-server"
    cp "$BIN/lah-brain-$TRIPLE" "$LAYOUT/MacOS/lah-brain"
    for f in "$BIN"/lib/*.dylib; do
      ln -s "$f" "$LAYOUT/Frameworks/$(basename "$f")"
    done
    LLAMA_SERVER_DEFAULT="$LAYOUT/MacOS/llama-server"
    BRAIN_DEFAULT="$LAYOUT/MacOS/lah-brain"
    ;;
  Linux)
    TRIPLE="x86_64-unknown-linux-gnu"
    # The installed layout: llama-server, lah-brain and every library in one folder, plain names.
    LAYOUT="$WORK/layout"
    mkdir -p "$LAYOUT"
    cp "$BIN/llama-server-$TRIPLE" "$LAYOUT/llama-server"
    cp "$BIN/lah-brain-$TRIPLE" "$LAYOUT/lah-brain"
    for f in "$BIN"/linux/*-"$TRIPLE"; do
      [[ -f "$f" ]] || continue
      b="$(basename "$f")"
      cp "$f" "$LAYOUT/${b%-"$TRIPLE"}"
    done
    LLAMA_SERVER_DEFAULT="$LAYOUT/llama-server"
    BRAIN_DEFAULT="$LAYOUT/lah-brain"
    ;;
  *) echo "scripts/ci-smoke.sh is for macOS and Linux; use scripts/ci-smoke.ps1 on Windows" >&2; exit 2 ;;
esac
export LAH_LLAMA_SERVER="${LAH_LLAMA_SERVER:-$LLAMA_SERVER_DEFAULT}"
export LAH_BRAIN="${LAH_BRAIN:-$BRAIN_DEFAULT}"

HARNESS2="${HARNESS2:-$ROOT/target/debug/harness2}"
if [[ ! -x "$HARNESS2" ]]; then
  echo "building harness2 ..."
  (cd "$ROOT" && cargo build -q -p harness-cli) || { echo "FAIL  build harness2"; exit 1; }
fi

FAILED=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() {
  printf 'FAIL  %s\n' "$1"
  [[ -n "${2:-}" ]] && printf '%s\n' "$2" | tail -n 12 | sed 's/^/        /'
  FAILED=1
}

# step NAME CHECK-SCRIPT COMMAND...: runs the command into $WORK/out.txt; PASS when it exits 0 and
# the check (a bash expression over $OUT, the output) holds.
OUT=""
run() {
  OUT="$("$@" 2>&1)"
  return $?
}

echo "== smoke test on $(basename "$MODEL") =="
echo "   llama-server: $LAH_LLAMA_SERVER"
echo "   lah-brain:    $LAH_BRAIN"

# 1. scan
if run "$HARNESS2" scan && [[ -n "$OUT" ]]; then pass "scan"; else fail "scan" "$OUT"; fi

# 2. add the model the user brings
if run "$HARNESS2" add-model "$MODEL" --name "CI model" --yes; then pass "add-model"; else fail "add-model" "$OUT"; fi

# 3. it is listed, with an id that starts with my-
MODEL_ID=""
if run "$HARNESS2" models; then
  MODEL_ID="$(printf '%s\n' "$OUT" | grep -Eo '\bmy-[A-Za-z0-9._-]+' | head -n 1 || true)"
fi
if [[ -n "$MODEL_ID" ]]; then pass "models lists the new model ($MODEL_ID)"; else fail "models lists the new model (no id starting with my-)" "$OUT"; fi

# 4. test-model
if [[ -n "$MODEL_ID" ]] && run "$HARNESS2" test-model "$MODEL_ID"; then pass "test-model $MODEL_ID"; else fail "test-model $MODEL_ID" "$OUT"; fi

# 5. run: a non-empty answer
if run "$HARNESS2" run "Reply with the single word: ready" --solo && [[ -n "$(printf '%s' "$OUT" | tr -d '[:space:]')" ]]; then
  pass "run prints an answer"
else
  fail "run prints an answer" "$OUT"
fi

# 6. xray lists the nine steps
if run "$HARNESS2" xray "What is the capital of France?" --solo; then
  steps="$(printf '%s\n' "$OUT" | grep -c '^> ' || true)"
  if [[ "$steps" -ge 9 ]] && grep -q 'X-RAY OF THIS ANSWER' <<<"$OUT" && grep -q '1\. How it decided' <<<"$OUT"; then
    pass "xray lists the nine steps ($steps step lines)"
  else
    fail "xray lists the nine steps (found $steps step lines)" "$OUT"
  fi
else
  fail "xray lists the nine steps" "$OUT"
fi

# 7 and 8. the brain tool directly, with the request shapes of docs/brain-evidence
escape() { printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'; }
EVID="$ROOT/docs/brain-evidence"
sed "s|\"MODEL\"|\"$(escape "$MODEL")\"|" "$EVID/scan-france.request.json" >"$WORK/scan.request.json"
if run bash -c '"$0" scan <"$1"' "$LAH_BRAIN" "$WORK/scan.request.json" && grep -q '"layers"' <<<"$OUT"; then
  pass "brain scan returns layers"
else
  fail "brain scan returns layers" "$OUT"
fi

sed -e "s|\"MODEL\"|\"$(escape "$MODEL")\"|" -e "s|\"OUT\"|\"$(escape "$WORK/dial.gguf")\"|" "$EVID/dial-cheerful-gloomy.request.json" >"$WORK/dial.request.json"
if run bash -c '"$0" steer <"$1"' "$LAH_BRAIN" "$WORK/dial.request.json" && grep -q '"layer_strength"' <<<"$OUT" && [[ -s "$WORK/dial.gguf" ]]; then
  pass "brain dial build returns layers and saves the dial file"
else
  fail "brain dial build returns layers and saves the dial file" "$OUT"
fi

# 9. The app trusts the brain tool's exit code, so a crash while the tool shuts down would turn a
# finished scan into an error. Run the scan ten more times and look only at how each ends.
bad=""
for i in 1 2 3 4 5 6 7 8 9 10; do
  code=0
  out="$("$LAH_BRAIN" scan <"$WORK/scan.request.json" 2>/dev/null)" || code=$?
  if [[ $code -ne 0 ]] || ! grep -q '"layers"' <<<"$out"; then
    bad="$bad"$'\n'"run $i: exit code $code"
  fi
done
if [[ -z "$bad" ]]; then
  pass "brain scan ends cleanly 10 times in a row"
else
  fail "brain scan ends cleanly 10 times in a row" "$bad"
fi

if [[ $FAILED -ne 0 ]]; then
  echo "SMOKE TEST FAILED"
  exit 1
fi
echo "SMOKE TEST PASSED"
