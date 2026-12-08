#!/usr/bin/env bash
# Build Local AI Harness for macOS (Apple Silicon): Developer ID signed and notarized when the
# credentials below are set, otherwise ad-hoc signed for this Mac only.
#
# Usage: scripts/release-mac.sh [--check]
#   --check   validate credentials and tools, print what a build would do, then exit
#
# Environment (the same variables Tauri reads):
#   APPLE_SIGNING_IDENTITY   "Developer ID Application: Your Name (TEAMID)" (or its SHA-1), in the keychain
#   Notarization, one of:
#     APPLE_ID, APPLE_PASSWORD (app-specific password), APPLE_TEAM_ID
#     APPLE_API_KEY (key id), APPLE_API_ISSUER (issuer id), APPLE_API_KEY_PATH (AuthKey_XXXX.p8)
#
# See docs/RELEASING.md.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_DIR="$ROOT/app"
TAURI_DIR="$APP_DIR/src-tauri"
CONF="$TAURI_DIR/tauri.conf.json"
ENTITLEMENTS="$TAURI_DIR/entitlements.plist"
SIDECAR="$TAURI_DIR/binaries/llama-server-aarch64-apple-darwin"
LIB="$TAURI_DIR/binaries/lib"

log() { printf '[release-mac] %s\n' "$*"; }
warn() { printf '[release-mac] WARNING: %s\n' "$*" >&2; }
die() { printf '[release-mac] error: %s\n' "$*" >&2; exit 1; }

CHECK_ONLY=0
for arg in "$@"; do
  case "$arg" in
    --check) CHECK_ONLY=1 ;;
    -h | --help)
      sed -n '2,14p' "$0"
      exit 0
      ;;
    *) die "unknown argument: $arg (try --help)" ;;
  esac
done

[[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "arm64" ]] || die "run this on an Apple Silicon Mac"
# Homebrew's rustup is keg-only: put a cargo it installed on PATH for the Tauri CLI if none is there.
for dir in "$HOME/.cargo/bin" /opt/homebrew/opt/rustup/bin; do
  if ! command -v cargo >/dev/null 2>&1 && [[ -x "$dir/cargo" ]]; then
    PATH="$dir:$PATH"
  fi
done
export PATH
for tool in node npm cargo codesign xcrun spctl security plutil; do
  command -v "$tool" >/dev/null 2>&1 || die "missing tool: $tool"
done

# Prints the names of the given variables that are unset or empty.
missing() {
  local name
  for name in "$@"; do
    [[ -n "${!name:-}" ]] || printf '%s ' "$name"
  done
}

# Decide the mode from the environment. Partial credentials are an error, not a silent fallback.
id_set=0
# "-" means ad-hoc, which is the local mode.
[[ -n "${APPLE_SIGNING_IDENTITY:-}" && "$APPLE_SIGNING_IDENTITY" != "-" ]] && id_set=1
pw_missing="$(missing APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID)"
key_missing="$(missing APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH)"
pw_any=0
key_any=0
[[ "$pw_missing" != "APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID " ]] && pw_any=1
[[ "$key_missing" != "APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH " ]] && key_any=1

# Same precedence as Tauri: a complete Apple ID set wins over an API key.
notary=""
if [[ -z "$pw_missing" ]]; then
  notary="apple-id"
elif [[ -z "$key_missing" ]]; then
  [[ -f "$APPLE_API_KEY_PATH" ]] || die "APPLE_API_KEY_PATH does not point to a file: $APPLE_API_KEY_PATH"
  notary="api-key"
elif [[ $pw_any -eq 1 || $key_any -eq 1 ]]; then
  die "incomplete notarization credentials: the Apple ID route is missing ${pw_missing% }; the API key route is missing ${key_missing% }"
fi

if [[ $id_set -eq 1 ]]; then
  [[ -n "$notary" ]] || die "APPLE_SIGNING_IDENTITY is set but notarization credentials are not; a signed app that is not notarized is still blocked on other Macs (set APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID or APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_PATH)"
  identity_line="$(security find-identity -v -p codesigning | grep -F -- "$APPLE_SIGNING_IDENTITY" || true)"
  [[ -n "$identity_line" ]] || die "no valid code signing identity matching \"$APPLE_SIGNING_IDENTITY\" in the keychain (security find-identity -v -p codesigning)"
  [[ "$(printf '%s\n' "$identity_line" | wc -l | tr -d ' ')" == "1" ]] || die "\"$APPLE_SIGNING_IDENTITY\" matches more than one identity; use the full name or the SHA-1"
  [[ "$identity_line" == *"Developer ID Application:"* ]] || die "\"$APPLE_SIGNING_IDENTITY\" is not a Developer ID Application certificate: $identity_line"
  MODE="release"
else
  [[ -z "$notary" ]] || die "notarization credentials are set but APPLE_SIGNING_IDENTITY is not"
  MODE="local"
fi

if [[ "$MODE" == "release" ]]; then
  log "mode: release (Developer ID signing, hardened runtime, notarization via $notary)"
  log "identity: $(printf '%s' "$identity_line" | sed 's/^ *[0-9]*) //')"
else
  log "mode: local (ad-hoc signing, no notarization)"
  warn "no signing credentials: the app will run on this Mac, but Gatekeeper will block it on any other Mac. See docs/RELEASING.md."
fi
if [[ $CHECK_ONLY -eq 1 ]]; then
  log "--check: credentials and tools are consistent, not building"
  exit 0
fi

# 1. Stage a fresh, hash-verified llama-server and its dylibs.
"$ROOT/scripts/fetch-llama-server.sh" --force

# 2. Re-sign them with the Developer ID and the hardened runtime. Tauri signs them again while
# bundling; signing here as well means a bad identity fails before the long build starts.
if [[ "$MODE" == "release" ]]; then
  for f in "$LIB"/*.dylib; do
    codesign --force --timestamp --options runtime --sign "$APPLE_SIGNING_IDENTITY" "$f"
  done
  codesign --force --timestamp --options runtime --entitlements "$ENTITLEMENTS" \
    --sign "$APPLE_SIGNING_IDENTITY" "$SIDECAR"
  for f in "$LIB"/*.dylib "$SIDECAR"; do
    codesign --verify --strict "$f" || die "signature check failed: $f"
  done
  log "re-signed llama-server and $(find "$LIB" -name '*.dylib' | wc -l | tr -d ' ') dylibs with the Developer ID"
fi

# Rust keeps the path of every source file in the program (for panic messages), and those paths
# start with the home folder, so with the name of whoever built it. Replace them, so the app that
# people download does not carry that name. The last matching prefix wins.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=$ROOT=/src --remap-path-prefix=$HOME/.cargo=/cargo"

# 3. Build the .app (and the .dmg in release mode). With the APPLE_* variables set, Tauri signs,
# notarizes and staples the .app.
cd "$APP_DIR"
npm ci
if [[ "$MODE" == "release" ]]; then
  npm run tauri build -- --bundles app,dmg
else
  # Ad-hoc signatures carry no Team ID, so the hardened runtime's library validation would refuse
  # the bundled dylibs. Local builds therefore drop the hardened runtime; release builds keep it.
  env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID -u APPLE_API_KEY -u APPLE_API_ISSUER -u APPLE_API_KEY_PATH \
    APPLE_SIGNING_IDENTITY="-" \
    npm run tauri build -- --bundles app --config '{"bundle":{"macOS":{"hardenedRuntime":false}}}'
fi
cd "$ROOT"

# 4. Find the outputs.
PRODUCT="$(plutil -extract productName raw -o - "$CONF")"
VERSION="$(plutil -extract version raw -o - "$CONF")"
BUNDLE_DIR="${CARGO_TARGET_DIR:-$ROOT/target}/release/bundle"
APP="$BUNDLE_DIR/macos/$PRODUCT.app"
DMG="$BUNDLE_DIR/dmg/${PRODUCT}_${VERSION}_aarch64.dmg"
[[ -d "$APP" ]] || die "build finished but $APP is missing"
# Local builds make no .dmg: the disk image step drives Finder and fails without that permission.
[[ "$MODE" != "release" || -f "$DMG" ]] || die "build finished but $DMG is missing"

# 5. Verify.
codesign --verify --deep --strict --verbose=2 "$APP"
[[ -x "$APP/Contents/MacOS/llama-server" ]] || die "the bundle has no Contents/MacOS/llama-server"
for name in $(tail -n +2 "$TAURI_DIR/binaries/.llama-build"); do
  [[ -f "$APP/Contents/Frameworks/$name" ]] || die "the bundle is missing Contents/Frameworks/$name"
done
# Starting the sidecar from inside the bundle proves the rpath and library validation both work.
"$APP/Contents/MacOS/llama-server" --version 2>&1 | grep '^version:' || die "the bundled llama-server does not start"
# The brain tool links the same dylibs from Contents/Frameworks.
"$APP/Contents/MacOS/lah-brain" --version | grep -q '^lah-brain' || die "the bundled lah-brain does not start"
# The Apple router helper (or its labeled stub) must start and answer --check.
"$APP/Contents/MacOS/lah-apple-router" --check | grep -q '"available"' || die "the bundled lah-apple-router does not answer --check"

if [[ "$MODE" == "release" ]]; then
  # Every Mach-O in the bundle must carry the same Team ID, or library validation fails at runtime.
  teams="$(for f in "$APP/Contents/MacOS/"* "$APP/Contents/Frameworks/"*.dylib; do
    codesign -dv "$f" 2>&1 | sed -n 's/^TeamIdentifier=//p'
  done | sort -u)"
  [[ "$(printf '%s\n' "$teams" | wc -l | tr -d ' ')" == "1" && "$teams" != "not set" ]] ||
    die "signatures in the bundle do not share one Team ID: $(printf '%s ' $teams)"
  log "every binary in the bundle is signed by team $teams"

  spctl -a -vv -t exec "$APP"
  xcrun stapler validate "$APP"

  # Tauri notarizes the .app; notarize and staple the .dmg too so it opens cleanly offline.
  if ! xcrun stapler validate "$DMG" >/dev/null 2>&1; then
    if [[ "$notary" == "api-key" ]]; then
      notary_args=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
    else
      notary_args=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
    fi
    codesign --verify "$DMG" >/dev/null 2>&1 || codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG"
    log "notarizing $(basename "$DMG") (this can take a few minutes)"
    xcrun notarytool submit "$DMG" --wait "${notary_args[@]}"
    xcrun stapler staple "$DMG"
  fi
  xcrun stapler validate "$DMG"
  spctl -a -vv -t open --context context:primary-signature "$DMG"
  log "release ready:"
else
  warn "this build is ad-hoc signed and not notarized: other Macs will refuse to open it."
  log "local build ready:"
fi
log "  $APP"
if [[ -f "$DMG" ]]; then log "  $DMG"; fi
