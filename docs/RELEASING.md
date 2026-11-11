# Releasing Local AI Harness 2 (macOS)

The app ships its own engine: the official llama.cpp `llama-server` for macOS arm64, pinned to one build and verified by sha256. Nothing from Homebrew is bundled.

## What goes into the bundle

| Source (git-ignored, made by `scripts/fetch-llama-server.sh`) | In `Local AI Harness 2.app` | Config |
| --- | --- | --- |
| `app/src-tauri/binaries/llama-server-aarch64-apple-darwin` | `Contents/MacOS/llama-server` | `bundle.externalBin` |
| `app/src-tauri/binaries/lib/*.dylib` (10 files) | `Contents/Frameworks/` | `bundle.macOS.frameworks` |
| `app/src-tauri/binaries/lah-apple-router-aarch64-apple-darwin` (built by `scripts/build-apple-router.sh`, which the fetch script runs) | `Contents/MacOS/lah-apple-router` | `bundle.externalBin` |
| `app/src-tauri/binaries/lah-brain-aarch64-apple-darwin` (the brain scan and brain dial tool, built by `scripts/build-brain.sh` against the staged dylibs, which the fetch script runs) | `Contents/MacOS/lah-brain` | `bundle.externalBin` |

- `llama-server` links its dylibs as `@rpath/...`. The fetch script keeps its `@loader_path` rpath and adds `@executable_path/../Frameworks`, so it finds them in the bundle. `engine::find_llama_server` looks next to the app executable first, so the app uses this copy.
- In `tauri dev` and `cargo build`, tauri-build copies the sidecar to `target/debug/llama-server` and the dylibs to `target/Frameworks`, where the same rpath finds them.
- The binaries need macOS 13.3 (`minos` in every Mach-O), so `minimumSystemVersion` is `13.3`, not 13.0.
- Everything else they link is macOS itself. `/usr/lib/librdma.dylib` is a weak link (`LC_LOAD_WEAK_DYLIB`) from the binary and most dylibs, so the server still starts on a macOS that does not ship it.
- `lah-apple-router` is the Swift helper for the Apple on-device router (`helpers/apple-router/main.swift`, `picker/apple.rs`). It needs the macOS 26 SDK to build; it weak-links FoundationModels, so it starts on macOS 13.3 and reports itself unavailable below macOS 26. Without that SDK, or when `swiftc` fails, the build script writes a clearly labeled STUB that answers `--check` with `available: false`, so the bundle still builds and the app uses its rules.
- **Run `scripts/fetch-llama-server.sh` once before any build of the app crate** (including `cargo test --workspace`). tauri-build fails when the sidecar or a listed dylib is missing. The script is idempotent: it does nothing when the pinned build is already staged (`--force` redoes it).

## Prerequisites for a public release

1. **Apple Developer Program** membership (99 USD per year) at developer.apple.com.
2. A **Developer ID Application** certificate in the login keychain (Xcode > Settings > Accounts > Manage Certificates > +, or the Certificates page on developer.apple.com). Check with `security find-identity -v -p codesigning`.
3. Notarization credentials, one of:
   - Apple ID + an **app-specific password** (appleid.apple.com > Sign-In and Security > App-Specific Passwords) + your Team ID.
   - An **App Store Connect API key** (App Store Connect > Users and Access > Integrations > Keys, role Developer): key id, issuer id and the downloaded `AuthKey_XXXX.p8`.
4. Xcode command line tools, Node and npm, Rust (`cargo`).

## Commands

Local build, no Apple account (runs on this Mac only):

```sh
scripts/release-mac.sh
```

Signed and notarized release:

```sh
export APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)"
export APPLE_ID="you@example.com"
export APPLE_PASSWORD="abcd-efgh-ijkl-mnop"      # app-specific password, not your Apple ID password
export APPLE_TEAM_ID="TEAMID"
# or, instead of the three above:
# export APPLE_API_KEY="KEYID" APPLE_API_ISSUER="issuer-uuid" APPLE_API_KEY_PATH="$HOME/keys/AuthKey_KEYID.p8"

scripts/release-mac.sh --check    # validates the variables and the keychain identity, builds nothing
scripts/release-mac.sh
```

The script:

1. refuses partial credentials (a signed but unnotarized app is blocked just like an unsigned one);
2. runs `fetch-llama-server.sh --force` (fresh download, hash check, flag check);
3. re-signs the sidecar and every dylib with the Developer ID, hardened runtime and a secure timestamp;
4. runs `npm ci` and `npm run tauri build -- --bundles app,dmg` (Tauri signs the app inside out, then notarizes and staples the `.app`);
5. notarizes and staples the `.dmg` too, then verifies with `codesign --verify --deep --strict`, a launch of the bundled `llama-server`, a same-Team-ID check on every binary, `spctl -a -vv` and `xcrun stapler validate`.

Output: `target/release/bundle/macos/Local AI Harness 2.app` and `target/release/bundle/dmg/Local AI Harness 2_<version>_aarch64.dmg`.

A local bundle without the dmg, as made for version 2's final check (2026-11-11), from `app/`:

```sh
APPLE_SIGNING_IDENTITY="-" npm run tauri build -- --bundles app --config '{"bundle":{"macOS":{"hardenedRuntime":false}}}'
```

Add `--features e2e` only for a smoke run with the testing aids of `docs/APP_CONTRACT.md`; never ship that build.

Without credentials the script builds with ad-hoc signatures and the hardened runtime off, and warns that other Macs will block the app.

## How notarization and stapling work

- **Signing** proves who built each binary. Gatekeeper only trusts Developer ID signatures, and every Mach-O file (app, sidecar, each dylib) must be signed, with the hardened runtime on executables.
- **Notarization**: the signed app is uploaded to Apple (`notarytool`), which scans it and records a ticket for its code hashes. It usually takes a few minutes.
- **Stapling** (`stapler staple`) attaches that ticket to the `.app` or `.dmg`, so Gatekeeper can verify it on first launch without asking Apple's servers. A notarized but unstapled app still works when the Mac is online.

## Hardened runtime and entitlements

`app/src-tauri/entitlements.plist` is intentionally empty. Measured on build b11476:

- A hardened `llama-server` ran inference on Metal (all layers on the GPU) with no JIT or unsigned-memory entitlement.
- `com.apple.security.cs.disable-library-validation` is not needed because the sidecar and every dylib carry the same Developer ID Team ID. With ad-hoc dylibs the hardened runtime refuses to load them ("mapping process and mapped file (non-platform) have different Team IDs"); that is why the local build turns the hardened runtime off instead of weakening the release build.
- The app is not sandboxed and the engine listens on 127.0.0.1 only, so no network entitlement applies.

## Updating the pinned llama.cpp build

1. Pick a release at https://github.com/ggml-org/llama.cpp/releases with a `llama-bNNNNN-bin-macos-arm64.tar.gz` asset.
2. Hash the asset (GitHub's API also lists it as the asset `digest`):
   ```sh
   curl -fsSL -o /tmp/llama.tgz https://github.com/ggml-org/llama.cpp/releases/download/bNNNNN/llama-bNNNNN-bin-macos-arm64.tar.gz && shasum -a 256 /tmp/llama.tgz
   ```
3. Set `LLAMA_BUILD` and `LLAMA_SHA256` in `scripts/fetch-llama-server.sh`. Move Windows and Linux to the same build: `$LlamaBuild` and the asset hashes in `scripts/fetch-llama-server.ps1`, `LLAMA_BUILD`, `SHA256_VULKAN` and `SHA256_CPU` in `scripts/fetch-llama-server-linux.sh` (see docs/WINDOWS.md).
4. Run `scripts/fetch-llama-server.sh --force`. It fails if the build drops an engine flag, links a non-system library, needs a newer macOS than `minimumSystemVersion`, or if the dylib set changed (it then prints the exact `frameworks` list to paste into `tauri.conf.json`).
5. Run the live engine tests against the new build:
   ```sh
   cargo build -p local-ai-harness-app
   LAH_LLAMA_SERVER="$PWD/target/debug/llama-server" cargo test -p harness-core --test engine_live --test orchestrator_live
   ```

## Turning on auto-updates later (Tauri updater)

Not enabled yet: it needs an update signing keypair that only the publisher should hold. To turn it on:

1. Generate the keypair (separate from the Apple certificate):
   ```sh
   cd app && npm run tauri signer generate -- -w ~/.tauri/local-ai-harness.key
   ```
   Keep `~/.tauri/local-ai-harness.key` and its password secret and backed up; never commit them. If the key is lost, installed copies can never accept another update.
2. Add the plugin: `cargo add tauri-plugin-updater` in `app/src-tauri`, `npm install @tauri-apps/plugin-updater` in `app`, register `tauri_plugin_updater::Builder::new().build()` in the Tauri builder, and add `"updater:default"` to the capability file.
3. Config (`tauri.conf.json`):
   ```json
   "bundle": { "createUpdaterArtifacts": true },
   "plugins": {
     "updater": {
       "pubkey": "<contents of ~/.tauri/local-ai-harness.key.pub>",
       "endpoints": ["https://<your host>/local-ai-harness/latest.json"]
     }
   }
   ```
4. Build with the private key in the environment:
   ```sh
   export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/local-ai-harness.key"
   export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="..."
   scripts/release-mac.sh
   ```
   This also produces `Local AI Harness.app.tar.gz` and its `.sig` under `target/release/bundle/macos/`.
5. Upload the `.app.tar.gz` (under a name without spaces, for example `Local-AI-Harness.app.tar.gz`) and serve a `latest.json` at the endpoint:
   ```json
   {
     "version": "0.2.0",
     "notes": "What changed",
     "pub_date": "2026-10-08T12:00:00Z",
     "platforms": {
       "darwin-aarch64": {
         "signature": "<contents of the .app.tar.gz.sig file>",
         "url": "https://<your host>/local-ai-harness/0.2.0/Local-AI-Harness.app.tar.gz"
       }
     }
   }
   ```
   Updates must still be Developer ID signed and notarized; the updater signature is an extra check, not a replacement.
