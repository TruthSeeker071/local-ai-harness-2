# Local AI Harness

Local AI Harness is a desktop app (macOS first, Windows and Linux builds prepared) that runs AI models on the user's own computer and decides, for every message, which local model to use and whether to bring in a team of helper agents. It reads the machine (memory available to AI, power source, heat), sorts each request into one of six task kinds (chat, code, vision, long document, reasoning, research), scores every catalog model that fits for quality, memory fit, speed and the user's own thumbs up and down, and runs the winner in a bundled llama.cpp `llama-server`. On first launch it downloads this machine's default model after one "Get started" click, so the user never chooses a model. Research tasks that split into independent parts run as a lead agent plus helpers with file and web tools, and risky actions ask first. Everything stays on the device. A terminal tool, `harness`, drives the same core.

## Status by plan phase

The plan has five phases, each with a "done when" test. Numbers below come from runs on the development Mac (16 GB M1 Pro, macOS 26.5) unless a row says otherwise. Other Macs and PCs are simulated hardware profiles (`hardware::simulate`), not real machines.

| Phase | Done when | Status |
| --- | --- | --- |
| 1. Proof (test tool) | It picks sensibly for 8, 16 and 32 GB Macs | Met, on simulated profiles |
| 2. Mac app, first version | A new user goes from install to first answer without ever choosing a model | Met on this Mac; not signed or notarized |
| 3. Agents | A three-part research task runs in parallel on a 64 GB Mac and one part at a time on a 16 GB Mac | Met with a simulated 64 GB Mac |
| 4. Smarter and faster | Picks beat rules-only on your own test set of real requests | Partly: a router beats the rules, but too slowly to ship as the default; MLX not built |
| 5. Windows and Linux | The same build passes the phase 2 test on a Windows PC with an NVIDIA card | Not met: built and type-checked, never run on real hardware |

### Phase 1: proof

- `crates/harness-core/tests/phase1_acceptance.rs` (11 tests) checks rules 1 to 9 from `docs/ARCHITECTURE.md` with the real embedded catalog on simulated profiles, plugged in, nominal heat, nothing installed. All pass.
- Picks: `mac-8gb` qwen3.5-4b for every task; `mac-16gb` qwen3.5-9b for chat (gpt-oss-20b, a tight fit, for code); `mac-32gb` qwen3.6-35b-a3b for chat and qwen3.6-27b for code. `harness matrix` prints the full table for every profile and task.
- Only the 16 GB Mac is real. The 8, 24, 32, 48, 64 and 128 GB Macs and the PCs are fixed profiles (chip, memory, AI budget, bandwidth), as the plan suggested with llmfit.

### Phase 2: Mac app

- Fresh-user run of the built app bundle with an empty data folder (no `LAH_DEFAULT_MODEL`): the first-run screen showed this Mac's default, the one "Get started" consent downloaded qwen3.5-9b (Q4_K_M, 5.7 GB), and the autosent first message was answered by Qwen 3.5 9B at 21 tok/s, on battery at 25%. Screenshots: `docs/screenshots/app-first-run-9b-setup-10.png`, `-setup-60.png`, `-answer.png`.
- Latest smoke run of the app (2B already on disk, autosend, exit, snapshot): ok, qwen3.5-2b, 66 tok/s, no process left running.
- Rules-only pick per message, 12 curated models (plus Arch-Router, which is router-only and never offered for download automatically), downloads that resume (HTTP Range) and check free disk first (`store_download.rs`).
- **Not done: Developer ID signing and notarization.** They need the user's Apple Developer account (99 USD per year), a Developer ID Application certificate and notarization credentials. `scripts/release-mac.sh` does both once those exist (`docs/RELEASING.md`). Builds made here are ad-hoc signed and open only on this Mac; other Macs block them.

### Phase 3: agents

- Live test `live_team_on_a_simulated_64gb_mac_runs_helpers_at_once` (real llama-server, simulated `mac-64gb`): the plan gave 6 helper slots, the lead planned 3 subtasks for 3 files, all 3 helpers started at 3.8 s, at most 3 ran at once, and the merged answer arrived at 16.1 s.
- `mac-16gb` research plans 1 helper at a time (`agents_plan.rs`, and `x1` in `harness matrix`). The live orchestrator test on this Mac ran the same 3-part task with 3 slots (23.4 s, max concurrency 3) and with 1 slot (24.9 s, max concurrency 1).
- Tools: read, list, search and write files inside folders the user shares, fetch web pages, and MCP servers. A planted prompt injection in a workspace file did not cause a write (the permission gate was asked 0 times).
- Acceptance run with the CLI (`harness team`, three files on three topics, qwen3.5-2b and qwen3.5-9b installed): on the real 16 GB Mac the 9B led and its helpers took turns (max concurrency 1, helpers 50.9 s, total 82.2 s); with `--sim mac-64gb` the 9B led and three qwen3.5-2b helpers ran at once (max concurrency 3, helpers 13.4 s, total 71.1 s). A request to save the summary to a file reached the permission prompt; answering "n" left the folder unchanged.
- Caveats: no real 64 GB Mac was used. The `mac-64gb` runs took that profile's decisions but ran on this 16 GB M1 Pro, so their timings are not real 64 GB timings. The live tests above used only qwen3.5-2b. On a real 64 GB Mac the picker plans qwen3.6-27b as lead with 6 qwen3.5-4b helpers.

### Phase 4: smarter and faster

- **Eval** (`docs/EVAL.md`): 160 labeled requests, two labelers, a dev and a test split fixed before tuning, a decision rule written before the first test run. On the 106 agreed test lines, rules only: 65.1% task accuracy, picks 87.7% (mac-16gb) and 85.8% (mac-32gb) the same as with the gold labels. The qwen3.5-9b router on every request: 92.5% task accuracy, picks 99.1% and 97.2%, but 3,103 ms added per message. The 9B below rule confidence 0.575: picks 90.6% and 88.7%, 1,056 ms added, just over the 1,000 ms budget. The 2B router did not improve picks within the budget. **So a router does beat rules-only, but no setting did it within the latency budget, and the shipped default stays rules only (`RouterChoice::Off`).** Latency was measured on a busy machine (load average 5 to 28).
- **Routers built**: the loaded model (measured above), Apple's on-device model through a Swift helper, and Arch-Router 1.5B. Both of the last two are untested live:
  - Apple's router needs Apple Intelligence turned on (macOS 26). It is off on this Mac, so only the unavailable path ran; the helper's answer path has never produced an answer.
  - Arch-Router's license (Katanemo Community License) needs a separate commercial license for commercial use, so it is never downloaded automatically. It was not downloaded here; `harness pull arch-router-1.5b` gets it, and the app has no download button for it yet.
- **Learning from thumbs up and down**: built and tested. One thumbs down flips a close pick to the runner-up; a model that does not fit is never picked however it is rated; retries count as half a thumbs down; tallies survive restarts.
- **First-launch speed test**: built. It runs once in the background after setup, and every solo answer with at least 16 tokens records its measured speed, which then replaces the estimate.
- **MLX engine: not built.** It needs a Python MLX runtime and MLX-format copies of the models, about 5 GB more disk, which this Mac does not have free. llama.cpp is the only engine.

### Phase 5: Windows and Linux

- Built: GPU detection for NVIDIA (`nvidia-smi`), AMD (`rocm-smi`, sysfs) and AMD and Intel on Windows (display-adapter registry keys); power status; pinned llama.cpp b11476 fetch scripts for Windows (CUDA 12.4 or Vulkan) and Linux (Vulkan or CPU) with hashes checked against the release; Tauri configs for NSIS, .deb and AppImage; a CI workflow for all three systems.
- Checked from the Mac: `harness-core` and `harness-cli` type-check with no warnings for `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu`; the GPU parsers are unit-tested on fixtures; `harness --sim pc-rtx2080ti` picks qwen3.5-9b with an 11.0 GiB budget.
- **Untested on real hardware**: nothing has run on Windows or Linux, the Windows and Linux test suites have never run, the CI has never run (the repo has no remote), `scripts/fetch-llama-server.ps1` has never been executed, and the app crate cannot be checked for Windows from the Mac (it needs `llvm-rc`). The RTX 2080 Ti acceptance run is written up in `docs/WINDOWS.md` and still to do.

## Quick start (macOS on Apple Silicon)

Prerequisites:

- macOS 13.3 or later (26 or later for the Apple router), Xcode Command Line Tools (`xcode-select --install`).
- Rust through rustup (edition 2024, stable toolchain). With Homebrew: `brew install rustup`, then `rustup default stable`. Homebrew's rustup is keg-only, so put it on the PATH: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`.
- Node.js and npm (Node 22.18 or later for `npm test`).
- The engine: run `scripts/fetch-llama-server.sh` once from the repo root. It downloads the pinned official llama.cpp build b11476, checks its sha256, stages `llama-server` and its dylibs as the app's sidecar in `app/src-tauri/binaries/`, and builds the Apple router helper. Every build of the app crate needs it, including `cargo test --workspace`.

Build and use the CLI (the app crate embeds the built UI from `app/dist`, so build the UI once before the first `cargo build --workspace` or `cargo test --workspace`):

```sh
scripts/fetch-llama-server.sh
(cd app && npm install && npm run build)
cargo build --workspace                  # also copies the sidecar to target/debug/llama-server
target/debug/harness scan                # this machine's hardware
target/debug/harness status              # installed models and this machine's default
target/debug/harness pull --default      # download the default model
target/debug/harness run "Explain what a mutex is in two sentences."
target/debug/harness chat
```

The CLI finds llama-server through `LAH_LLAMA_SERVER`, then next to its own executable (`target/debug/llama-server`), then `PATH` (`brew install llama.cpp` also works).

Run the app:

```sh
cd app
npm install
npm run tauri dev                        # debug build with the Vite dev server
npm run tauri build -- --bundles app     # local bundle, ad-hoc signed (this Mac only)
```

A signed and notarized release is `scripts/release-mac.sh` with Apple credentials (`docs/RELEASING.md`). `npm run dev` alone serves the UI in a browser against a built-in mock backend.

### Where models and data live

One data folder, shared by the CLI and the app:

- macOS: `~/Library/Application Support/com.localaiharness.app`
- Windows: `%LOCALAPPDATA%\com.localaiharness.app`
- Linux: `~/.local/share/com.localaiharness.app`

Inside it: `models/<model-id>/<file>.gguf` (downloads, with `.part` files while resuming), `catalog.json` (cached hosted catalog; a copy is built into the binary as the offline fallback), `feedback.json` (thumbs, retries and measured speeds, never sent anywhere), `settings.json` and `conversations/` (app only), and `logs/` (llama-server logs). The store also finds GGUF files already in LM Studio (`~/.lmstudio/models`) and the Hugging Face cache (`~/.cache/huggingface/hub`) and never deletes those. `harness --data-dir <path>` or `LAH_DATA_DIR` (CLI, and debug or `--features e2e` app builds) use another folder.

## CLI commands

Global options: `--sim <profile>` (simulate `mac-8gb` ... `mac-128gb`, `pc-rtx2080ti`, `pc-rtx4090`, `pc-cpu-16gb`), `--data-dir <path>`, `--json`.

| Command | What it does |
| --- | --- |
| `harness scan` | This machine's hardware (or the simulated profile) |
| `harness status` | Installed models, the default model for this machine and whether setup is needed |
| `harness models [--all]` | Catalog models with size, fit, max context, speed and license on this machine |
| `harness pick <text> [--file F] [--image F] [--battery] [--thermal fair\|serious\|critical] [--installed-only]` | What the picker would choose, with its reasons, without running anything |
| `harness matrix` | Picks for every simulated profile and the six task kinds |
| `harness run <text> [--file F] [--image F] [--root DIR] [--solo] [--yes]` | Answer one message (answer on stdout, progress on stderr) |
| `harness chat [--root DIR] [--yes]` | Chat in the terminal; every message is picked on its own |
| `harness pull [model-id] [--default] [--mmproj]` | Download a catalog model, or this machine's default |
| `harness bench [model-id]` | Measure a model's speed on this machine |
| `harness feedback <model> <task> <up\|down\|retry>` | Record a thumbs up, thumbs down or retry for a model on a task kind |
| `harness catalog-refresh` | Fetch the latest model catalog |
| `harness team <task> [--root DIR] [--yes]` | Run a task with a lead and helper agents, printing every agent event |
| `harness eval [--router none\|loaded\|apple\|arch] [--split dev\|test\|all] [--threshold T] [--errors]` | Score the picker's sorting on the labeled request set (`docs/EVAL.md`) |

`harness <command> --help` lists every option.

## Testing

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo test --workspace                                         # all Rust tests
cargo test -p harness-core --test phase1_acceptance -- --nocapture   # phase 1 rules and the pick table
(cd app && npm test)                                           # UI tests (Node test runner, fake DOM)
(cd app && npm run build)                                      # type-check and build the UI
```

Live tests (engine, harness, orchestrator and CLI smoke tests) need llama-server and the dev model `qwen3.5-2b` in the data folder (or `LAH_DEV_MODEL`); without them they print a note and return early. Two network tests are ignored by default (a real Hugging Face download and resume, and a public web fetch): run them with `cargo test --workspace -- --ignored`.

Last full run, 2026-10-12, on the 16 GB M1 Pro with llama-server and qwen3.5-2b present, so the live tests ran: **`cargo test --workspace`: 358 passed, 0 failed, 2 ignored** (harness-core 327, harness-cli 5, app 26). **`npm test`: 4 passed.**

## Repo layout

```
crates/harness-core/    library: hardware scanner, catalog, memory math, picker, agents, engine,
                        store, feedback, eval, and the Harness facade the CLI and app drive
crates/harness-cli/     the `harness` terminal tool
app/src-tauri/          Tauri 2 backend (Rust): commands, events, permission gate, files, router status
app/src/                web UI (TypeScript, no framework): setup, chat, sidebar, settings, Markdown
app/tests/              UI tests (node --test with a fake DOM)
catalog/                curated.json (hand-entered metadata) and catalog.json (built, also embedded)
helpers/apple-router/   Swift helper for Apple's on-device router (lah-apple-router)
scripts/                sidecar fetch (macOS, Windows, Linux), Apple router build, catalog builder, macOS release
docs/                   architecture, app contract, eval, releasing, Windows and Linux, screenshots
.github/workflows/      CI for macOS, Windows and Linux (written, not yet run)
```

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): parts and modules, request flow, memory rules, picker scoring, team planning, safety model, measured facts.
- [docs/APP_CONTRACT.md](docs/APP_CONTRACT.md): the commands and events between the UI and the Tauri backend, E2E flow and testing aids.
- [docs/EVAL.md](docs/EVAL.md): the phase 4 picker eval, every number and the default-router decision.
- [docs/RELEASING.md](docs/RELEASING.md): bundling the engine, signing, notarization and updates on macOS.
- [docs/WINDOWS.md](docs/WINDOWS.md): Windows and Linux support, the RTX 2080 Ti acceptance steps and known gaps.

## License

The workspace's own code is MIT (declared in `Cargo.toml`). Models keep their own licenses, which the app shows before every download.
