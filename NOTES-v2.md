# v2/core progress notes

## Done (earlier runs, WIP commits c4f0956..8ee7509)
- controls.rs: knobs, validate, apply with change log, undo, reset, export/import, load/save (tests: controls_changes.rs).
- prompt.rs: build with labeled parts and trimming (tests: prompt_build.rs).
- Picker: PickContext.controls, priorities as exponents, headroom factor, pins, blocks, user rules, Scoreboard (tests: controls_picker.rs).
- Tool policies + ask before web after reading (tests: controls_tools.rs).
- harness.rs respond path rewritten against v2_controls helpers (76f7410), but the helpers were never written: did not compile.

## In progress (run 3)
- Write the missing v2_controls.rs helpers (StepLog, resolve, step builders, forced_pick, dial_plan, ...).
- Implement save_controls/undo/reset/export/preview_import, what_if, tokenize, next_words, branch.
- CLI `harness2 xray`.
- Tests harness_v2_*.rs (fake server + live 2B).

## Decisions
- (add as they come)
