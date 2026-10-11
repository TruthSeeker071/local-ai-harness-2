# Windows and Linux (phase 5)

Status: builds for both are in place but have **not run on real Windows or Linux hardware yet**. The Rust crates type-check for `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu` from the Mac; CI (`.github/workflows/ci.yml`) builds and tests on all three systems once the repo has a remote. Done when: the same build passes the phase 2 test below on the RTX 2080 Ti PC.

## What is platform specific

| | Windows | Linux |
| --- | --- | --- |
| GPUs | NVIDIA from `nvidia-smi`; AMD and Intel from the registry (`HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\00xx`, `HardwareInformation.qwMemorySize`, read with `reg query`) | NVIDIA from `nvidia-smi`; AMD from `rocm-smi` or `/sys/class/drm` |
| AI budget | VRAM of the largest card (at least 2 GiB), else half of RAM | same |
| Power | `GetSystemPowerStatus` (no battery = mains) | `/sys/class/power_supply` |
| Thermal | always nominal | always nominal |
| Engine | llama.cpp CUDA 12.4 or Vulkan build | llama.cpp Vulkan or CPU build |
| Sidecar staging | `scripts/fetch-llama-server.ps1` | `scripts/fetch-llama-server-linux.sh` |
| Bundle config | `app/src-tauri/tauri.windows.conf.json` (NSIS) | `app/src-tauri/tauri.linux.conf.json` (.deb, AppImage) |
| Kill on app crash | job object with kill-on-close | `/bin/sh` pipe watchdog (as on macOS) |
| Data folder | `%LOCALAPPDATA%\com.localaiharness.app` | `~/.local/share/com.localaiharness.app` |

Layout: llama.cpp loads its backends (`ggml-cpu-*`, `ggml-cuda`, `ggml-vulkan`) only from the folder of the llama-server executable, so every llama.cpp file sits next to it. Windows: `llama-server.exe` is the externalBin sidecar and the DLLs are resources mapped to the install folder (Tauri puts resources next to the exe on Windows). Linux: llama-server and every library are externalBin entries, so they land in `/usr/bin` (the binaries use `RUNPATH $ORIGIN`). Both platform configs replace the base `externalBin` list, which leaves out the macOS-only Apple router helper (`lah-apple-router`); there the Apple router choice reports itself unavailable and the rules decide.

## Phase 5 acceptance on the RTX 2080 Ti PC

### Prerequisites

- Windows 10 or 11, x64. NVIDIA driver 551.61 or newer; `nvidia-smi` in a terminal shows the RTX 2080 Ti with 11264 MiB.
- Git, Node 22 LTS, Rust via rustup (MSVC toolchain), Visual Studio Build Tools with "Desktop development with C++". WebView2 (built into Windows 11).
- NASM, or `$env:AWS_LC_SYS_PREBUILT_NASM = "1"` in the build terminal (the TLS crate then uses its prebuilt objects).
- Free disk: about 6 GB for the model, 3 GB for the CUDA files and the installer, 5 GB for the Rust build.

### Build (PowerShell, repo root)

```powershell
$env:AWS_LC_SYS_PREBUILT_NASM = "1"
powershell -ExecutionPolicy Bypass -File scripts\fetch-llama-server.ps1
cargo test -p harness-core -p harness-cli
cargo run -p harness-cli -- scan
cargo run -p harness-cli -- status
cd app; npm ci; npm run tauri build -- --bundles nsis; cd ..
```

- The fetch script downloads llama.cpp b11476 (CUDA 12.4 build plus NVIDIA's runtime DLLs, about 650 MB), checks the sha256 of both zips, stages them and runs the staged copy: it must end with `done` and list `CUDA0: NVIDIA GeForce RTX 2080 Ti` under "devices llama.cpp sees". `-Variant vulkan` stages the Vulkan build instead.
- `scan` must show `gpu NVIDIA GeForce RTX 2080 Ti (11.0 GiB, dedicated)`, `AI budget 11.0 GiB` and `power plugged in`. `status` must show `default qwen3.5-9b` (the `pc-rtx2080ti` simulation prints the same: `harness --sim pc-rtx2080ti scan`).
- The installer is `target\release\bundle\nsis\Local AI Harness_0.1.0_x64-setup.exe`. Install it (per user; default folder `%LOCALAPPDATA%\Local AI Harness`). CI can also build it: run the workflow by hand with `llama_variant = cuda` and download the `windows-nsis-cuda` artifact.

### Fresh-user run of the installed app

```powershell
$data = "$env:LOCALAPPDATA\com.localaiharness.app-e2e"
if (Test-Path $data) { Remove-Item -Recurse -Force $data }
$env:LAH_DATA_DIR = $data
$env:LAH_E2E_AUTOSEND = "Hi! In two sentences, what can you help me with?"
$env:LAH_E2E_EXIT = "1"
$env:RUST_LOG = "info"
$app = "$env:LOCALAPPDATA\Local AI Harness\local-ai-harness-app.exe"
Start-Process -FilePath $app -Wait -RedirectStandardError "$env:TEMP\lah-e2e-stderr.log"
Get-Content "$data\e2e-result.json"
```

No `LAH_DEFAULT_MODEL`: setup downloads this PC's real default (qwen3.5-9b, its 5.7 GB `Q4_K_M` file), then the UI sends the message and the app quits 3 s after the answer. `LAH_E2E_SNAPSHOT` is macOS only; take a screenshot by hand if wanted.

### What to check

1. `e2e-result.json`: `"ok": true` and a sensible `reply.text`.
   - `decision.pick.model_id` is `qwen3.5-9b` with `context_tokens` 16384. Plugged in and cool, the pick names `Q8_0` (as the simulation does); the engine still runs the installed `Q4_K_M` file, because any installed file of the picked model is used before downloading another.
   - `decision.hardware`: `os` `windows`, `gpus[0].name` `NVIDIA GeForce RTX 2080 Ti`, `gpus[0].vram_bytes` 11811160064, `ai_budget_bytes` the same, `memory_bandwidth_gbps` 616, `power` `ac`.
   - `status.llama_server` is the `llama-server.exe` in the install folder.
   - `reply.decode_tps` in the tens of tokens per second. Single digits mean the model ran on the CPU.
2. `%TEMP%\lah-e2e-stderr.log`: `harness ready` with the same llama_server path, `llama-server ready`, and no `no watchdog for llama-server` warning.
3. `$data\logs\llama-main.log` (llama.cpp's own output): `found 1 CUDA devices` with `NVIDIA GeForce RTX 2080 Ti, compute capability 7.5`, `offloaded N/N layers to GPU` (both numbers equal), a `CUDA0 model buffer size` line, and no `out of memory` or `failed to allocate`. Windows itself keeps part of the VRAM for the desktop; if the 9B load fails or spills into shared memory (very slow), that is the budget, not the build: report the log.
4. No console window opened while the app ran, and afterwards `Get-Process llama-server -ErrorAction SilentlyContinue` prints nothing.
5. Crash cleanup: start the app normally, send a message, end `local-ai-harness-app.exe` in Task Manager while it answers. `llama-server.exe` must disappear with it (the job object).

## Linux notes

- Build: `scripts/fetch-llama-server-linux.sh` (Vulkan build; `--cpu` for the CPU-only build, which then needs the CPU list it prints in `tauri.linux.conf.json`), then in `app/`: `npm ci && npm run tauri build -- --bundles deb` (or `appimage`). System packages are in the `linux` job of the CI workflow.
- The .deb depends on `libgomp1` and `libvulkan1`; `libssl3` is assumed present. The Vulkan backend is skipped, not fatal, without a Vulkan driver; llama.cpp then runs on the CPU.
- llama-server and its libraries go to `/usr/bin`, so the .deb conflicts with a distribution package that also ships `/usr/bin/llama-server`.
- Intel GPUs are not detected on Linux (the machine counts as CPU only). A CUDA build for Linux exists upstream but is not staged.

## Checking from a Mac

```sh
rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
for T in x86_64-pc-windows-msvc x86_64-unknown-linux-gnu; do
  cargo check -p harness-core -p harness-cli --tests --target $T \
    --config "target.$T.aws_lc_0_45_0.rustc-cfg=[\"universal\"]" \
    --config "target.$T.aws_lc_0_45_0.include=\"/nonexistent\""
done
```

The two `--config` lines skip aws-lc-sys's C build (it needs the target's C headers); `cargo check` never links, so nothing else needs them. `cargo check -p local-ai-harness-app --target x86_64-pc-windows-msvc` stops in build scripts, not in our code: tauri-build first needs the staged sidecar (`binaries/llama-server-x86_64-pc-windows-msvc.exe`), then tauri-winres needs `llvm-rc` (not on this Mac). On Linux it needs the GTK and WebKitGTK development files. Check the app crate in CI or on the target machine.

## Known gaps

- Nothing here has run on real Windows or Linux hardware; the Windows and Linux test suites have not run either (CI is written but there is no remote yet).
- `scripts/fetch-llama-server.ps1` has never been executed (no PowerShell on the Mac). Its pinned hashes match the GitHub release API for b11476 and the zip listings (files at the zip root, every DLL it requires present) were read from the release. `scripts/fetch-llama-server-linux.sh` has not run either; the library list in `tauri.linux.conf.json` was checked against the b11476 tarballs (NEEDED entries and `RUNPATH $ORIGIN` read with objdump).
- Registry display keys outlive removed cards: a card that was swapped out without uninstalling its driver can still be listed with its old VRAM. NVIDIA cards come from `nvidia-smi` first, so this only affects AMD and Intel entries.
- Integrated AMD and Intel GPUs report only their small dedicated carve-out; at 2 GiB or more it becomes the AI budget, which undercounts what llama.cpp's Vulkan backend can use.
- The CUDA installer carries about 1.2 GB of NVIDIA and llama.cpp DLLs.
- MCP servers started through a `.cmd` script must name it in full on Windows (`npx.cmd`, not `npx`).
