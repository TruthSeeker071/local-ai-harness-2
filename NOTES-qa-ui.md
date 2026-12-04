# QA UI pass (v2/qa-ui)

## Done
- Worktree created from main d36e56f; vite mock server on 1451.

## Next
- Walk every screen on the mock backend (desktop/narrow, light/dark).

## Findings
- FIXED: brain scan of a rewrite scanned the wrong moment (stored prompt already ends with the kept start; scan added the answer again). scannablePrompt strips it; test added.
- FIXED: Word by word said 69% very sure, step 8 said 70% (UI skipped spaces). sureShare now counts all pieces.
- FIXED: "What it was told" said "like facts about Paris" for every question.
- FIXED: tab "Its thinking" renamed "Its notes" (honesty rule). Follow-up: USER_GUIDE.md line 84 and CLI still say "Its thinking".
- Checked OK: first launch download, chat send, X-ray How it decided, rewrite persists on reload.
