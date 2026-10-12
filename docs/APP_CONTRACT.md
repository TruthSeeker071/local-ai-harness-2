# App contract: UI and Tauri backend

The web UI (`app/src`) talks to the Rust backend (`app/src-tauri`) through Tauri commands and one Tauri event. This file is the contract both sides implement.

## Conventions

- JSON field names are snake_case exactly as serde produces them from the Rust types. Tagged enums use `{"type": "..."}` as in `harness.rs`.
- JS `invoke` uses camelCase argument names (`streamId`, `requestId`, `modelId`); Tauri maps them to the snake_case Rust parameters.
- Commands fail with a plain-language string.
- Stream ids and conversation ids must match `[A-Za-z0-9_-]{1,64}` (the UI uses `crypto.randomUUID()`). Anything else is refused.

### Rust sources of truth

| File | Types |
| --- | --- |
| `crates/harness-core/src/harness.rs` | Status, RespondRequest, Reply, Decision, HarnessEvent, RouterChoice, Turn, FileInput, ImageInput |
| `picker/mod.rs` | Classification, Pick, Candidate, ScoreBreakdown |
| `agents/mod.rs` | TeamPlan |
| `agents/orchestrator.rs` | AgentEvent, SubTask |
| `agents/permission.rs` | PermissionRequest, PermissionDecision |
| `store.rs` | DownloadProgress, InstalledModel |
| `catalog.rs` | License, Capability, Role |
| `hardware/mod.rs` | HardwareSnapshot |
| `feedback.rs` | Signal, SpeedSample |
| `memory.rs` | FitVerdict |
| `task.rs` | TaskKind |

`ImageInput.bytes` is a base64 string. The TypeScript mirrors are in `app/src/backend/types.ts`.

## Commands

| Command | Arguments | Returns |
| --- | --- | --- |
| `get_status` | | `Status` |
| `get_settings` | | `Settings` |
| `save_settings` | `settings: Settings` | `null` |
| `start_setup` | `stream_id: string` | `null` (events follow) |
| `send_message` | `stream_id: string, request: RespondRequest` | `null` (events follow) |
| `cancel_stream` | `stream_id: string` | `null` |
| `answer_permission` | `request_id: number, decision: "allow" \| "allow_session" \| "deny"` | `null` |
| `record_feedback` | `model_id: string, task: TaskKind, signal: "thumbs_up" \| "thumbs_down" \| "retry"` | `null` |
| `download_model` | `stream_id: string, model_id: string` | `null` (events follow) |
| `list_models` | | `ModelRow[]` |
| `remove_model` | `model_id: string` | `null` |
| `run_speed_test` | | `SpeedSample` |
| `get_router_status` | | `RouterStatus` |
| `list_conversations` | | `{id, title, updated}[]`, newest first |
| `load_conversation` | `id: string` | `object \| null` |
| `save_conversation` | `id: string, data: object` | `null` |
| `delete_conversation` | `id: string` | `null` |
| `pick_files` | | `string[]` (paths chosen in the native file picker) |
| `read_attachment` | `path: string` | `Attachment` |
| `get_e2e_config` | | `{autosend: string \| null, exit_after: boolean}` |
| `write_e2e_result` | `result: object` | `null` |
| `quit_app` | | `null` |

### Settings

```
Settings = {
  agents_enabled: boolean,
  router: "off" | "loaded_model" | "arch_router" | "apple_foundation",
  workspace_roots: string[],
  mcp_servers: {name, command, args: string[], env: {[k]: string}}[],
  show_reasoning: boolean
}
```

Stored at `<data_dir>/settings.json`. Agent file tools never read, list, search or write inside `<data_dir>` (settings, conversations, models), even when a workspace folder contains it: a prompt-injected agent could otherwise add an MCP server, whose command the next harness runs. Missing fields take their defaults (agents on, `off` router (rules only, see `docs/EVAL.md`), no folders, no MCP servers, reasoning hidden). Saving validates (MCP servers need a unique name and a command; workspace folders must be full paths) and, when anything other than `show_reasoning` changed, re-opens the Harness with the new config: running messages are cancelled (they end with `error: "cancelled"`), the new Harness takes over and the old one shuts down, which stops its engines and MCP servers. Downloads keep running.

### Setup and downloads

- `start_setup` runs `Harness::setup_default`. Progress arrives as `download` events on the stream. It ends with `{"type": "setup_done", installed: InstalledModel}` or `{"type": "error", message}`.
- `download_model` downloads one catalog model. Progress arrives as `download` events. It ends with `{"type": "download_done", installed: InstalledModel}` or `{"type": "error", message}`. When the last `needs_download` for that model came from a message with images, the vision projector is downloaded too.
- Cancelling either stream ends it with `{"type": "error", message: "cancelled"}`. Downloads resume where they stopped.

### Messages

`send_message` runs `Harness::respond` in the background. The stream ends with `{"type": "done", reply}` or `{"type": "error", message}` (`message` is `"cancelled"` when stopped). A panic inside `respond` is caught and also ends the stream with `error` (`"the answer stopped because of an internal error (...)"`). When no installed model can do the task, the stream carries `{"type": "needs_download", ...}` and then ends with `{"type": "error", message}`; the UI keeps its download card for that turn.

### Models

```
ModelRow = {id, name, vendor, params_b, size_bytes, license: License, installed: boolean,
            fit: FitVerdict, est_tokens_per_sec: number | null, speed_measured: boolean,
            curated: boolean, capabilities: Capability[], roles: Role[], is_default: boolean}
```

Rows are the curated catalog models plus anything installed, in catalog order. `fit` is the default file at the minimum context with one sequence; `est_tokens_per_sec` is the measured speed when there is one (`speed_measured` true), else the estimate (null when the model does not fit).

Speed: right after `setup_done` the UI runs `run_speed_test` once, in the background when no answer or download is running (it never blocks the chat). The machine card shows "Measuring..." meanwhile, then the measured speed of the loaded (or default) model. Every solo answer with timings also records its measured speed, so a model's first real use measures it too.

### Routers

```
RouterStatus = {apple: {available: boolean, reason: string},
                arch_router: {installed: boolean, license: License | null}}
```

`apple` comes from the helper `lah-apple-router --check` (next to the app's executable, or `LAH_APPLE_ROUTER`), with a 10 s limit. The helper may print `{"available": bool, "reason": string}`; otherwise exit status 0 means available and its first output line is the reason. Without the helper: `{available: false, reason: "helper not built"}`. `arch_router` is the catalog's router-role model: installed (any quant, any location) and its license (null when the catalog has none). The settings router section shows both under their choices. `remove_model` deletes only the app's own copy (never LM Studio or Hugging Face cache files) and first stops an engine that runs it.

### Conversations

The UI owns the conversation JSON (`{version: 1, id, title, created, updated, messages}`). The backend stores it opaquely as `<data_dir>/conversations/<id>.json` (written atomically) and reads only `title` and `updated` for the list. `updated` is returned as stored; the list is sorted by it, newest first. Unreadable files are skipped.

### Attachments

```
Attachment = {name, kind: "text" | "image", text?: string, mime?: string, base64?: string, bytes: number}
```

`read_attachment` reads only a path the user chose with `pick_files` or dropped on the window (the backend records native drops itself), once each; any other path is refused. Script in the webview therefore cannot read other files through it. Images (png, jpeg, gif, webp, by extension) up to 20 MB come back as base64 with their mime type. Other files up to 2 MB come back as UTF-8 text (invalid bytes replaced). Larger files, binary files (a NUL byte in the first 8 KB) and folders return an error message.

## Events

Every stream's events arrive as the Tauri event `harness://event`:

```
{stream_id: string, event: HarnessEvent | {"type": "setup_done", installed} | {"type": "download_done", installed}}
```

- `AgentEvent::AnswerDelta` is delivered as `{"type": "delta", text}`; other agent events arrive as `{"type": "agent", event: AgentEvent}`.
- Terminal events: `done`, `error`, `setup_done`, `download_done`.

### Permissions

Risky tool calls arrive as `{"type": "permission", request_id, request: PermissionRequest}` on the message's stream. The turn waits until the UI calls `answer_permission(request_id, decision)`.

- `request_id` is app-wide and unique for the life of the app (the backend maps it to the Harness's own id, which restarts when settings re-open the Harness).
- Cancelling the stream denies. A question nobody answers is denied after 10 minutes. Answers to questions that are no longer waiting are ignored.
- `allow_session` allows that tool for the rest of the app session: later requests for it are allowed without a `permission` event.

## E2E flow

Both sides implement it. Release builds ignore every `LAH_*` variable of this section and of "Testing aids" (`main.rs` removes them at launch: they would let whoever starts the app send messages, write files, use another data folder whose settings name MCP commands, or run another program, all as this app) unless built with `--features e2e`. Debug builds (`npm run tauri dev`) always honor them.

1. On launch the UI calls `get_e2e_config`. The backend reads `LAH_E2E_AUTOSEND` (the text to send) and `LAH_E2E_EXIT=1`.
2. When `autosend` is set, the UI starts setup automatically if `Status.setup_needed`.
3. After setup it creates a new conversation and sends the autosend text through the normal composer code path.
4. On `done` it calls `write_e2e_result({ok: true, reply, decision, status})`, or `write_e2e_result({ok: false, error})` on failure. The backend writes `<data_dir>/e2e-result.json`.
5. When `exit_after` is set, the UI calls `quit_app` 3 s later.

### Testing aids

- `LAH_DATA_DIR`: data folder (default `~/Library/Application Support/com.localaiharness.app`; `%LOCALAPPDATA%\com.localaiharness.app` on Windows, `~/.local/share/com.localaiharness.app` on Linux).
- `LAH_DEFAULT_MODEL=<catalog id>`: replaces the picker's first-launch default in `Status` and `setup_default`, so a smoke test can use a small model already on disk instead of downloading the machine's real default. Not a user setting.
- `LAH_LLAMA_SERVER`: llama-server binary to use instead of the bundled sidecar.
- `LAH_APPLE_ROUTER`: Apple router helper to use for `get_router_status` instead of the one next to the executable.
- `RUST_LOG`: backend log level (logs go to stderr).
- `LAH_E2E_SNAPSHOT=<absolute path of a .png>`: `write_e2e_result` first saves a PNG of the main window's web content there, rendered by WebKit (`WKWebView takeSnapshot`, macOS only). It needs no Screen Recording permission, unlike `screencapture -l`. A failed snapshot is only logged. During `start_setup` the window is also saved as `<stem>-setup-10.png` and `<stem>-setup-60.png` next to that file when the download first reaches 10% and 60%. The snapshot waits 1.5 s first: a hidden or covered window renders on throttled timers instead of animation frames.

Example smoke run from `app/` with the dev model hard-linked into `T/models/qwen3.5-2b/`:

```
LAH_DATA_DIR=T LAH_DEFAULT_MODEL=qwen3.5-2b LAH_E2E_AUTOSEND="Say hello in five words." LAH_E2E_EXIT=1 LAH_E2E_SNAPSHOT="$PWD/../docs/screenshots/app-e2e-answer.png" npm run tauri dev
```

Fresh-user run of the built bundle (no `LAH_DEFAULT_MODEL`, so setup downloads this Mac's real default), from the repo root after `npm run tauri build -- --bundles app --features e2e` in `app/` (without the feature the bundle ignores these variables):

```
LAH_DATA_DIR="$HOME/Library/Application Support/com.localaiharness.app-e2e" LAH_E2E_AUTOSEND="Hi! In two sentences, what can you help me with?" LAH_E2E_EXIT=1 LAH_E2E_SNAPSHOT="$PWD/docs/screenshots/app-first-run-9b-answer.png" "target/release/bundle/macos/Local AI Harness.app/Contents/MacOS/local-ai-harness-app"
```

## Lifecycle

- The Harness opens in the background at launch; commands wait for it.
- llama-server is found with `engine::find_llama_server()`: `LAH_LLAMA_SERVER`, then the bundled sidecar next to the executable (`Contents/MacOS/llama-server` in the app bundle, `llama-server.exe` in the Windows install folder, `/usr/bin/llama-server` from the .deb, `target/debug/llama-server` in dev), then `PATH`.
- On exit (`RunEvent::ExitRequested` or `RunEvent::Exit`) the backend cancels every stream and shuts the Harness down, so no llama-server outlives the app. If the app is killed, each engine's watchdog stops it (a `/bin/sh` pipe watcher on macOS and Linux, a kill-on-close job object on Windows). On macOS and Linux, llama-server and its watchdog run in their own process groups, so a terminal Ctrl-C meant for the CLI (which cancels the turn) does not stop the engine.
- Capabilities: `core:default` (includes event listening), `dialog:allow-open` (the workspace folder picker; attachments use the backend's `pick_files`), and `opener:allow-open-url` scoped to `http://*` and `https://*` only (tauri-plugin-opener; Markdown links and license links open in the default browser, anything else is refused and the link is copied instead). The CSP stays strict; `devCsp` only adds the Vite dev server's websocket.
