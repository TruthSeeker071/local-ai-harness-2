# Local AI Harness 2

Local AI Harness 2 is a Mac app that runs AI models on your own computer and lets you look inside them and change how they work, with no technical background needed. Like version 1, it picks the right local model for every message by itself. Version 2 adds an **X-ray** for every answer (which model answered and why, the exact text it was given, how sure it was of each word, and a brain scan of its layers) and **Controls** to change all of it: your priorities, rules, assistants, memory notes, writing dials and "brain dials" that steer the model from the inside. Every change is previewed, listed in plain words and can be undone. Everything runs on this Mac. A terminal tool, `harness2`, drives the same core.

New to it? Read the plain-language guide: [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

Version 1 ([local-ai-harness](../../local-ai-harness), at `/Users/igorkallash/Desktop/local-ai-harness`) built the engine: hardware scanning, the automatic model picker, a bundled llama.cpp `llama-server`, helper agent teams with file and web tools that ask before risky actions, and the one-click first launch. Version 2 keeps all of that, has its own app identity (`com.localaiharness.v2`, "Local AI Harness 2") and its own data folder, and never modifies version 1.

## What you can see: the X-ray

Press **X-ray** under any answer. It has five layers, each starting with one plain sentence:

1. **How it decided:** which model answered, why it won, every model it compared and why the others lost, how memory was budgeted, and whether helpers were used. Nine steps, from reading your message to the answer.
2. **What it was told:** the exact text the model received, split into labeled parts (app instructions, the assistant, memory notes, examples, earlier messages, files, your message), each with its size in word pieces, and how full the model's working memory was.
3. **Its notes:** the notes the model wrote before answering, when thinking was on. These are text it wrote, not a recording of how it works.
4. **Word by word:** how sure the model was of every word, and the words it almost wrote. Pick another word and the answer is rewritten from there, next to the original.
5. **Brain scan (experimental):** for one word, how much each layer changed the model's internal numbers, and what word it would have written had it stopped at that layer. It measures numbers, not thoughts or feelings.

## What you can change: the Controls

| Area | What you change |
| --- | --- |
| What matters to you | How much the picker cares about quality, speed, battery life and room for other apps, with a live preview of which model would answer sample messages |
| Your rules | "When my message mentions X, treat it as Y", with a tester |
| Models | Pin a model per kind of task, block models |
| How it writes | Creativity, focus, variety, repetition, answer length, think first, fixed seed; a choice wheel shows how they reshape the real next-word chances |
| Assistants | Named personalities with instructions, tone, memory notes, teach-by-example pairs, answer format and an optional model |
| Memory notes | Facts the AI should always know about you, each on or off |
| Brain dials | Build a direction from examples ("more like these, less like those") and push the model's insides toward it, at a strength you choose |
| Safety and tools | Per tool: ask, allow or never; "ask before going online after reading your files" is on by default |
| Teams | When to use helper agents and how many |

Two labs sit next to them: **Compare** (the same message with two setups, side by side, each with its X-ray) and the brain dial test bench. **History** lists every change in plain words with Undo, resets any section or everything, and exports and imports settings files (shown and checked before anything is applied).

## Models: download, or bring your own

- **Download from the list.** App settings, Controls > Models and the "Get it" buttons in the X-ray and the Controls preview all list the curated models with size, license and whether they fit this Mac. A model that is not downloaded has a **Download** button; downloads can be paused and resumed, and the disk space is checked first.
- **Add a model file you already have** (a `.gguf` file): "Add your own model", then "Choose a file...". The app reads the file's header and shows what it is, how much memory it needs and whether it fits, before adding it. The file stays where it is; removing it from the list never deletes it.
- **Add from a Hugging Face link** (a `.gguf` file link): the app looks up the size and license first, and downloads only after you tick that you trust the source. Only huggingface.co links are accepted.
- Every added model can be tested (it loads and writes one sentence, and the speed is measured), renamed, given quality scores, and then picked by the automatic picker or pinned in Controls like a built-in one. The CLI has the same commands: `harness2 add-model`, `test-model`, `remove-model`.

## Windows and Linux

GitHub Actions (`.github/workflows/ci.yml`) builds and tests the Windows and Linux versions on every push. The Windows job first passed from start to finish on 2026-12-04, on a GitHub Windows machine with no graphics card: the Rust tests (445 passed), the UI tests, a smoke test that loads a small real model (add it, test it, answer a question, X-ray, brain scan, build a brain dial), the installer build, a silent install, and a start of the installed app that checks its window and saves a picture of the screen. The Linux job passed its Rust tests, the `.deb` build and the same smoke test. **Still not checked by anyone:** a person using the installed app on a real PC, anything on a graphics card, and an answer given from inside the Windows app window. The installer is unsigned. See `docs/WINDOWS.md`.

## Status against the acceptance items

From `docs/V2_DESIGN.md`. Measured on the development Mac (16 GB M1 Pro) with Qwen 3.5 2B unless noted.

| # | Done when | Status | Evidence | Gaps |
| --- | --- | --- | --- | --- |
| 1 | From the X-ray alone: which model, why, what else was considered, the exact text, how sure of the first word | Met | `harness2 xray` on the 2B (`docs/screenshots-v2/xray/cli-xray-france-2b.txt`): 9 steps, a 12-model scoreboard with reasons, labeled prompt parts with token counts, first word "The" at 98%. Real app run of the built bundle: trace with all 9 steps and word confidences (`docs/screenshots-v2/app/`) | None known |
| 2 | Changing priorities previews different picks before saving, and the next message follows them | Met, with a fake engine | Test `saved_priorities_change_the_next_message_like_the_preview_said` (real picker and answer path, two installed models) | Not shown live: it needs two installed models that the priorities choose between |
| 3 | A user-made assistant (instructions, memory, 2 examples) visibly changes answers, and its parts appear labeled | Met, live | Test `live_respond_xray_with_an_assistant`: without it "The capital of France is **Paris**."; with a pirate assistant "Ahoy! Paris, matey." and "Ahoy, Sam! Your name is Sam."; all parts labeled with token counts | None known |
| 4 | Word by word: real alternatives with probabilities; choosing one rewrites the answer from there | Met, live | Tests `live_chat_reports_word_by_word_confidence`, `live_branch_and_tokenize` (a rewrite from "My favorite fruit is the" gave "...the apple because it is sweet, crunchy, and healthy."), UI tests for the choices and rewrite | None known: the real-app click-through picks a word, chooses another and rewrites (`docs/screenshots-v2/real-app/06-xray-rewrite.png`) |
| 5 | Brain scan on the 2B: " Paris" emerges in later layers, with an honest explainer | Met, live | Test `live_scan_finds_paris_in_later_layers`; `docs/brain-evidence/README.md`: Paris first appears among the top guesses at layer 20 of 24 (the top guess there, 0.83, once the answer has reached "is"), and the last layer matches llama-server within 0.002. The scan of an answer reads the exact text the model read for it | Experimental; only the 2B and 9B were tried |
| 6 | A brain dial changes tone at + and the opposite at -, side by side, without changing instructions | Met, live | Test `live_dial_changes_answers_through_respond`: -1.5 "heavy with the weight of unfinished work...", +1.5 "fresh, energetic start!"; strength sweep in `docs/brain-evidence/README.md` (1 to 2 works, 3 is heavy, 4 breaks the text) | None known: the click-through built a Cheerful dial on the 2B and its test bench gave three different answers (`09-dial-test-bench.png`); Compare ran live too (`10-compare.png`) |
| 7 | "Ask before web fetch after reading files" is on by default and enforced | Met | Default on (`controls.rs`), enforced in `ToolRegistry::call_checked`, now across the whole chat (files read or attached in earlier messages count). Tests in `controls_tools.rs` and `harness_v2_fake.rs` | It covers web tools only: a non-web tool you set to "Allow" runs without asking, and the switch's text says so |
| 8 | Every change appears in history in plain words and can be undone; reset and export/import work | Met | `controls_changes.rs` tests (plain-words log, undo, reset by section, Reset everything as one change, export and import round trip), the 1 MB import cap, UI tests | Export and import use the Mac's own file dialogs, which were not clicked in the real app window |
| 9 | Version 1 still builds and runs unchanged; version 2 never writes to version 1's data folder | Met | Version 1's repo is unchanged (HEAD `e6b4103`); it built and ran `harness scan` in the integration check. Version 2 downloads into and removes from its own folder only (tests `version_1_folder_is_read_but_never_removed`, `remove_model_never_deletes_version_1s_copy`). Version 1's data folder had the same files, sizes and dates before and after the final test runs | None known |

Other honest gaps:

- **Not signed or notarized.** The bundle is ad-hoc signed and opens only on the Mac that built it. A public release needs an Apple Developer account (`docs/RELEASING.md`).
- **Real app click-through:** `scripts/live-app-check.sh` drives the real app window with the 2B (chat, all five X-ray tabs, a word rewrite, the brain scan, a dial build and test bench, Compare, a Controls change undone in History, an assistant with a memory note, adding, testing and removing your own model, a Download button). The run on 2026-12-04 passed all 14 checks (`docs/screenshots-v2/real-app/live-app-check.json` and 16 window pictures). It found one real bug, now fixed: a model file picked through a linked folder could not be added. Export and import with the Mac's own file windows are still not clicked.
- Brain scans and dial builds always take the engines alone, so a message sent during one waits with a plain progress line.
- Memory notes are never dropped from the prompt; the limits (50 notes of 400 characters) keep them small.
- Windows and Linux: built, installed and started by GitHub Actions (see "Windows and Linux"); not yet used by a person on real hardware, and never run on a graphics card.

## Quick start (macOS on Apple Silicon)

Prerequisites:

- macOS 13.3 or later, Xcode Command Line Tools (`xcode-select --install`; they also provide the `clang++` that builds the brain tool).
- Rust through rustup (stable). With Homebrew: `brew install rustup`, `rustup default stable`, and `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` (Homebrew's rustup is keg-only).
- Node.js and npm (Node 22.18 or later for `npm test`).

Once, from the repo root:

```sh
scripts/fetch-llama-server.sh   # pinned llama.cpp b11476 (sha256 checked), its dylibs,
                                # the brain tool lah-brain and the Apple router helper
(cd app && npm install && npm run build)
cargo build --workspace         # also copies the sidecars to target/debug/
```

Every build of the app crate needs the staged sidecars, including `cargo test --workspace`. The script does nothing when they are already current (`--force` redoes it).

Terminal tool:

```sh
target/debug/harness2 scan                       # this Mac's hardware
target/debug/harness2 status                     # installed models and this Mac's default
target/debug/harness2 xray "What is the capital of France?"   # answer plus its X-ray
target/debug/harness2 run "Explain what a mutex is in two sentences."
target/debug/harness2 chat
```

`harness2 --help` lists every command (`pick`, `matrix`, `models`, `pull`, `bench`, `team`, `eval` and more, as in version 1). `--sim mac-16gb` simulates other hardware and `--data-dir <path>` uses another data folder.

App:

```sh
cd app
npm run tauri dev               # debug build with the Vite dev server
npm run dev                     # the UI alone in a browser, on a built-in mock backend
APPLE_SIGNING_IDENTITY="-" npm run tauri build -- --bundles app \
  --config '{"bundle":{"macOS":{"hardenedRuntime":false}}}'   # local bundle, ad-hoc signed
```

The bundle lands in `target/release/bundle/macos/Local AI Harness 2.app`, with `llama-server`, `lah-brain` and `lah-apple-router` in `Contents/MacOS` and the llama.cpp dylibs in `Contents/Frameworks`. Ad-hoc signatures carry no Team ID, so a local bundle turns the hardened runtime off (see `docs/RELEASING.md`). The build checked on 2026-12-04 is kept in `dist/Local AI Harness 2.app` (git-ignored, 51 MB); it opens only on the Mac that built it. `scripts/release-mac.sh` makes the same local build, or a signed and notarized one with Apple credentials.

## How it shares version 1's models

Model files are several GB each and identical between the versions, so version 2 reads them from version 1's folder (`~/Library/Application Support/com.localaiharness.app/models`) when it exists, but never writes there:

- Version 2's data lives in `~/Library/Application Support/com.localaiharness.v2`: `controls.json` (every control and its change history), `dials/` (brain dials; deleted ones wait 30 days in `dials/.trash` so Undo works), `models/` (models version 2 downloads), `conversations/`, `logs/`, `feedback.json`, `settings.json`.
- Downloads go to version 2's own `models/`. Remove deletes only version 2's own copy; a model that only version 1 has is marked as version 1's and cannot be removed from version 2.
- With `LAH_DATA_DIR` or `--data-dir` (tests and smoke runs), version 1's folder is not used at all.
- Like version 1, it also finds models already in LM Studio (`~/.lmstudio/models`) and the Hugging Face cache, and never deletes those.

## Repo layout

```
crates/harness-core/    library: hardware, catalog, memory math, picker, agents, engine, store,
                        and the version 2 parts: trace.rs (X-ray), controls.rs (all controls,
                        change log, undo, reset, export, import), prompt.rs (labeled prompt
                        parts), xray.rs (the brain tool wrapper), harness/v2_*.rs (facade)
crates/harness-cli/     the harness2 terminal tool (xray.rs prints the X-ray)
native/lah-brain/       C++ brain tool on libllama: brain scan (logit lens) and brain dial builds
app/src-tauri/          Tauri 2 backend: commands (commands_v2.rs for version 2), events, permissions
app/src/ui/             web UI (TypeScript, no framework): chat, xray/, controls/, assistants/,
                        brain/, compare/, history/, settings
app/tests/              UI tests (node --test with a fake DOM)
helpers/apple-router/   Swift helper for Apple's on-device router
catalog/                curated.json and the built catalog.json (also embedded)
scripts/                sidecar fetch and builds (llama-server, lah-brain, Apple router), macOS release
docs/                   design, user guide, architecture, app contract, evidence, screenshots
```

## Testing

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
LAH_LLAMA_SERVER="$PWD/target/debug/llama-server" cargo test --workspace   # all Rust tests, live ones included
(cd app && npm test)                                                       # UI tests
(cd app && npm run build)                                                  # type-check and build the UI
scripts/ci-smoke.sh "<path to a .gguf>"                                    # CLI smoke test on a real model
scripts/live-app-check.sh                                                  # click through the real app (screen unlocked)
```

Live tests (engine, X-ray, brain scan, brain dials, harness, orchestrator, CLI) need `qwen3.5-2b` (version 1's models folder, or `LAH_DEV_MODEL=<path to the .gguf>`) and the bundled llama-server; without the model they print a note and return early. Use the bundled llama-server (build 11476): Homebrew's older build makes one CLI live test time out. Three tests are ignored on purpose (a public web fetch, a real Hugging Face download, a speed measurement): `cargo test --workspace -- --ignored` runs them.

Last full run: 2026-12-04, on the 16 GB M1 Pro with the bundled llama-server and qwen3.5-2b present, so every live test ran: **`cargo test --workspace`: 514 passed, 0 failed, 3 ignored.** **`npm test`: 37 passed, 0 failed.** `npm run build` passes. **`scripts/ci-smoke.sh` on the 2B: all 8 steps passed** (scan, add-model, models, test-model, run, X-ray with 9 steps, brain scan, brain dial). **`scripts/live-app-check.sh`: 14 of 14 checks passed** in the real app window (`docs/screenshots-v2/real-app/`). `cargo check` of harness-core and harness-cli for `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu` is clean. The ad-hoc app bundle passed `codesign --verify --deep --strict` and is kept in `dist/`. One live test is flaky: once in three full runs, the 2B with thinking on wrote 16,000 word pieces of notes for "What is 2+2?" and no answer (the app has no cap on thinking length); it passed when run again.

## Documentation

- [docs/USER_GUIDE.md](docs/USER_GUIDE.md): plain-language guide to every screen, the X-ray, brain scans and dials, undo and privacy.
- [docs/V2_DESIGN.md](docs/V2_DESIGN.md): version 2's design, principles and acceptance items.
- [docs/brain-evidence/README.md](docs/brain-evidence/README.md): real brain scan and brain dial runs on the 2B, with the strength sweep.
- [docs/APP_CONTRACT.md](docs/APP_CONTRACT.md): commands and events between the UI and the backend, the E2E flow and testing aids.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): parts and modules, request flow, memory rules, picker scoring, safety model.
- [docs/RELEASING.md](docs/RELEASING.md): bundling the engine, signing, notarization and updates on macOS.
- [docs/EVAL.md](docs/EVAL.md) and [docs/WINDOWS.md](docs/WINDOWS.md): version 1's picker eval and Windows and Linux notes.
- `docs/notes/` and the `NOTES-v2-*.md` files: work notes from building and reviewing version 2.

## License

The workspace's own code is MIT (declared in `Cargo.toml`). Models keep their own licenses, which the app shows before every download.
