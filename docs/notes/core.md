# v2/core progress notes

## Done
- controls.rs: knobs, validate, apply with change log, undo, reset, export/import, load/save (tests: controls_changes.rs).
- prompt.rs: build with labeled parts and trimming (tests: prompt_build.rs).
- Picker: PickContext.controls, priorities as exponents, headroom factor, pins, blocks, user rules, Scoreboard (tests: controls_picker.rs).
- Tool policies + ask before web after reading (tests: controls_tools.rs).
- Merged v2/engine (finished, 640b7bf) so the client's X-ray methods are real.
- harness/v2_controls.rs: resolve (assistant, overrides, forced model), forced_pick, mark_chosen, team prefs,
  thinking, dial plan (guarded), prompt build + exact token refine, step builders, StepLog,
  save/undo/reset/export/preview_import, what_if, tokenize, next_words, branch.
- harness.rs respond: steps live, Token events, Trace before Done and in Reply.trace.
- tests/harness_v2_fake.rs + tests/fixtures/fake_llama_server.py: 7 tests pass (fake engine).
- CLI `harness2 xray <message> [--assistant ID] [--file] [--yes] [--solo]` (crates/harness-cli/src/xray.rs),
  tests/cli_xray.rs (fake engine, 2 pass); run live on the 2B by hand: steps, scoreboard, parts, words.
- tests/harness_v2_live.rs on the 2B: 2 pass (assistant memory + examples change the answer:
  "Ahoy! Paris, matey." and "Your name is Sam" vs plain answers; branch from "My favorite fruit is the";
  tokenizer "Un|belie|vably"; next words after "The capital of France is" lead with " Paris").
- Full suites of harness-core and harness-cli green (live ones included); clippy clean on owned files.

## Next
- Nothing required left. Possible follow-ups: dials end to end once v2/brain (dial_args) is merged;
  a router-aware what_if if previews must match the router exactly.

## Decisions
- `Decided` stays the first event of respond (version 1 contract); steps follow it.
- Steps start after the decision (no Step event before a NeedsDownload question).
- A model chosen for one message (overrides.model) is strict: error if it cannot run. An assistant's model falls
  back to auto-pick with a scoreboard note.
- forced_pick reuses the picker's pin logic on a copy of the controls (block lifted for that model).
- Branch: thinking skipped, pictures not sent (raw completion is text only); notes say so.
- what_if sorts with word rules and user rules only (no router), installed models first, then downloads.
- Dial files must live under <data>/dials (no "..", no other absolute paths); dial_args is called only
  when at least one dial applies (it is the brain engineer's function).
- Memory shown as sold ("16 GB"); budgets in decimal GB like the picker.
