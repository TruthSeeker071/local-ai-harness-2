# Real-app click-through and final verification (progress notes)

## Done
- Step 1: merged v2/qa-ui into main (no conflicts), removed its worktree and branch. QA notes moved to docs/notes/. cargo build, npm test (37 pass), npm run build all green.

- Step 2 written: app/src/ui/e2e-drive.ts (13 checks through the real DOM), scripts/live-app-check.sh, Rust: LAH_E2E_DRIVE, LAH_E2E_SHOTS (e2e_snapshot command), LAH_E2E_MODEL_FILE (stands in for the file window). All three are in TESTING_ENV, so release builds strip them.
- Driver passes 13/13 on the browser mock (?drive=1&mock-reset).

## Next
- Real run: blocked, the screen was locked at 13:2x. Retry later; otherwise steps 4 to 6.

## Findings
- Screen locked (CGSSessionScreenIsLocked=Yes) when the real run started; script exited 2 without running.
