# Version 2 integration notes

## Done
- Step 1: merged v2/core (notes in docs/notes/core.md). cargo build --workspace and npm run build pass.
- Step 1: merged v2/brain (docs/notes/brain.md). Needed scripts/build-brain.sh first (externalBin lah-brain is git-ignored).
- Step 1: merged v2/ui-xray (docs/notes/ui-xray.md), clean.
- Step 1: merged v2/ui-controls (docs/notes/ui-controls.md). Conflict in mock.ts sendMessage: kept X-ray flow (demoAnswer, record, runTeam with tokens) plus mockControls.styleAnswer.

## Next
- Step 1: merge v2/ui-brain.
- Step 2: loose ends. Step 3: Tauri v2 commands. Step 4: verify.

## Findings
- Fresh checkout: run scripts/build-brain.sh before cargo build (tauri build script needs binaries/lah-brain-aarch64-apple-darwin).
