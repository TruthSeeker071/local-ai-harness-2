#!/usr/bin/env bash
# Build the brain scan and brain dial tool (native/lah-brain) for the Tauri bundle.
#
# Output (git-ignored):
#   app/src-tauri/binaries/lah-brain-aarch64-apple-darwin  externalBin, bundled as Contents/MacOS/lah-brain
#   app/src-tauri/binaries/.lah-brain-build                stamp: hash of the sources and the staged llama.cpp build
#
# Links against the llama.cpp dylibs that scripts/fetch-llama-server.sh stages in
# app/src-tauri/binaries/lib (the pinned build), compiled with that build's headers
# from native/lah-brain/include. rpaths: @executable_path/../Frameworks (the app
# bundle, and target/Frameworks under `tauri dev`) and @loader_path/lib (the
# binaries folder itself, for tests and the CLI).
#
# Usage: scripts/build-brain.sh [--force]
#   --force   rebuild even when the stamp says the binary is current
#
# Needs clang++ from Xcode or the Command Line Tools. Ad-hoc signed for local
# builds; scripts/release-mac.sh re-signs with a Developer ID.
set -euo pipefail

TRIPLE="aarch64-apple-darwin"
# Keep in step with bundle.macOS.minimumSystemVersion in app/src-tauri/tauri.conf.json.
MIN_MACOS="13.3"
FRAMEWORKS_RPATH="@executable_path/../Frameworks"
DEV_RPATH="@loader_path/lib"
LIBS="libllama.0.dylib libggml.0.dylib libggml-base.0.dylib libggml-cpu.0.dylib"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_DIR="$ROOT/native/lah-brain"
SRC="$SRC_DIR/lah-brain.cpp"
OUT_DIR="$ROOT/app/src-tauri/binaries"
LIB="$OUT_DIR/lib"
OUT="$OUT_DIR/lah-brain-$TRIPLE"
STAMP="$OUT_DIR/.lah-brain-build"

log() { printf '[build-brain] %s\n' "$*"; }
die() { printf '[build-brain] error: %s\n' "$*" >&2; exit 1; }

FORCE=0
for arg in "$@"; do
  case "$arg" in
    --force) FORCE=1 ;;
    -h | --help)
      sed -n '2,18p' "$0"
      exit 0
      ;;
    *) die "unknown argument: $arg (try --help)" ;;
  esac
done

[[ "$(uname -s)" == "Darwin" ]] || die "macOS only"
[[ "$(uname -m)" == "arm64" ]] || die "Apple Silicon only (the staged llama.cpp build is macos-arm64)"
[[ -f "$SRC" ]] || die "missing $SRC"
for name in $LIBS; do
  [[ -f "$LIB/$name" ]] || die "missing $LIB/$name; run scripts/fetch-llama-server.sh first"
done
CXX="$(xcrun --find clang++ 2>/dev/null || command -v clang++ || true)"
[[ -n "$CXX" ]] || die "clang++ not found; install the Command Line Tools (xcode-select --install)"
SDK="$(xcrun --sdk macosx --show-sdk-path 2>/dev/null || true)"
[[ -n "$SDK" && -d "$SDK" ]] || die "no macOS SDK found; install the Command Line Tools (xcode-select --install)"

# Fast path: same sources, same staged llama.cpp build, intact signature.
want="$(cat "$SRC" "$SRC_DIR"/include/*.h "$0" "$OUT_DIR/.llama-build" 2>/dev/null | shasum -a 256 | awk '{print $1}')"
if [[ $FORCE -eq 0 && -x "$OUT" && -f "$STAMP" && "$(cat "$STAMP")" == "$want" ]] &&
  codesign --verify --strict "$OUT" >/dev/null 2>&1; then
  log "${OUT#"$ROOT"/} is current, nothing to do (--force to rebuild)"
  exit 0
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lah-brain.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
WORK="$(cd "$WORK" && pwd -P)"

link_args=()
for name in $LIBS; do
  link_args+=("$LIB/$name")
done

log "compiling native/lah-brain/lah-brain.cpp with $("$CXX" --version | head -n 1)"
if ! "$CXX" -std=c++17 -O2 -arch arm64 -mmacosx-version-min="$MIN_MACOS" -isysroot "$SDK" \
  -Wall -Wextra -Wno-unused-parameter \
  -I "$SRC_DIR/include" \
  -o "$WORK/lah-brain" "$SRC" \
  "${link_args[@]}" \
  -Wl,-rpath,"$FRAMEWORKS_RPATH" -Wl,-rpath,"$DEV_RPATH" \
  2>"$WORK/cxx.log"; then
  sed -e 's/^/  /' "$WORK/cxx.log" | tail -n 40 >&2
  die "compiling lah-brain failed (compiler output above)"
fi
# Warnings about the dylibs' newer minimum macOS are expected; show anything else.
grep -v -e 'was built for newer' -e '^ld: warning: building for' "$WORK/cxx.log" | sed -e 's/^/  /' >&2 || true

# Every dependency must be bundled (@rpath) or part of macOS.
while read -r dep; do
  case "$dep" in
    @rpath/*) ;;
    /usr/lib/* | /System/Library/*) ;;
    *) die "lah-brain links $dep, which is neither bundled nor a system library" ;;
  esac
done < <(otool -L "$WORK/lah-brain" | tail -n +2 | awk '{print $1}')

xattr -c "$WORK/lah-brain" 2>/dev/null || true
codesign --force --sign - "$WORK/lah-brain" >/dev/null 2>&1 || die "ad-hoc signing failed"

# Self-check 1: the bundle layout (Contents/MacOS + Contents/Frameworks).
FAKE="$WORK/check/Fake.app/Contents"
mkdir -p "$FAKE/MacOS" "$FAKE/Frameworks"
cp "$WORK/lah-brain" "$FAKE/MacOS/lah-brain"
cp "$LIB"/*.dylib "$FAKE/Frameworks/"
version="$("$FAKE/MacOS/lah-brain" --version 2>&1)" || die "lah-brain does not start in the bundle layout: $version"
foreign="$(DYLD_PRINT_LIBRARIES=1 "$FAKE/MacOS/lah-brain" --version 2>&1 |
  sed -n 's/^dyld\[[0-9]*\]: <[^>]*> //p' |
  grep -v -e "^$WORK/check/" -e '^/usr/lib/' -e '^/System/Library/' || true)"
[[ -z "$foreign" ]] || die "lah-brain loaded libraries from outside the bundle:"$'\n'"$foreign"
log "bundle layout check: $version, every library from the bundle or macOS"

cp "$WORK/lah-brain" "$OUT"
chmod 755 "$OUT"

# Self-check 2: the binaries folder (lib/ next to the binary).
"$OUT" --version >/dev/null 2>&1 || die "lah-brain does not start from ${OUT#"$ROOT"/}"
printf '%s\n' "$want" >"$STAMP"
log "built ${OUT#"$ROOT"/} ($(du -h "$OUT" | awk '{print $1}'))"
