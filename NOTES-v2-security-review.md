# Version 2 security and honesty review notes

Review only: no code changes, notes file only. Throwaway files live in the session scratchpad, outside the repo.

## Done
- Started on main at e8bfaff. Read V2_DESIGN.md and NOTES-v2-integration.md.
- Tauri: commands_v2.rs, main.rs env scrubbing, capabilities and CSP (both identical to version 1), stream registry in state.rs.
- lah-brain wrapper (xray.rs, harness/v2_brain.rs) and native tool input, JSON escaping, dial file checks, watchdog.
- Controls validation, change log, import preview (UI diff), export.
- Tool policies (tools.rs call_checked, harness.rs respond, orchestrator plan_input).
- UI sinks: no innerHTML/insertAdjacentHTML/outerHTML anywhere in app/src; dom.ts h() uses text nodes; markdown links http/https only.
- Honesty texts: xray/explain.ts, words.ts, thinking.ts, brain/explain.ts, scan.ts, compare, knob texts in controls.rs.
- Proof: CLI loads a controls.json with a 935,000-character memory note, 3,000 rules and 2,000 per-tool entries without complaint (validation has no size or count limits); file kept in the scratchpad.
- Proof: GGUF metadata of the installed 2B and 9B has no general.sampling keys (so "Model default" is llama-server's default, not the makers').
- Proof: `harness2 pick` classifies "Research the latest reviews ... with sources" as research (tools), which runs a tool agent even with force_solo.

## Next
- Review finished; findings below went to the final answer. Nothing fixed (review only).

## Findings (most severe first)
1. BLOCKER (acceptance 9): Remove model in v2 Settings deletes version 1's model folder; downloads write there too (state.rs:65 models_dir = v1 folder, store.rs:239 remove_dir_all, harness.rs:656). Acceptance 9 claim is only true for runs that never download or remove.
2. MAJOR: LAH_BRAIN (runs any program as the brain tool) and LAH_MODELS_DIR are not in main.rs TESTING_ENV, so release builds honor them (xray.rs:160, paths.rs:32).
3. MAJOR: brain_scan and build_dial never register a stream, so the UI Stop (run.ts cancel -> cancel_stream) does nothing: lah-brain keeps running up to 300 s holding the model, the next job waits, and a "stopped" dial build still saves a dial. App quit does not stop it either (not tracked by shutdown).
4. MAJOR: brain jobs are not coordinated with chat: make_room_for_brain SIGTERMs the main engine even mid-answer, and a message sent during a scan restarts the engine (no lock), so a 9B scan plus a 9B chat can both be loaded on 16 GB (budget is static, ai_budget_bytes).
5. MAJOR: "Ask before going online after reading your files" is per message: a fresh registry per respond (harness.rs:1001, tools.rs:158). Earlier answers (with file contents) and attached files go into the agent task (harness.rs:1400-1425) without setting the flag, so a web page can make a solo agent fetch a URL carrying them, without asking. The knob says "a web request cannot quietly carry your file contents".
6. MINOR: Controls::validate has no limits on memory note length or count, rules, rule words, per-tool entries, examples, dial recipes, assistant names; UI caps (400-char notes, 8 examples) are not enforced in the backend. Memory notes are never dropped from the prompt, so a big imported note breaks every chat. Per-message overrides and branch sampling skip validation.
7. MINOR: Import preview shows "Added assistant X" and 40-character memory note snippets, not the instructions or full notes it would add to every prompt; the help text says it "shows exactly what would change".
8. MINOR: Compare and the dial test bench say "a fresh one-message chat with no tools", but research-type messages run a tool agent (harness.rs:939) even with force_solo.
9. MINOR: words.ts "If a word shows 60%, ... about 6 times out of 10" is only true at temperature 1 with no top-p/top-k/min-p; the shown numbers are the model's own before the dials (client.rs:24) and the UI does not say so plainly. Team mode asks before every fetch with the reason "your files were read" even when nothing was read (orchestrator plan_input list_dir sets the flag).
10. MINOR: brain/explain.ts "'Model default' uses what the model's makers recommend" is not true for the installed models (no general.sampling keys; llama-server defaults apply). "Think first" knob says "You can read that reasoning" (the X-ray tab itself is careful).
- Also: "Allow" on a risky tool (write_file, MCP tools) runs it without asking, against the design's "risky tool use still asks"; only the user (controls screen or an imported file) can set it, never the model.
- No processes left running; no repo code changed.
- OK: capabilities and CSP unchanged; import never applies by itself; export/import paths only from native dialogs; dial files limited to dials/ (is_dial_file in validate and delete); lah-brain gets no paths from the UI (model and dial ids only); stdin JSON, no shell; native tool escapes partial UTF-8 tokens; dial size/arch mismatch refused by the tool; NaN cannot arrive through JSON and check_range rejects non-finite; change log from the webview is ignored (apply keeps the backend log); all model text, tokens, lens guesses and names reach the DOM as text.
