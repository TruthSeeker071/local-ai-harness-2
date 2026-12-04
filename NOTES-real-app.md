# Real-app click-through and final verification (progress notes)

## Done
- Step 1: merged v2/qa-ui into main (no conflicts), removed its worktree and branch. QA notes moved to docs/notes/. cargo build, npm test (37 pass), npm run build all green.

- Step 2 written: app/src/ui/e2e-drive.ts (13 checks through the real DOM), scripts/live-app-check.sh, Rust: LAH_E2E_DRIVE, LAH_E2E_SHOTS (e2e_snapshot command), LAH_E2E_MODEL_FILE (stands in for the file window). All three are in TESTING_ENV, so release builds strip them.
- Driver passes 13/13 on the browser mock (?drive=1&mock-reset).

- Real run (screen unlocked later): run 1 found 2 failures. Speed slider lookup relied on the "(speed weight)" label (driver fix: find by label's for=). Own model add refused "Choose the file ... first": REAL BUG, the grant kept the picked path but the preview returns the canonical path (/tmp -> /private/tmp; any linked folder). Fixed in state.rs (grants keyed by the real path) + test a_model_file_picked_through_a_link_matches_its_real_path.
- Run 3: 14 of 14 checks pass. Result and 16 pictures in docs/screenshots-v2/real-app/.
- Final: cargo test 514 passed 0 failed 3 ignored; npm test 37; build ok; ci-smoke 8/8; win+linux cargo check clean; em dash 0; emoji in app/src 0 (U+2713 check mark and U+23CE return symbol are text symbols, not emoji).
- Ad-hoc app rebuilt, codesign --verify --deep --strict ok, dist/ replaced, target/release deleted.

## Next
- Nothing left in this task.

## Findings
- Screen locked (CGSSessionScreenIsLocked=Yes) when the real run started; script exited 2 without running.
- First full cargo test: run_answers_with_the_dev_model failed once: the 2B on "What is 2+2?" with thinking on wrote 16,334 tokens of thinking (whole 16k context, 420 s at 16.9 tok/s, screen locked) and no answer. Re-run alone: passed in 6.6 s. Flaky model behaviour; no thinking-length cap exists. Reported, not fixed.
- "Its thinking" renamed "Its notes" in the CLI X-ray, its test and the Controls explain text, to match the app tab.
- Docs: README (models section, Windows status, v1 link ../../local-ai-harness verified), USER_GUIDE (getting models, click-through section).
