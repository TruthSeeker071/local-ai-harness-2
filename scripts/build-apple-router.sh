#!/usr/bin/env bash
# Build the Apple router helper (picker step 2 with Apple's on-device Foundation Model) for the Tauri bundle.
#
# Output (git-ignored):
#   app/src-tauri/binaries/lah-apple-router-aarch64-apple-darwin  externalBin, bundled as Contents/MacOS/lah-apple-router
#
# Usage: scripts/build-apple-router.sh
#
# Needs swiftc and a macOS SDK with FoundationModels (macOS 26 SDK). When either is missing or the
# Swift build fails, the script still succeeds: it writes a clearly labeled STUB helper that answers
# --check with {"available": false, ...}, so the app bundle builds on every Mac and simply uses its
# rules instead. The helper runs on macOS 13.3 and later; below macOS 26 it reports itself unavailable.
# Called by scripts/fetch-llama-server.sh, so every app build stages it. Ad-hoc signed for local builds.
set -euo pipefail

TRIPLE="aarch64-apple-darwin"
# Keep in step with bundle.macOS.minimumSystemVersion in app/src-tauri/tauri.conf.json.
MIN_MACOS="13.3"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/helpers/apple-router/main.swift"
OUT_DIR="$ROOT/app/src-tauri/binaries"
OUT="$OUT_DIR/lah-apple-router-$TRIPLE"

log() { printf '[build-apple-router] %s\n' "$*"; }
die() { printf '[build-apple-router] error: %s\n' "$*" >&2; exit 1; }

case "${1:-}" in
  "") ;;
  -h | --help)
    sed -n '2,12p' "$0"
    exit 0
    ;;
  *) die "unknown argument: $1 (try --help)" ;;
esac

[[ "$(uname -s)" == "Darwin" ]] || die "macOS only"
[[ -f "$SRC" ]] || die "missing $SRC"
mkdir -p "$OUT_DIR"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lah-apple-router.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

sign() {
  xattr -c "$1" 2>/dev/null || true
  codesign --force --sign - "$1" >/dev/null 2>&1 || die "ad-hoc signing $1 failed"
}

# Writes the stub helper. $1 says why the real one could not be built.
write_stub() {
  local why="$1"
  why="${why//\"/\'}"
  why="${why//\\//}"
  local message="STUB lah-apple-router: the real helper could not be built ($why), so Apple's on-device model is not available in this build"
  # A compiled stub when a C compiler works (it always does where the Rust app builds), else a shell script.
  local compiled=0
  if command -v cc >/dev/null 2>&1; then
    cat >"$WORK/stub.c" <<EOF
/* STUB lah-apple-router, written by scripts/build-apple-router.sh because the real helper could not be built. */
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
  if (argc > 1 && strcmp(argv[1], "--check") == 0) {
    printf("{\"available\":false,\"reason\":\"%s\"}\n", "$message");
    return 0;
  }
  printf("{\"error\":\"%s\"}\n", "$message");
  return 1;
}
EOF
    if cc -O2 -arch arm64 -mmacosx-version-min="$MIN_MACOS" -o "$WORK/stub" "$WORK/stub.c" 2>"$WORK/stub.log"; then
      cp "$WORK/stub" "$OUT"
      compiled=1
    else
      log "the C stub did not compile either ($(head -n 1 "$WORK/stub.log")); writing a shell stub"
    fi
  fi
  if [[ $compiled -eq 0 ]]; then
    cat >"$OUT" <<EOF
#!/bin/sh
# STUB lah-apple-router, written by scripts/build-apple-router.sh because the real helper could not be built.
if [ "\$1" = "--check" ]; then
  cat <<'JSON'
{"available":false,"reason":"$message"}
JSON
  exit 0
fi
cat <<'JSON'
{"error":"$message"}
JSON
exit 1
EOF
  fi
  chmod 755 "$OUT"
  sign "$OUT"
  log "WARNING: wrote a STUB helper to ${OUT#"$ROOT"/} ($why). The app builds and uses its rules instead of Apple's model."
}

if ! command -v xcrun >/dev/null 2>&1 || ! xcrun --find swiftc >/dev/null 2>&1; then
  write_stub "swiftc not found; install Xcode or the Command Line Tools"
  exit 0
fi
SDK="$(xcrun --sdk macosx --show-sdk-path 2>/dev/null || true)"
if [[ -z "$SDK" || ! -d "$SDK/System/Library/Frameworks/FoundationModels.framework" ]]; then
  write_stub "the macOS SDK${SDK:+ at $SDK} has no FoundationModels.framework; it needs the macOS 26 SDK"
  exit 0
fi

# Weak-link FoundationModels so the helper still starts (and reports unavailable) on macOS 13.3 to 15.
if ! xcrun swiftc -O -parse-as-library \
  -sdk "$SDK" \
  -target "arm64-apple-macos$MIN_MACOS" \
  -Xlinker -weak_framework -Xlinker FoundationModels \
  -o "$WORK/lah-apple-router" "$SRC" 2>"$WORK/swiftc.log"; then
  sed -e 's/^/  /' "$WORK/swiftc.log" | tail -n 20 >&2
  log "the Swift build failed (compiler output above)"
  write_stub "the Swift build failed"
  exit 0
fi

check="$("$WORK/lah-apple-router" --check 2>&1)" || die "the built helper does not run: $check"
grep -q '"available"' <<<"$check" || die "the built helper's --check printed no availability: $check"

cp "$WORK/lah-apple-router" "$OUT"
chmod 755 "$OUT"
sign "$OUT"
log "built ${OUT#"$ROOT"/} ($(du -h "$OUT" | awk '{print $1}')); on this Mac --check says: $check"
