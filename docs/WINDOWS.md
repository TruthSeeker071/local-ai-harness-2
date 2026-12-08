# Local AI Harness 2 on Windows and Linux

Short version: the Windows installer and the Linux build are made and checked by an automatic build service (GitHub Actions) every time the code changes, but **no person has run them on a real Windows PC or a real Linux PC yet**. The Mac version is the one that has been used by hand. This page says what you get, how to install it, and exactly what has and has not been checked.

## Install on Windows

You need Windows 10 or 11 (64-bit) and about 1 GB of free disk space for the app, plus room for the AI models you add (a small one is 1 to 3 GB, a large one 6 GB or more).

1. Get the installer, a file called `Local-AI-Harness-2-windows-x64-setup.exe` (from the project's Releases page, or from the "local-ai-harness-2-windows" download of a build run).
2. Double-click it. It installs for your own account only: it does not ask for an administrator password, and it puts the app in `%LOCALAPPDATA%\Local AI Harness 2` (that is `C:\Users\<you>\AppData\Local\Local AI Harness 2`).
3. **Windows SmartScreen will probably warn you.** The installer is not signed with a paid publisher certificate, so Windows shows a blue box, "Windows protected your PC", and says the publisher is unknown. That is expected for an unsigned app and it does not mean the file is damaged. To go on: click **More info**, then click **Run anyway**. If you would rather not, do not install it; nothing else changes on your PC.
4. If your PC lacks Microsoft's WebView2 (Windows 11 and up-to-date Windows 10 have it), the installer fetches it for you. This needs an internet connection once.
5. Start "Local AI Harness 2" from the Start menu. The first start walks you through picking a first model.

To remove it: Windows Settings, Apps, Installed apps, "Local AI Harness 2", Uninstall. Your models and chats stay in the data folder below until you delete that folder yourself.

## Which graphics cards work

The installer carries the **Vulkan** build of the AI engine (llama.cpp). Vulkan is a standard that current drivers of all three big makers provide:

- **NVIDIA** (GeForce GTX 10 series and newer) with a recent driver.
- **AMD** (Radeon RX 5000 series and newer) with a recent Adrenalin driver.
- **Intel** (Arc, and the graphics built into recent Core processors) with a recent driver.

With no usable graphics driver, or an old card, the app still works: it runs the model on the processor (CPU), which is slower. The app shows which one it is using.

NVIDIA owners who find Vulkan slower than they expect can build a **CUDA** version from source (below). It is bigger (about 1.2 GB installed), works only on NVIDIA cards with driver 551.61 or newer, and has had the same amount of testing: none on real hardware.

Brain Scan and Brain Dials (the X-ray tools that look inside the model) use the same engine. They have only been tried on a Mac so far; on Windows they run through the same Vulkan or CPU engine but have not been tried on a real graphics card.

## Where your data lives

Everything stays on your PC.

| What | Windows | Linux |
| --- | --- | --- |
| Settings, chats, assistants, dials, logs | `%LOCALAPPDATA%\com.localaiharness.v2` | `~/.local/share/com.localaiharness.v2` |
| Models you download or add | the `models` folder inside the folder above | same |
| The app and its engine | `%LOCALAPPDATA%\Local AI Harness 2` | `/usr/bin` (the .deb) |

Version 1 of the app keeps its data in `com.localaiharness.app` next to it. Version 2 only **reads** the models version 1 downloaded; it never changes or deletes them. The `LAH_DATA_DIR` setting moves the whole data folder (used by the tests).

## Install on Linux

A `.deb` package (Debian, Ubuntu and relatives) is built by the same service. It needs `libgomp1` and `libvulkan1` (the package asks for them) and a graphical desktop with WebKitGTK 4.1. It is the least tested of the three: treat it as a preview. Intel graphics are not detected on Linux (the machine then counts as CPU only).

## Build from source

Needs: Git, Node 22, Rust (rustup, MSVC toolchain on Windows), Visual Studio 2022 or Build Tools with "Desktop development with C++" (this also supplies the compiler for the brain tool). From a PowerShell in the repository folder:

```powershell
$env:AWS_LC_SYS_PREBUILT_NASM = "1"                       # skips needing NASM for the TLS library
powershell -ExecutionPolicy Bypass -File scripts\fetch-llama-server.ps1            # Vulkan (default)
#   -Variant cpu      no graphics acceleration, 19 MB download
#   -Variant cuda     NVIDIA only, about 1.2 GB installed
cargo test -p harness-core -p harness-cli
cd app; npm ci; npm run tauri build -- --bundles nsis; cd ..
```

`fetch-llama-server.ps1` downloads the pinned llama.cpp release b11476, checks its sha256, stages `llama-server.exe` and the DLLs where the installer picks them up, and then runs `scripts\build-brain.ps1`. That script builds `lah-brain.exe` (native/lah-brain) with the Visual Studio C++ compiler. The llama.cpp zips ship DLLs but no import libraries, so it first makes them: for each DLL it lists the exported names with `dumpbin /exports`, writes a `.def` file and runs `lib /def:... /machine:x64`. The installer lands in `target\release\bundle\nsis`.

Linux: `scripts/fetch-llama-server-linux.sh` (needs `g++`, builds the brain tool the same way), then in `app/`: `npm ci && npm run tauri build -- --bundles deb`. On a Mac, `scripts/fetch-llama-server.sh` does both steps.

Try it without the app: `scripts\ci-smoke.ps1 C:\path\to\small-model.gguf` (Linux and Mac: `scripts/ci-smoke.sh`) adds the model, tests it, asks it a question, runs an X-ray, and builds a brain scan and dial, printing PASS or FAIL for each.

## How the Windows parts differ

- **No console windows.** The engine (`llama-server.exe`), the brain tool (`lah-brain.exe`), hardware lookups and tool servers start with Windows' "no console window" flag, so no black boxes flash up.
- **They die with the app.** Each child process is put in a Windows "job object" set to kill its members when the app's last handle to the job closes, which Windows does even if the app crashes or is ended in Task Manager. (On Mac and Linux a small watchdog does this.)
- **Files next to the app.** The engine loads its CPU, Vulkan and CUDA parts only from its own folder, so the installer puts every DLL beside `llama-server.exe` and `lah-brain.exe`.
- **Hardware detection.** NVIDIA cards come from `nvidia-smi`, AMD and Intel cards from the Windows registry; the model budget is the video memory of the biggest card (at least 2 GiB), otherwise half the RAM. Power comes from `GetSystemPowerStatus`; a PC with no battery counts as plugged in. Heat is always treated as normal.
- **Apple router.** The Apple on-device picker helper is Mac only. On other systems the rule-based router decides.

## What the automatic build verifies

Every push runs the Windows and Linux jobs (`.github/workflows/ci.yml`). The Mac job runs only when started by hand (Actions, then CI, then "Run workflow"), because Mac minutes cost ten times as much on a private repository and the Mac build is checked on the developer's Mac. The Windows job first passed from start to finish on 2026-12-04.

- **Mac:** builds the engine files and the brain tool, runs every Rust test (core, command line, app) and the web UI tests, builds the web UI.
- **Windows:** builds the brain tool with the real Visual Studio compiler against the real llama.cpp DLLs, runs the Rust tests for core and command line on Windows, builds the web UI, runs `scripts/ci-smoke.ps1` on a downloaded 0.5 B-parameter model (add it, test it, answer a question, X-ray, brain scan, dial build), builds the installer, **installs it silently** and checks that the engine, the brain tool and the DLLs are in the installed folder and start. Last, it **starts the installed app**, checks that its window and web view are up and that it stays open, and saves a picture of the screen (artifact `windows-app-screenshot`).
- **Linux:** system packages, Rust tests for core and command line. The engine staging, the .deb build and a smoke test run as well, but a failure there does not fail the build (the step still shows green, so read its log). All three passed on 2026-12-04.

Starting `.github/workflows/release.yml` by hand (Actions, then Release, then "Run workflow") builds the Mac app (zipped, signed only with an ad-hoc signature) and the Windows installer and attaches both to a **draft** release for you to publish by hand.

## What has never run on real hardware

Be honest with yourself about these before you rely on it:

- Nobody has used the Windows installer or the Linux package on a real PC with a real person at the screen. The automatic build installs the Windows app and starts it, but it does not answer a question from inside the app window. A picture of the installed app on the build machine is in `docs/screenshots-v2/windows/first-run-installed-app.png`.
- Brain Scan and brain dials crashed on some build machines (exit code 0xC0000374) until 2026-12-07. The likely cause is a memory bug in llama.cpp b11476 that only shows on Windows PCs whose processor has AMX (server class Intel Xeon): the brain tool now avoids it (`use_extra_bufts = false` in `native/lah-brain/lah-brain.cpp`). The fix has not yet been seen running on such a machine. The smoke test prints the processor name and runs the scan ten more times, so the next build on one confirms it or shows a remaining crash.
- The build service has no graphics card. So the Vulkan engine, the CUDA engine, Brain Scan and Brain Dials on a graphics card, the speed numbers, and the video memory detection for AMD and Intel cards have never been exercised.
- Whether the "no console window" flag and the kill-on-close job behave as intended (no flash, nothing left running after a crash) was reasoned from Microsoft's documentation and checked to compile for Windows; no one has watched it happen.
- Brain dials are passed to the engine by a path relative to the data folder, because the colon of a drive letter (`C:\...`) would break llama.cpp's FILE:STRENGTH form. The automatic build builds a dial on Windows but does not answer with one applied.
- The Windows build is unsigned: SmartScreen warns, as described above. Linux and macOS builds are not notarized either.
- The installer's behaviour on a PC without WebView2 has not been run: the build machine already has it.
- The Windows results come from GitHub's Windows Server build machine, not from a home PC with a consumer graphics card. The Linux app was built and its command line tools were run there, but the Linux app window was never opened.
- Registry display entries can outlive a removed card, and integrated AMD and Intel graphics report only their small dedicated memory, which undercounts what Vulkan can use.
- MCP tool servers started through a `.cmd` script must name it in full on Windows (`npx.cmd`, not `npx`).

## Checking the Rust code from a Mac

```sh
rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
for T in x86_64-pc-windows-msvc x86_64-unknown-linux-gnu; do
  cargo check -p harness-core -p harness-cli --all-targets --target $T \
    --config "target.$T.aws_lc_0_45_0.rustc-cfg=[\"universal\"]" \
    --config "target.$T.aws_lc_0_45_0.include=\"/nonexistent\""
done
```

The two `--config` lines skip the TLS library's C build (it needs the target's C headers); `cargo check` never links, so nothing else needs them. Both targets finish with no warnings. For the Windows app crate, add empty files `app/src-tauri/binaries/llama-server-x86_64-pc-windows-msvc.exe`, `lah-brain-x86_64-pc-windows-msvc.exe` and `binaries/windows/stub.dll`, and put a stand-in `llvm-rc` (any script that creates the file named after `/FO`) on the PATH; delete them afterwards. The Linux app crate needs the GTK and WebKitGTK development files and is checked only by the build service.
