# Local AI Harness: architecture

Source plan: the "Local AI Harness, Technical Plan" markdown file on the Desktop. A Mac app that runs AI locally and decides, per request, which model to use and whether to bring in helper agents, from the machine's hardware and the task.

## Layout

```
crates/harness-core   library: parts A-E below, plus store and feedback
crates/harness-cli    `harness` test tool (phase 1)
app/                  Tauri v2 app (phase 2+): src-tauri (Rust) + web UI (TypeScript)
catalog/catalog.json  model catalog (hosted data file; embedded copy is the offline fallback)
helpers/apple-router  Swift helper for the Apple on-device router (bundled as Contents/MacOS/lah-apple-router)
scripts/              catalog builder, sidecar fetch, Apple router build, release scripts
```

| Part | Module | Job |
| --- | --- | --- |
| A Hardware scanner | `hardware` | chip, RAM, AI budget (Metal `recommendedMaxWorkingSetSize`), free disk, power, thermal; `simulate()` profiles |
| B Model catalog | `catalog`, `memory` | sizes per quant, KV cost, strengths, license, quality; fit and context math |
| C Task picker | `picker` | rules, optional router model (`router` loaded model, `arch_router`, `apple`), score and pick; feedback adjusts scores |
| D Agent manager | `agents` | solo vs team, helper count, orchestrator, tools, permission gate, MCP |
| E Engine | `engine` | llama-server child process per role; OpenAI-compatible client with schema-forced JSON |
| | `store` | find installed GGUFs, resumable downloads with disk check |
| | `feedback` | on-device thumbs/retry tallies and measured speeds |
| | `eval` | scores rules and routers on the labeled request set (`harness eval`, results in `docs/EVAL.md`) |

Windows and Linux (phase 5, built but not yet run on real hardware): `hardware` reads NVIDIA cards from nvidia-smi, AMD from rocm-smi or sysfs (Linux) and AMD and Intel from the display-adapter registry keys (Windows); power from sysfs or `GetSystemPowerStatus`. The app bundles llama.cpp's CUDA or Vulkan build on Windows and its Vulkan or CPU build on Linux. See `docs/WINDOWS.md`.

## Facts measured on the dev machine (16 GB M1 Pro, macOS 26.5)

- Metal `recommendedMaxWorkingSetSize` = 12,713,115,648 bytes (74% of 17,179,869,184).
- llama-server 0.6.0 (Homebrew, build 11429). `-c` is total context; per slot = c / np unless `--kv-unified`. `chat_template_kwargs: {"enable_thinking": false}` turns Qwen 3.5 thinking off. `response_format: {"type":"json_schema", ...}` forces valid JSON.
- Qwen 3.5 2B Q4_K_M: ~50 tok/s decode, ~70 tok/s prompt on short inputs.
- Ollama's qwen3.5:9b blob does NOT load in llama.cpp (`rope.dimension_sections has wrong array length`). Do not reuse Ollama blobs.
- Dev model on disk: `~/Library/Application Support/com.localaiharness.app/models/qwen3.5-2b/Qwen3.5-2B-Q4_K_M.gguf` (unsloth/Qwen3.5-2B-GGUF, 1,280,835,840 bytes).

## Memory rules (`memory.rs`, already implemented and tested)

- Budget = `ai_budget_bytes`. Never raise Apple's limit.
- Weights under 60% of RAM: comfortable; 60-70%: tight; over 70%: no fit.
- KV per sequence = `bytes_per_token*ctx + swa_bytes_per_token*pad256(min(ctx, swa_window + 512)) + state_bytes_per_seq`, with `ctx` padded to 256 (llama.cpp b11429: `GGML_PAD(min(size_base, n_swa + n_ubatch), 256)` SWA cells, default `n_ubatch` 512).
- Helpers share one loaded model; each adds its own KV. Every extra model is a full copy.
- Busy machine: a tight or split candidate that needs more than `available_memory_bytes` plus 25% of RAM has its fit factor scaled by (available + slack) / need, at least 0.5. Comfortable candidates are never marked down. Callers that already run an engine add its memory back to `available_memory_bytes` before picking.
- Quant: models compete on `files[0]` (Q4_K_M). Plugged in and cool, the winner moves to `Q8_0` when Q8_0 is comfortable at the same context, has no busy shortfall, and its speed still meets the task target; never for splittable (team) requests. The picker sees installed model ids, not files: when the chosen file is not on disk but another file of the same model is (and fits), `decide` switches the pick to that installed file with a reason, since that copy is what runs (downloads never fetch a second file of an installed model).
- Orchestrator budgets follow the slot context (`TeamPlan` contexts, or `run_solo_agent_with_context`): about 3 characters per token, output capped to what the prompt leaves, helper reports cut so all of them fit the merge with its answer budget (at most half the context).

## Model ids (catalog contract)

Plan tier defaults must exist with these ids when the model exists on Hugging Face as GGUF:
`gemma-4-e2b`, `qwen3.5-2b`, `qwen3.5-4b`, `qwen3.5-9b`, `qwen3-14b`, `qwen3.6-27b`, `qwen3.6-35b-a3b`, `arch-router-1.5b` (router role, license flagged).

## Phase 1 acceptance ("picks sensibly for 8, 16 and 32 GB Macs")

With the real catalog and simulated profiles (plugged in, nominal thermal, download allowed, curated only):

1. Every pick fits (`memory` verdict not NoFit) and context >= `MIN_CONTEXT`.
2. `mac-8gb` chat picks a model of at most ~4B params (gemma-4-e2b or qwen3.5-4b class). Never qwen3.5-9b.
3. `mac-16gb` chat picks `qwen3.5-9b`.
4. `mac-24gb` code picks `qwen3.6-27b` (tight) or the best coding model that fits; chat picks a safe (comfortable) model.
5. `mac-32gb` chat picks `qwen3.6-35b-a3b`; code picks `qwen3.6-27b`.
6. Image attached: a model with a vision projector, on every tier.
7. More memory never gives a lower-quality pick for the same task.
8. On battery or thermal Fair+, the pick is never larger than plugged-in/nominal.
9. Research task: `mac-16gb` runs helpers one at a time; `mac-64gb` runs >= 3 at once.

## Conventions

- Never use em dashes anywhere: code, comments, docs, commit messages, UI text. Use commas, colons, parentheses or hyphens.
- Rust 2024, `cargo` at `/opt/homebrew/opt/rustup/bin` (prepend to PATH).
- Keep the contract signatures in `crates/harness-core/src` stable. Additive changes only, and report them.
- Errors: `anyhow` at boundaries, `thiserror` for typed errors already declared.
- Tests that need llama-server or the dev model skip (return early with a printed note) when either is missing.
- UI tests: `npm test` in `app/` runs `app/tests/*.test.mjs` with `node --test` on the TypeScript sources (a fake DOM, no browser). Model text reaching the Markdown renderer is untrusted: it must stay text, link only http(s), and render in linear time.
