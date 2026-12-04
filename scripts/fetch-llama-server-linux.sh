#!/usr/bin/env bash
# Stage the official llama.cpp llama-server (Linux x86_64, Vulkan or CPU build) and its libraries
# for the Tauri bundle, then build the brain tool (native/lah-brain) with g++ against them.
# UNTESTED on real Linux hardware so far (CI runs it on ubuntu-latest).
#
# Output (git-ignored):
#   app/src-tauri/binaries/llama-server-x86_64-unknown-linux-gnu          externalBin, installed as llama-server
#   app/src-tauri/binaries/lah-brain-x86_64-unknown-linux-gnu             externalBin, installed as lah-brain
#   app/src-tauri/binaries/.lah-brain-build-linux                         stamp: hash of the sources and the staged build
#   app/src-tauri/binaries/linux/<lib>-x86_64-unknown-linux-gnu            externalBin, installed as <lib>
#   app/src-tauri/binaries/.llama-build-linux                             stamp: pinned build, variant, sha256, staged libs
#
# Every library goes next to llama-server (in /usr/bin for the .deb, usr/bin in the AppImage,
# target/debug in `tauri dev`): the binaries find their libraries through RUNPATH $ORIGIN, and
# ggml loads its CPU and GPU backends (libggml-cpu-*.so, libggml-vulkan.so) only from the
# executable's folder or the current folder. Tauri resources would land in /usr/lib/<product>/,
# where neither finds them. tauri.linux.conf.json lists the libraries as externalBin entries;
# Tauri strips the -<triple> suffix when it installs them.
#
# lah-brain links libllama.so.0, libggml.so.0, libggml-base.so.0 and libggml-cpu-x64.so (the plain
# x86-64 CPU number routines; every libggml-cpu-*.so exports the same names) with RUNPATH $ORIGIN,
# so it sits next to llama-server and the libraries. It needs g++ (C++17) on the build machine.
#
# Usage: scripts/fetch-llama-server-linux.sh [--cpu] [--force]
#   --cpu     the CPU-only build (no libggml-vulkan.so); tauri.linux.conf.json must then list the
#             CPU set (the script prints it)
#   --force   download and stage again even if the pinned build is already staged
#
# Host needs at run time (not bundled): glibc, libstdc++, libgomp1, libssl3, and libvulkan1 for the
# Vulkan build (the Vulkan backend is skipped, not fatal, when libvulkan or a Vulkan driver is missing).
set -euo pipefail

# Pinned official release (the same build as scripts/fetch-llama-server.sh and fetch-llama-server.ps1).
# Change the build and both hashes together; each hash is the sha256 of the .tar.gz asset (the GitHub release API lists
# it as the asset's "digest").
LLAMA_BUILD="b11476"
SHA256_VULKAN="5bb4306d7917f33e81efda02e6f791ae6a82e86bee121227a3ab2b4e8e40427f"
SHA256_CPU="2cda5ff9363967f1aba5b5b096032e1b7d9eb568b011769282bf34e4f1cf4b5e"
TRIPLE="x86_64-unknown-linux-gnu"
# Flags the engine passes (crates/harness-core/src/engine/mod.rs). The staged build must accept every one.
REQUIRED_FLAGS="-m --host --port -c -np -ngl --no-webui --mmproj --reasoning-format --cache-ram"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/app/src-tauri"
CONF="$TAURI_DIR/tauri.linux.conf.json"
OUT="$TAURI_DIR/binaries"
LIB="$OUT/linux"
BIN="$OUT/llama-server-$TRIPLE"
STAMP="$OUT/.llama-build-linux"

log() { printf '[fetch-llama-server-linux] %s\n' "$*"; }
die() { printf '[fetch-llama-server-linux] error: %s\n' "$*" >&2; exit 1; }

VARIANT="vulkan"
FORCE=0
for arg in "$@"; do
  case "$arg" in
    --cpu) VARIANT="cpu" ;;
    --force) FORCE=1 ;;
    -h | --help)
      sed -n '2,30p' "$0"
      exit 0
      ;;
    *) die "unknown argument: $arg (try --help)" ;;
  esac
done

if [[ "$VARIANT" == "vulkan" ]]; then
  ASSET="llama-${LLAMA_BUILD}-bin-ubuntu-vulkan-x64.tar.gz"
  SHA256="$SHA256_VULKAN"
else
  ASSET="llama-${LLAMA_BUILD}-bin-ubuntu-x64.tar.gz"
  SHA256="$SHA256_CPU"
fi
URL="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_BUILD}/${ASSET}"

[[ "$(uname -s)" == "Linux" ]] || die "Linux only"
[[ "$(uname -m)" == "x86_64" ]] || die "x86_64 only (the pinned asset is ubuntu x64)"
for tool in curl sha256sum tar readelf; do
  command -v "$tool" >/dev/null 2>&1 || die "missing tool: $tool (readelf is in binutils)"
done

BRAIN_SRC="$ROOT/native/lah-brain"
BRAIN_OUT="$OUT/lah-brain-$TRIPLE"
BRAIN_STAMP="$OUT/.lah-brain-build-linux"
BRAIN_LIBS="libllama.so.0 libggml.so.0 libggml-base.so.0 libggml-cpu-x64.so"

# Builds lah-brain next to the libraries in directory $1 (plain library names, as installed), checks
# it there and copies it to the bundle folder. Skipped when sources and staged build are unchanged.
build_brain() {
  local layout="$1" want name version needed
  want="$(cat "$BRAIN_SRC/lah-brain.cpp" "$BRAIN_SRC"/include/*.h "$0" "$STAMP" | sha256sum | awk '{print $1}')"
  if [[ $FORCE -eq 0 && -x "$BRAIN_OUT" && -f "$BRAIN_STAMP" && "$(cat "$BRAIN_STAMP")" == "$want" ]]; then
    log "${BRAIN_OUT#"$ROOT"/} is current, nothing to do (--force to rebuild)"
    return 0
  fi
  command -v g++ >/dev/null 2>&1 || die "g++ not found (needed to build lah-brain; apt install g++)"
  for name in $BRAIN_LIBS; do
    [[ -f "$layout/$name" ]] || die "$name is not in the staged llama.cpp build, so lah-brain cannot link"
  done
  log "compiling native/lah-brain/lah-brain.cpp with $(g++ --version | head -n 1)"
  g++ -std=c++17 -O2 -Wall -Wextra -Wno-unused-parameter -pthread \
    -I "$BRAIN_SRC/include" -o "$layout/lah-brain" "$BRAIN_SRC/lah-brain.cpp" \
    -L "$layout" -Wl,--no-as-needed -Wl,--allow-shlib-undefined -Wl,-rpath,'$ORIGIN' -Wl,-rpath-link,"$layout" \
    -l:libllama.so.0 -l:libggml.so.0 -l:libggml-base.so.0 -l:libggml-cpu-x64.so \
    || die "compiling lah-brain failed (compiler output above)"
  # NEEDED entries must be plain library names, never a build machine path.
  needed="$(readelf -d "$layout/lah-brain" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')"
  if grep -q '/' <<<"$needed"; then die "lah-brain records a path as a dependency: $needed"; fi
  version="$(env -u LD_LIBRARY_PATH "$layout/lah-brain" --version 2>&1)" || die "lah-brain does not start in the install layout: $version"
  log "install layout check: $version"
  cp "$layout/lah-brain" "$BRAIN_OUT"
  chmod 755 "$BRAIN_OUT"
  printf '%s\n' "$want" >"$BRAIN_STAMP"
  log "built ${BRAIN_OUT#"$ROOT"/} ($(du -h "$BRAIN_OUT" | awk '{print $1}'))"
}

# Fast path: the pinned build and variant are staged and every file is present.
if [[ $FORCE -eq 0 && -f "$STAMP" && -x "$BIN" ]] && [[ "$(head -n 1 "$STAMP")" == "$LLAMA_BUILD $VARIANT $SHA256" ]]; then
  intact=1
  while read -r name; do
    [[ -z "$name" ]] && continue
    [[ -f "$LIB/$name-$TRIPLE" ]] || intact=0
  done < <(tail -n +2 "$STAMP")
  if [[ $intact -eq 1 ]]; then
    log "llama.cpp $LLAMA_BUILD ($VARIANT) already staged in ${OUT#"$ROOT"/}, nothing to do (--force to redo)"
    LAYOUT="$(mktemp -d "${TMPDIR:-/tmp}/lah-layout.XXXXXX")"
    trap 'rm -rf "$LAYOUT"' EXIT
    while read -r name; do
      [[ -z "$name" ]] && continue
      cp "$LIB/$name-$TRIPLE" "$LAYOUT/$name"
    done < <(tail -n +2 "$STAMP")
    build_brain "$LAYOUT"
    exit 0
  fi
  log "staged files are incomplete, staging again"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/lah-llama.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

log "downloading llama.cpp $LLAMA_BUILD ($VARIANT)"
log "  $URL"
curl -fL --retry 3 --proto '=https' --tlsv1.2 --silent --show-error -o "$WORK/llama.tar.gz" "$URL"
got="$(sha256sum "$WORK/llama.tar.gz" | awk '{print $1}')"
[[ "$got" == "$SHA256" ]] || die "sha256 mismatch for $URL: expected $SHA256, got $got"
log "sha256 verified: $got"

mkdir "$WORK/x"
tar -xzf "$WORK/llama.tar.gz" -C "$WORK/x"
SRC="$WORK/x/llama-$LLAMA_BUILD"
[[ -f "$SRC/llama-server" ]] || die "llama-server is not in the tarball (expected llama-$LLAMA_BUILD/llama-server)"

# Prints the NEEDED sonames of an ELF file that the tarball provides. Anything else must come
# from the host (glibc, libstdc++, libgomp, libssl, libvulkan).
bundled_deps() {
  local dep
  while read -r dep; do
    # "if", not "&&": a false test on the last line would make the function fail, and with it
    # (set -e) the whole script, without a message.
    if [[ -e "$SRC/$dep" ]]; then printf '%s\n' "$dep"; fi
  done < <(readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')
}

# Host libraries the staged files need, for the summary.
host_deps() {
  local dep
  while read -r dep; do
    [[ -e "$SRC/$dep" ]] || printf '%s\n' "$dep"
  done < <(readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')
}

rm -rf "$LIB" "$BIN" "$STAMP"
mkdir -p "$LIB"
cp "$SRC/llama-server" "$BIN"
chmod 755 "$BIN"

# ggml loads these at run time (dlopen), so no NEEDED entry names them.
backends=""
for f in "$SRC"/libggml-cpu-*.so "$SRC"/libggml-vulkan.so; do
  [[ -f "$f" ]] && backends="$backends $(basename "$f")"
done
[[ "$backends" == *libggml-cpu-* ]] || die "no CPU backend (libggml-cpu-*.so) in the tarball"
if [[ "$VARIANT" == "vulkan" && "$backends" != *libggml-vulkan.so* ]]; then
  die "no Vulkan backend (libggml-vulkan.so) in the tarball"
fi

# Copy the backends and every bundled library they or llama-server need, transitively, as real
# files under the soname that NEEDED shows.
staged=""
queue="$backends $(bundled_deps "$SRC/llama-server")"
while [[ -n "${queue// /}" ]]; do
  next=""
  for name in $queue; do
    case " $staged " in *" $name "*) continue ;; esac
    cp -L "$SRC/$name" "$LIB/$name-$TRIPLE"
    chmod 755 "$LIB/$name-$TRIPLE"
    staged="$staged $name"
    next="$next $(bundled_deps "$SRC/$name" | tr '\n' ' ')"
  done
  queue="$next"
done
staged="$(printf '%s\n' $staged | LC_ALL=C sort | tr '\n' ' ')"
log "staged $(printf '%s\n' $staged | wc -l | tr -d ' ') libraries:$(printf ' %s' $staged)"

host="$( { host_deps "$BIN"; for name in $staged; do host_deps "$LIB/$name-$TRIPLE"; done; } | LC_ALL=C sort -u | tr '\n' ' ')"
log "needs from the host: $host"

# Self-check in the installed layout: llama-server and its libraries in one folder, plain names,
# no LD_LIBRARY_PATH.
CHECK="$WORK/check"
mkdir "$CHECK"
cp "$BIN" "$CHECK/llama-server"
for name in $staged; do
  cp "$LIB/$name-$TRIPLE" "$CHECK/$name"
done
version="$(env -u LD_LIBRARY_PATH "$CHECK/llama-server" --version 2>&1)" || die "staged llama-server does not start: $version"
version="$(printf '%s\n' "$version" | grep '^version:' || true)"
[[ -n "$version" ]] || die "llama-server --version printed no version line"
log "layout check: $version"

help="$(env -u LD_LIBRARY_PATH "$CHECK/llama-server" --help 2>&1)"
for flag in $REQUIRED_FLAGS; do
  grep -Eq -- "(^|[ ,])${flag}([ ,]|\$)" <<<"$help" || die "llama.cpp $LLAMA_BUILD does not accept $flag, which the engine passes"
done
grep -q -- '- deepseek:' <<<"$help" || die "llama.cpp $LLAMA_BUILD has no 'deepseek' reasoning format"
log "engine flags accepted: $REQUIRED_FLAGS (reasoning format deepseek)"

# Informational: the devices this build sees here (none on a machine without a GPU driver).
devices="$(cd "$CHECK" && env -u LD_LIBRARY_PATH ./llama-server --list-devices 2>&1 || true)"
log "devices llama.cpp sees on this machine:"
printf '%s\n' "$devices" | sed 's/^/    /'

# The bundle config must list exactly llama-server, lah-brain and the staged libraries.
listed="$(grep -o '"binaries/linux/[^"]*"' "$CONF" | tr -d '"' | sed 's|^binaries/linux/||' | LC_ALL=C sort | tr '\n' ' ' || true)"
if [[ "$listed" != "$staged" ]] || ! grep -q '"binaries/llama-server"' "$CONF" || ! grep -q '"binaries/lah-brain"' "$CONF"; then
  {
    echo "[fetch-llama-server-linux] error: bundle.externalBin in ${CONF#"$ROOT"/} does not match the staged files."
    echo "  listed: $listed"
    echo "  staged: $staged"
    echo "  Set it to:"
    printf '  "externalBin": ["binaries/llama-server", "binaries/lah-brain"'
    for name in $staged; do
      printf ', "binaries/linux/%s"' "$name"
    done
    printf ']\n'
  } >&2
  exit 1
fi

{
  echo "$LLAMA_BUILD $VARIANT $SHA256"
  printf '%s\n' $staged
} >"$STAMP"

build_brain "$CHECK"

log "done: ${BIN#"$ROOT"/}, ${BRAIN_OUT#"$ROOT"/} and ${LIB#"$ROOT"/}/ ($(du -sh "$OUT" | awk '{print $1}') total)"
