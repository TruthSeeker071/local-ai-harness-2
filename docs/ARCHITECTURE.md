# Local AI Harness: architecture

Source plan: the "Local AI Harness, Technical Plan" markdown file on the Desktop. A desktop app (Mac first) that runs AI locally and decides, per request, which model to use and whether to bring in helper agents, from the machine's hardware and the task. This file describes the code as built; `README.md` has the status of each plan phase.

## Layout

```
crates/harness-core   library: parts A-E below, plus store, feedback, eval and the Harness facade
crates/harness-cli    `harness` terminal tool (phase 1, kept as the test and eval tool)
app/src-tauri         Tauri 2 backend (Rust): the app contract commands over the Harness facade
app/src               web UI (TypeScript, no framework); app/tests has its unit tests
catalog/              curated.json (hand-entered metadata) -> scripts/build-catalog.mjs -> catalog.json
                      (hosted data file; the embedded copy is the offline fallback)
helpers/apple-router  Swift helper for the Apple on-device router (bundled as Contents/MacOS/lah-apple-router)
scripts/              sidecar fetch (macOS, Windows, Linux), Apple router build, catalog builder, release
.github/workflows     CI for macOS, Windows and Linux (written; not yet run, the repo has no remote)
```

## Parts and modules

### harness-core

| Part | Module | Job |
| --- | --- | --- |
| A Hardware scanner | `hardware` (`macos`, `gpu_parse`, `profiles`) | chip, RAM, AI budget (Metal `recommendedMaxWorkingSetSize` on Apple Silicon; VRAM of the largest card, else half of RAM, on PCs), free disk, power, thermal; `simulate()` profiles (`mac-8gb` to `mac-128gb`, `pc-rtx2080ti`, `pc-rtx4090`, `pc-cpu-16gb`) |
| B Model catalog | `catalog`, `memory` | sizes and sha256 per quant, KV cost, strengths, roles, license, quality scores; fit and context math |
| C Task picker | `picker` (`rules`, `router`, `apple`, `arch_router`, `score`) | rules, optional router model (loaded model, Arch-Router, Apple), score and pick; feedback adjusts scores |
| D Agent manager | `agents` (`mod`, `orchestrator`, `tools`, `permission`, `mcp`) | solo vs team, helper count, lead/helpers/merge, built-in tools, permission gate, MCP stdio client |
| E Engine | `engine` (`mod`, `client`) | one llama-server child process per role (`Main`, `Helper`, `Router`), watchdog, OpenAI-compatible client with streaming and schema-forced JSON |
| | `store` | find installed GGUFs (own folder, LM Studio, Hugging Face cache), resumable downloads with disk check and size/sha256 verification |
| | `feedback` | on-device thumbs/retry tallies and measured speeds (`feedback.json`) |
| | `eval` | scores rules and routers on the labeled request set (`harness eval`, results in `docs/EVAL.md`) |
| | `harness` | the facade: `open`, `status`, `decide`, `setup_default`, `download`, `respond`, `run_speed_test`, `record_feedback`, `shutdown` |
| | `paths`, `task` | data folder layout; the six `TaskKind`s |

Windows and Linux (phase 5, built but not yet run on real hardware): `hardware` reads NVIDIA cards from nvidia-smi, AMD from rocm-smi or sysfs (Linux) and AMD and Intel from the display-adapter registry keys (Windows); power from sysfs or `GetSystemPowerStatus`. The app bundles llama.cpp's CUDA or Vulkan build on Windows and its Vulkan or CPU build on Linux. See `docs/WINDOWS.md`.

### App backend (`app/src-tauri/src`)

| File | Job |
| --- | --- |
| `main.rs` | builds the Tauri app, opens the Harness in the background, removes the testing `LAH_*` variables in release builds, shuts every engine down on exit |
| `commands.rs` | one command per entry of `docs/APP_CONTRACT.md`; long work runs in the background and reports on its stream |
| `state.rs` | the Harness behind a `tokio::RwLock` (settings swap in a re-opened one), settings, running streams |
| `events.rs` | the `harness://event` payload `{stream_id, event}` |
| `gate.rs` | permission questions: app-wide single-use ids, 10 minute timeout, `allow_session` |
| `files.rs` | conversations (opaque JSON, atomic writes), attachments (only picked or dropped paths, once each) |
| `router_status.rs` | Apple helper `--check` and Arch-Router install state for Settings |
| `snapshot.rs` | E2E aid: PNG of the window via `WKWebView takeSnapshot` |

### UI (`app/src`)

`backend/` has one interface with two implementations: `tauri.ts` (IPC) and `mock.ts` (a realistic simulation for working in a plain browser). `ui/` has the shell (`app.ts`), first-run setup (`setup.ts`), chat (`chat/`: composer, controller, message, view, the "why this model" popover), sidebar with the machine card, settings drawer, permission modal, and a Markdown renderer that builds DOM nodes directly (model text never becomes HTML).

## Request flow

Per message (`Harness::respond`, the same path for the CLI and the app):

1. **Hardware.** Scan (or simulate). Memory held by this harness's own engines is added back to `available_memory_bytes`, since those engines can be replaced.
2. **Classify.** `picker::rules` reads the text and attachments: image -> vision; code signals (fenced code, code punctuation density, exception names, programming phrases, code files) -> code; input over 24,000 tokens -> long document; a compare or research ask over three or more options or attachments -> research (splittable); math and planning -> reasoning; otherwise chat. Each result has a confidence. When a router is configured (`RouterChoice`, default `Off`) and the confidence is below the threshold (default 0.6), the router decides; any router error, timeout or "unavailable" keeps the rules result.
3. **Pick** (`picker::score`) among installed models (the app and `harness run` ask before downloading). When nothing installed can do the task, the stream emits `NeedsDownload` with the suggested model, its size and license, and stops: the user decides.
4. **Adjust the pick.** If another model is already loaded and scores at least 92% of the best (`KEEP_LOADED_SHARE`), keep it and skip a reload. If the picked file is not on disk but another quant of the same model is and fits, switch to that file, since it is what runs.
5. **Plan** solo or team (`agents::plan_team`, below). Agents can be turned off in Settings.
6. **Engine.** Ensure the files (the vision projector is fetched with the model when an image needs it), then ensure the engine for each role: reuse the running one when it already serves the request (same files, at least the context per slot and the slots needed), otherwise restart it. llama-server binds 127.0.0.1 on a free port with a random API key, no web UI, `--cache-ram 0`, `--reasoning-format deepseek`, `-c` = context per slot x slots.
7. **Answer.** Solo chat streams deltas (thinking on only for reasoning tasks on models with a thinking toggle; reasoning text arrives separately). Research runs agents: a team when the plan says so, otherwise one agent with tools. Cancelling stops the stream at once.
8. **Learn.** A solo answer with timings and at least 16 tokens records its measured decode and prompt speed, which replaces the bandwidth estimate for that model and quant. Thumbs up/down and Retry (`record_feedback`) change that model's score for that task kind.

First launch: `Status` carries this machine's default pick (`picker::default_model`, chat at 16k context, ignoring battery and heat so a battery launch does not settle on a smaller download); the setup screen shows it with its license and size, one "Get started" consent runs `setup_default` (download with progress, pause and resume), and the UI then runs `run_speed_test` once in the background.

## Memory rules (`memory.rs`)

- Budget = `ai_budget_bytes`. Never raise Apple's limit.
- Weights under 60% of RAM: comfortable; 60-70%: tight; over 70%: no fit. A model that only fits split between GPU and CPU is `Split`.
- Engine overhead: 600 MB plus 64 MB per slot.
- KV per sequence = `bytes_per_token*ctx + swa_bytes_per_token*pad256(min(ctx, swa_window + 512)) + state_bytes_per_seq`, with `ctx` padded to 256 (llama.cpp b11429: `GGML_PAD(min(size_base, n_swa + n_ubatch), 256)` SWA cells, default `n_ubatch` 512).
- Helpers share one loaded model; each adds its own KV. Every extra model is a full copy.
- Busy machine: a tight or split candidate that needs more than `available_memory_bytes` plus 25% of RAM has its fit factor scaled by (available + slack) / need, at least 0.5. Comfortable candidates are never marked down.
- Quant: models compete on `files[0]` (Q4_K_M). Plugged in and cool, the winner moves to `Q8_0` when Q8_0 is comfortable at the same context, has no busy shortfall, and its speed still meets the task target; never for splittable (team) requests. The picker sees installed model ids, not files: when the chosen file is not on disk but another file of the same model is (and fits), `decide` switches the pick to that installed file with a reason (downloads never fetch a second file of an installed model).
- Orchestrator budgets follow the slot context (`TeamPlan` contexts, or `run_solo_agent_with_context`): about 3 characters per token, output capped to what the prompt leaves, helper reports cut so all of them fit the merge with its answer budget (at most half the context).

## Picker scoring (`picker/score.rs`)

Score = quality x fit x speed x feedback x installed x conditions, best total wins (ties: smaller weights, then id).

| Factor | Rule |
| --- | --- |
| quality | the catalog's score for the task, 0-100 scaled to 0-1 (`ModelEntry::quality_for`: general = MMLU-Pro, coding = LiveCodeBench v6, tool use = BFCL v4, reasoning = GPQA Diamond, vision = MMMU-Pro, long context = LongBench v2, combined per task). 0 means incapable (no vision projector for an image, router-only models). |
| fit | comfortable 1.0; tight 0.95 (code), 0.92 (reasoning, research), 0.85 (chat, vision, long document); split 0.6; no fit is excluded. Context shorter than needed costs (context/needed)^0.5, or ^1.0 for long documents. Times the busy-machine factor. |
| speed | (tok/s / target)^power, capped at 1, at least 0.05. Targets: chat 20 tok/s (0.5), code 8 (0.5, reading speed), vision and long document 12 (0.4), reasoning and research 15 (0.35). Measured speed when there is one, else the bandwidth estimate (halved when split); 0.85 when neither exists. |
| feedback | [0.7, 1.3]: Beta posterior with a prior of 4 good and 4 bad votes, a retry counts as half a thumbs down; exactly 1.0 with no feedback. |
| installed | 1.05 for models already on disk (no download wait). |
| conditions | battery adds 0.25 pressure (0.40 at 20% or less), heat Fair 0.2, Serious 0.5, Critical 0.8, capped at 0.9; factor = 1 - pressure x (active weights / AI budget), clamped to [0.1, 1]. The unconstrained pick is computed first and caps the size: battery and heat never pick a larger model, and at Serious or Critical the pick drops to one at most 75% of its weights when one exists. |

Context per task (before capping to what fits): chat 16k, code 32k, vision 8k, long document input + 4k, reasoning and research 16k; never below 4,096. Every pick carries plain-language reasons and up to 6 alternatives, which the UI shows in "Why this model".

## Team planning (`agents/mod.rs`, `agents/orchestrator.rs`)

- Team only for a research task the classifier marks splittable (independent parts, such as several files or options to compare). Research with dependent steps runs one agent with tools; every other task answers directly.
- Lead context: at least 16k, lowered only when the lead cannot hold it.
- Helpers sharing the lead model: as many slots as fit in memory beside one loaded copy, capped by RAM tier (up to 16 GiB: 1, up to 48 GiB: 3, above: 6), then battery halves them, thermal Fair caps at 2, Serious or Critical forces 1 (helpers take turns).
- 64 GiB and up: a separate Helper-role model (the best tool-use score that fits beside the lead with at least as many helpers) runs on its own engine. On the real catalog, `mac-64gb` plans qwen3.6-27b as lead with 6 qwen3.5-4b helpers at once.
- Run: the lead plans up to 8 subtasks as schema-forced JSON (it sees the shared folder's top listing, wrapped as untrusted data, so subtasks name real files); helpers work in parallel, each in a loop of up to 6 schema-forced steps (call one tool, or answer); reports are wrapped again and cut to fit; the lead merges and streams the answer. When the task asks to save a file, the lead gets one `write_file` step after the merge, through the permission gate.

## Safety model

- **Untrusted data.** File contents, web pages, MCP results, folder listings and helper reports reach a model only inside `<untrusted-data source="...">...</untrusted-data>` with a one-line notice (`tools::wrap_untrusted`). Look-alikes of the closing tag inside the text are escaped, including ones split by invisible format characters or written with full-width or small `<` and slash look-alikes. Tool output is capped (8,000 characters per result, 64 KB per text read).
- **Permission gate.** Every tool has a risk: `ReadOnly` (reads inside shared folders) and `Network` (GET-only `fetch_url`) run without asking; `Risky` (`write_file`, MCP tools without `readOnlyHint: true`) always asks. The CLI asks on the terminal; the app shows a modal (Allow once, Allow for this session, Deny; Escape denies). Ids are app-wide and single-use; cancelling the stream, a late answer or 10 minutes without one all deny. Without a gate, everything risky is denied (`DenyAll`).
- **Path rules.** Agent file tools work only inside the folders the user shared. Paths are resolved with symlinks followed and must stay inside a root; relative paths join the first root, and an absolute path that fails is retried once relative to it. Writes open the target from its root one name at a time without following symlinks, so a folder swapped for a link after the check cannot redirect the write. The app's own data folder (settings, conversations, models) is excluded even when a shared folder contains it, because settings name MCP commands the next harness runs. Search skips hidden entries and `node_modules`, files over 2 MB, and stops after 20 s.
- **SSRF rules.** `fetch_url` allows only http and https. It resolves the host and refuses unless every address is public: loopback, private, link-local, shared (100.64/10), multicast, documentation, broadcast, benchmarking and other reserved ranges are refused, including IPv4 carried inside IPv6 (mapped, compatible, translated, NAT64, 6to4), local-use NAT64 and discard-only IPv6. The connection is pinned to the checked addresses (no DNS rebinding), no proxy is used, redirects are followed by hand (at most 5, each hop checked), and responses are capped at 2 MB and 15 s, HTML turned into text.
- **Engine.** llama-server listens on 127.0.0.1 with a random API key per engine. A watchdog stops it if the harness dies (a `/bin/sh` pipe watcher on macOS and Linux, a kill-on-close job object on Windows); on Unix it runs in its own process group so a terminal Ctrl-C does not kill it mid-turn.
- **App.** Strict CSP (no inline or remote script), no `innerHTML` anywhere, links open only for http(s) through the opener plugin, `read_attachment` reads only paths the user picked or dropped (once each), least-privilege capabilities, and release builds remove the `LAH_*` testing variables at launch. Details in `docs/APP_CONTRACT.md`.
- **Licenses.** Every download shows the model's license first. Arch-Router is never downloaded automatically (its license needs a separate commercial license for commercial use).

## Where the benchmark data disagreed with the plan's tier table

The plan's starter defaults (Part B) were picks from a July 2026 guide. The picker uses one benchmark per quality field for every model plus measured-bandwidth speed estimates, and on that data it differs from the table in three places. `harness matrix` prints the full grid.

| Mac | Plan | Picker on the real catalog | Why |
| --- | --- | --- | --- |
| 8 GB | Gemma 4 E2B or Qwen 3.5 4B | qwen3.5-4b for every task | Agrees. |
| 16 GB | Qwen 3.5 9B | qwen3.5-9b for chat, vision, long document, reasoning, research; **gpt-oss-20b for code** | gpt-oss-20b (11.6 GB) is a tight fit (about 12.7 of the 12.7 GB available to AI at 16k context), but its coding score is 74.6 against 65.6 for the 9B, and a tight fit costs only 5% for code (total 0.709 against 0.656). Other big apps may slow it down, and its reasons say so. |
| 24 GB | Qwen 3 14B (safe), or Qwen 3.6-27B (tight, coding) | **qwen3.5-9b for chat** and every other task except code; qwen3.6-27b (tight) for code | qwen3.5-9b beats qwen3-14b on the general benchmark (82.5 against 77.4) and is faster (about 26 against 17 tok/s estimated on `mac-24gb`, an M4 Pro at 273 GB/s; 17 is below the 20 tok/s chat target). |
| 32-48 GB | Qwen 3.6-35B-A3B; coding Qwen 3.6-27B | qwen3.6-35b-a3b for chat, qwen3.6-27b for code (on `mac-32gb` also qwen3.6-27b for long documents and gemma-4-31b for vision) | Same chat result, different reason: qwen3.6-27b scores slightly higher for chat (86.2 against 85.2), but as a dense 27B it runs about 13 tok/s on `mac-32gb` (M2 Max, 400 GB/s), below the 20 tok/s chat target (speed factor 0.81, total 0.697), while the 3B-active MoE runs about 124 tok/s (total 0.852). |
| 64 GB+ | Lead model plus a small helper model | qwen3.6-35b-a3b for chat, gemma-4-31b for vision, qwen3.6-27b for code, long documents and reasoning; research: 27B lead plus 6 qwen3.5-4b helpers | Agrees. |

## Facts measured on the dev machine (16 GB M1 Pro, macOS 26.5)

- Metal `recommendedMaxWorkingSetSize` = 12,713,115,648 bytes (74% of 17,179,869,184).
- llama.cpp: development used Homebrew llama-server 0.6.0 (build 11429); the app bundles the official macOS arm64 build b11476, pinned by sha256 (`scripts/fetch-llama-server.sh`, `docs/RELEASING.md`). `-c` is total context; per slot = c / np unless `--kv-unified`. `chat_template_kwargs: {"enable_thinking": false}` turns Qwen 3.5 thinking off. `response_format: {"type":"json_schema", ...}` forces valid JSON. llama-server keeps a host-RAM prompt cache of up to 8 GiB by default, which the memory math does not count, so the harness passes `--cache-ram 0`.
- Qwen 3.5 2B Q4_K_M: about 41 to 66 tok/s decode in app and test runs (56.6 tok/s in the 2026-10-12 live test); the engine is ready about 1.2 s after start when the file is cached.
- Qwen 3.5 9B Q4_K_M (5.7 GB): 21 tok/s for the first answer of the fresh-user app run, on battery at 25%. As a router on a busy machine (load average 5 to 28), 2.9 to 3.1 s per call, mostly decoding about 40 tokens at 6 to 11 tok/s (`docs/EVAL.md`).
- Team run with the 2B on a simulated 64 GB Mac: 3 helpers at once, answer in 16.1 s. The same 3-part task with 3 slots took 23.4 s and with 1 slot 24.9 s (orchestrator live test).
- Apple Intelligence is off on this Mac: `lah-apple-router --check` prints `{"available":false,"reason":"Apple Intelligence is turned off in System Settings"}`. The Command Line Tools lack the FoundationModels macro plugin, so the helper writes its `Generable` conformance by hand.
- Ollama's qwen3.5:9b blob does NOT load in llama.cpp (`rope.dimension_sections has wrong array length`). Do not reuse Ollama blobs.
- Models on disk: `~/Library/Application Support/com.localaiharness.app/models/qwen3.5-2b/Qwen3.5-2B-Q4_K_M.gguf` (unsloth/Qwen3.5-2B-GGUF, 1,280,835,840 bytes) and `models/qwen3.5-9b/`.

## Model ids (catalog contract)

Plan tier defaults must exist with these ids when the model exists on Hugging Face as GGUF:
`gemma-4-e2b`, `qwen3.5-2b`, `qwen3.5-4b`, `qwen3.5-9b`, `qwen3-14b`, `qwen3.6-27b`, `qwen3.6-35b-a3b`, `arch-router-1.5b` (router role, license flagged). The catalog also has `llama-3.1-8b`, `gpt-oss-20b`, `gemma-4-26b-a4b`, `gemma-4-31b` and `gpt-oss-120b` (12 curated models plus Arch-Router).

## Phase 1 acceptance ("picks sensibly for 8, 16 and 32 GB Macs")

With the real catalog and simulated profiles (plugged in, nominal thermal, download allowed, curated only), checked by `crates/harness-core/tests/phase1_acceptance.rs`:

1. Every pick fits (`memory` verdict not NoFit) and context >= `MIN_CONTEXT`.
2. `mac-8gb` chat picks a model of at most ~4B params (gemma-4-e2b or qwen3.5-4b class). Never qwen3.5-9b.
3. `mac-16gb` chat picks `qwen3.5-9b`.
4. `mac-24gb` code picks `qwen3.6-27b` (tight) or the best coding model that fits; chat picks a safe (comfortable) model.
5. `mac-32gb` chat picks `qwen3.6-35b-a3b`; code picks `qwen3.6-27b`.
6. Image attached: a model with a vision projector, on every tier.
7. More memory never gives a lower-quality pick for the same task (the `mac-32gb` to `mac-48gb` step is also a chip-speed change, M2 Max 400 GB/s to M4 Pro 273 GB/s, and is reported).
8. On battery or thermal Fair+, the pick is never larger than plugged-in/nominal.
9. Research task: `mac-16gb` runs helpers one at a time; `mac-64gb` runs >= 3 at once.

## Conventions

- Never use em dashes anywhere: code, comments, docs, commit messages, UI text. Use commas, colons, parentheses or hyphens.
- Rust 2024, `cargo` at `/opt/homebrew/opt/rustup/bin` (prepend to PATH).
- Keep the contract signatures in `crates/harness-core/src` stable. Additive changes only, and report them.
- Errors: `anyhow` at boundaries, `thiserror` for typed errors already declared.
- Tests that need llama-server or the dev model skip (return early with a printed note) when either is missing.
- UI tests: `npm test` in `app/` runs `app/tests/*.test.mjs` with `node --test` on the TypeScript sources (a fake DOM, no browser). Model text reaching the Markdown renderer is untrusted: it must stay text, link only http(s), and render in linear time.
