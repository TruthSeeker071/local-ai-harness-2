#!/usr/bin/env bash
# Stage the official llama.cpp llama-server (macOS arm64) and its dylibs for the Tauri bundle.
#
# Output (git-ignored):
#   app/src-tauri/binaries/llama-server-aarch64-apple-darwin  externalBin, bundled as Contents/MacOS/llama-server
#   app/src-tauri/binaries/lib/*.dylib                        bundle.macOS.frameworks, bundled into Contents/Frameworks
#   app/src-tauri/binaries/.llama-build                       stamp: pinned build, tarball sha256, staged dylibs
# It also runs scripts/build-apple-router.sh, which stages the other externalBin
# (app/src-tauri/binaries/lah-apple-router-aarch64-apple-darwin), and, once the dylibs are
# staged, scripts/build-brain.sh (app/src-tauri/binaries/lah-brain-aarch64-apple-darwin, the
# brain scan and brain dial tool, linked against these dylibs).
#
# Usage: scripts/fetch-llama-server.sh [--force]
#   --force   download and stage again even if the pinned build is already staged
#
# Everything is ad-hoc signed for local builds; scripts/release-mac.sh re-signs with a Developer ID.
# To move to a newer llama.cpp build, see docs/RELEASING.md ("Updating the pinned llama.cpp build").
set -euo pipefail

# Pinned official release. Change both together (the hash is the sha256 of the .tar.gz asset).
LLAMA_BUILD="b11476"
LLAMA_SHA256="577634a1b8a59e8dabe02ba10de1e610be0574dfaf1cf3020e6dd42853ed877e"
TRIPLE="aarch64-apple-darwin"
URL="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_BUILD}/llama-${LLAMA_BUILD}-bin-macos-arm64.tar.gz"
# Flags the engine passes (crates/harness-core/src/engine/mod.rs). The staged build must accept every one.
REQUIRED_FLAGS="-m --host --port -c -np -ngl --no-webui --mmproj --reasoning-format --cache-ram"
FRAMEWORKS_RPATH="@executable_path/../Frameworks"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/app/src-tauri"
CONF="$TAURI_DIR/tauri.conf.json"
OUT="$TAURI_DIR/binaries"
LIB="$OUT/lib"
BIN="$OUT/llama-server-$TRIPLE"
STAMP="$OUT/.llama-build"

log() { printf '[fetch-llama-server] %s\n' "$*"; }
die() { printf '[fetch-llama-server] error: %s\n' "$*" >&2; exit 1; }

# Runs a command, showing its output only when it fails (install_name_tool and codesign are chatty).
quiet() {
  local out
  if ! out="$("$@" 2>&1)"; then
    printf '%s\n' "$out" >&2
    die "command failed: $*"
  fi
}

FORCE=0
for arg in "$@"; do
  case "$arg" in
    --force) FORCE=1 ;;
    -h | --help)
      sed -n '2,15p' "$0"
      exit 0
      ;;
    *) die "unknown argument: $arg (try --help)" ;;
  esac
done

[[ "$(uname -s)" == "Darwin" ]] || die "macOS only"
[[ "$(uname -m)" == "arm64" ]] || die "Apple Silicon only (the pinned asset is macos-arm64)"
for tool in curl shasum tar otool install_name_tool codesign xattr plutil; do
  command -v "$tool" >/dev/null 2>&1 || die "missing tool: $tool"
done

# The Apple router helper is the other externalBin. tauri-build fails without it, so stage it on
# every run; the script never fails for want of Apple's SDK (it writes a labeled stub instead).
"$ROOT/scripts/build-apple-router.sh"

# Fast path: the pinned build is staged, every file is present and every signature is intact.
if [[ $FORCE -eq 0 && -f "$STAMP" && -x "$BIN" ]] && [[ "$(head -n 1 "$STAMP")" == "$LLAMA_BUILD $LLAMA_SHA256" ]]; then
  intact=1
  codesign --verify --strict "$BIN" >/dev/null 2>&1 || intact=0
  while read -r name; do
    [[ -z "$name" ]] && continue
    if [[ ! -f "$LIB/$name" ]] || ! codesign --verify --strict "$LIB/$name" >/dev/null 2>&1; then
      intact=0
    fi
  done < <(tail -n +2 "$STAMP")
  if [[ $intact -eq 1 ]]; then
    log "llama.cpp $LLAMA_BUILD already staged in ${OUT#"$ROOT"/}, nothing to do (--force to redo)"
    # The brain tool links against the staged dylibs; it rebuilds only when they or its sources change.
    "$ROOT/scripts/build-brain.sh"
    exit 0
  fi
  log "staged files are incomplete or their signatures are broken, staging again"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lah-llama.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
# Physical path (/var is a symlink to /private/var), so it matches the paths dyld prints.
WORK="$(cd "$WORK" && pwd -P)"

log "downloading llama.cpp $LLAMA_BUILD"
log "  $URL"
curl -fL --retry 3 --proto '=https' --tlsv1.2 --silent --show-error -o "$WORK/llama.tar.gz" "$URL"
got="$(shasum -a 256 "$WORK/llama.tar.gz" | awk '{print $1}')"
[[ "$got" == "$LLAMA_SHA256" ]] || die "sha256 mismatch for $URL: expected $LLAMA_SHA256, got $got"
log "sha256 verified: $got"

mkdir "$WORK/x"
tar -xzf "$WORK/llama.tar.gz" -C "$WORK/x"
SRC="$WORK/x/llama-$LLAMA_BUILD"
[[ -f "$SRC/llama-server" ]] || die "llama-server is not in the tarball (expected llama-$LLAMA_BUILD/llama-server)"

# Prints the @rpath sonames a Mach-O file links. Fails on any dependency that is neither
# bundled (@rpath) nor part of macOS, such as a Homebrew library.
rpath_deps() {
  local dep
  while read -r dep; do
    case "$dep" in
      @rpath/*) printf '%s\n' "${dep#@rpath/}" ;;
      /usr/lib/* | /System/Library/*) ;;
      *) die "$(basename "$1") links $dep, which is neither bundled nor a system library" ;;
    esac
  done < <(otool -L "$1" | tail -n +2 | awk '{print $1}')
}

rm -rf "$LIB" "$BIN" "$STAMP"
mkdir -p "$LIB"
cp "$SRC/llama-server" "$BIN"
chmod 755 "$BIN"

# Copy every @rpath dylib, transitively, as a real file under the soname that otool -L shows.
staged=""
queue="$(rpath_deps "$SRC/llama-server")"
while [[ -n "$queue" ]]; do
  next=""
  for name in $queue; do
    case " $staged " in *" $name "*) continue ;; esac
    [[ -e "$SRC/$name" ]] || die "$name is linked but missing from the tarball"
    cp -L "$SRC/$name" "$LIB/$name"
    chmod 755 "$LIB/$name"
    staged="$staged $name"
    next="$next $(rpath_deps "$SRC/$name")"
  done
  queue="$(printf '%s' "$next" | tr -s ' ')"
  [[ "$queue" == " " ]] && queue=""
done
staged="$(printf '%s\n' $staged | LC_ALL=C sort | tr '\n' ' ')"
log "staged $(printf '%s\n' $staged | wc -l | tr -d ' ') dylibs:$(printf ' %s' $staged)"

# The binary already has LC_RPATH @loader_path (Contents/MacOS); add the bundle's Frameworks folder.
# In `tauri dev` the same rpath finds target/Frameworks, where tauri-build copies the frameworks.
# Prints a Mach-O file's LC_RPATH entries, space separated.
list_rpaths() { otool -l "$1" | awk '$2 == "LC_RPATH" {r = 1; next} r && $1 == "path" {print $2; r = 0}' | tr '\n' ' '; }
case " $(list_rpaths "$BIN")" in
  *" $FRAMEWORKS_RPATH "*) ;;
  *) quiet install_name_tool -add_rpath "$FRAMEWORKS_RPATH" "$BIN" ;;
esac
rpaths="$(list_rpaths "$BIN")"
rpaths="${rpaths% }"
case " $rpaths" in *" @loader_path "*) ;; *) die "llama-server lost its @loader_path rpath (has: $rpaths)" ;; esac
log "llama-server rpaths: $rpaths"

# Ad-hoc sign for local builds (install_name_tool invalidated the binary's signature).
for f in "$LIB"/*.dylib "$BIN"; do
  xattr -c "$f"
  quiet codesign --force --sign - "$f"
done
log "ad-hoc signed the binary and $(printf '%s\n' $staged | wc -l | tr -d ' ') dylibs"

# Self-check in the layout the app bundle uses: Contents/MacOS + Contents/Frameworks.
FAKE="$WORK/check/Fake.app/Contents"
mkdir -p "$FAKE/MacOS" "$FAKE/Frameworks"
cp "$BIN" "$FAKE/MacOS/llama-server"
cp "$LIB"/*.dylib "$FAKE/Frameworks/"
version="$("$FAKE/MacOS/llama-server" --version 2>&1)" || die "staged llama-server does not start: $version"
version="$(printf '%s\n' "$version" | grep '^version:' || true)"
[[ -n "$version" ]] || die "llama-server --version printed no version line"
log "bundle layout check: $version"

# Nothing may load from outside the bundle except macOS itself.
foreign="$(DYLD_PRINT_LIBRARIES=1 "$FAKE/MacOS/llama-server" --version 2>&1 |
  sed -n 's/^dyld\[[0-9]*\]: <[^>]*> //p' |
  grep -v -e "^$WORK/check/" -e '^/usr/lib/' -e '^/System/Library/' || true)"
[[ -z "$foreign" ]] || die "llama-server loaded libraries from outside the bundle:"$'\n'"$foreign"
log "bundle layout check: every library came from the bundle or macOS"

help="$("$FAKE/MacOS/llama-server" --help 2>&1)"
for flag in $REQUIRED_FLAGS; do
  grep -Eq -- "(^|[ ,])${flag}([ ,]|\$)" <<<"$help" || die "llama.cpp $LLAMA_BUILD does not accept $flag, which the engine passes"
done
grep -q -- '- deepseek:' <<<"$help" || die "llama.cpp $LLAMA_BUILD has no 'deepseek' reasoning format"
log "engine flags accepted: $REQUIRED_FLAGS (reasoning format deepseek)"

# The bundle config must list exactly the staged dylibs.
listed="$(grep -o '"binaries/lib/[^"]*"' "$CONF" | tr -d '"' | sed 's|^binaries/lib/||' | LC_ALL=C sort | tr '\n' ' ' || true)"
if [[ "$listed" != "$staged" ]]; then
  {
    echo "[fetch-llama-server] error: bundle.macOS.frameworks in ${CONF#"$ROOT"/} does not match the staged dylibs."
    echo "  listed: $listed"
    echo "  staged: $staged"
    echo "  Set it to:"
    printf '  "frameworks": ['
    sep=""
    for name in $staged; do
      printf '%s"binaries/lib/%s"' "$sep" "$name"
      sep=", "
    done
    printf ']\n'
  } >&2
  exit 1
fi

# The app must not claim to run on a macOS older than the binaries require.
version_number() { awk -F. '{printf "%d\n", $1 * 10000 + $2 * 100 + $3}' <<<"$1"; }
need="0"
for f in "$BIN" "$LIB"/*.dylib; do
  minos="$(otool -l "$f" | awk '$2 == "LC_BUILD_VERSION" {b = 1} b && $1 == "minos" {print $2; b = 0}')"
  if [[ -n "$minos" && $(version_number "$minos") -gt $(version_number "$need") ]]; then
    need="$minos"
  fi
done
min_conf="$(plutil -extract bundle.macOS.minimumSystemVersion raw -o - "$CONF" 2>/dev/null || echo 0)"
if [[ $(version_number "$min_conf") -lt $(version_number "$need") ]]; then
  die "llama.cpp $LLAMA_BUILD needs macOS $need but bundle.macOS.minimumSystemVersion is $min_conf"
fi
log "minimum macOS: binaries need $need, app declares $min_conf"

{
  echo "$LLAMA_BUILD $LLAMA_SHA256"
  printf '%s\n' $staged
} >"$STAMP"

log "done: ${BIN#"$ROOT"/} and ${LIB#"$ROOT"/}/ ($(du -sh "$OUT" | awk '{print $1}') total)"

# The brain scan and brain dial tool links against the dylibs staged above.
"$ROOT/scripts/build-brain.sh"
