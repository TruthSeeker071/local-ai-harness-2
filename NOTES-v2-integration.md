# Version 2 integration notes

## Done
- Step 1: merged v2/core (notes in docs/notes/core.md). cargo build --workspace and npm run build pass.
- Step 1: merged v2/brain (docs/notes/brain.md). Needed scripts/build-brain.sh first (externalBin lah-brain is git-ignored).
- Step 1: merged v2/ui-xray (docs/notes/ui-xray.md), clean.
- Step 1: merged v2/ui-controls (docs/notes/ui-controls.md). Conflict in mock.ts sendMessage: kept X-ray flow (demoAnswer, record, runTeam with tokens) plus mockControls.styleAnswer.
- Step 1: merged v2/ui-brain (docs/notes/ui-brain.md). Conflicts: controller.ts request keeps assistant_id and overrides; overrides go through new app/src/ui/chat/overrides.ts mergeOverrides(); state.ts keeps both assistant_id and dials.
- Shell already routes brainView and compareView; X-ray brain tab already mounts the real scan view.

- Step 2: mock sendMessage applies dialTone + honors overrides.model; app/dev-brain.html removed; tests/mock-send.test.mjs (4 pass; mock.ts parameter property replaced so Node can strip types).
- Step 2: ChatController merges overrides via mergeOverrides(chatDialOverrides(conv)); assistant_id passes through; tests/overrides.test.mjs.
- Step 2: reserved assistant id "plain": controls::PLAIN_ASSISTANT, validate() refuses it, resolve() treats it as no assistant; UI validation; chooser shows "No assistant (plain answers)" when a default exists. Rust tests added.
- Step 2: markdown list() lazy continuation crash fixed (itemOf), regression test.

- Step 2: brain_facade build+delete test un-ignored (passes). Live brain tests serialized (a scan beside an engine failed when run in parallel).
- Step 2: BUG fixed: respond's dial_path joined "dials/x.gguf" onto <data>/dials (dials/dials/x.gguf), so saved dials were always skipped as "file missing". Now relative to the data folder. Fake test brain_dials_reach_the_engine_and_the_trace (args carry --control-vector-scaled FILE:1.5 and range 12 17; trace lists the dial; next message restarts without). Live test live_dial_changes_answers_through_respond on the 2B: -1.5 gloomy, 0 neutral, +1.5 energetic.

- Step 3: app/src-tauri/src/commands_v2.rs: all 15 v2 commands registered; export/import via backend native dialogs (no new webview capability); import reads at most 1 MB and never applies; branch_message is a cancellable message stream; brain jobs stream brain_progress. Tests: import size limit, profiles, v2 events envelope. docs/APP_CONTRACT.md updated.
- Step 4 prep: E2E result gains `xray` (ui/e2e.ts e2eXray: trace_event, all_steps, confidences, first_word), captured from the event bridge.

- Step 4: first full `cargo test --workspace` (LAH_LLAMA_SERVER=target/debug/llama-server): 451 passed, 1 failed, 3 ignored. Failure: harness_v2_live asserted the plain answer does not know "Sam" after the memory note was saved, but memory notes apply to every chat by design (prompt.rs); the baseline now runs before saving. Passes.
- Added fake test saved_priorities_change_the_next_message_like_the_preview_said (acceptance 2: preview differs, unsaved changes nothing, saved one is followed).

## Next
- Step 4: cargo test --workspace (live), npm test/build, real app smoke run, acceptance 1-9, v1 build + data folder check.

## Findings
- app/src-tauri/binaries/llama-server-* finds its dylibs only in a bundle or target/Frameworks (rpath @loader_path, ../Frameworks), not binaries/lib; tests use LAH_LLAMA_SERVER or PATH (Homebrew) for answers.
- Fresh checkout: run scripts/build-brain.sh before cargo build (tauri build script needs binaries/lah-brain-aarch64-apple-darwin).
