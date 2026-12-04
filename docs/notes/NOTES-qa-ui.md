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
- FIXED: knob label "Room for other apps (room for other apps)"; model options "(not downloaded) (too big...)" now one bracket.
- FIXED: live preview said a not-downloaded model "would answer this better" when it only suits speed settings; duplicate hint removed.
- FIXED (mock only): two "Cheerful" brain dials after a reset.
- FIXED: dial card "Made 01:00 PM" / "Made Yesterday" now "Made today at 1:00 PM".
- Checked OK: Controls save/discard/show changes, choice wheel incl. own sentence, History undo/redo, reset dialog (focus+Escape), export, import preview, Assistants create/icons/save and try, dial wizard build + test bench.
- FIXED: Compare listed "speed" as the same while showing 22 vs 19; now says the numbers.
- FIXED: App settings jargon (agent teams, workspace folders, task router, MCP, "Reasoning") now plain and matching Controls/User guide (helper teams, shared folders, sorting messages, tool servers (advanced), Think first).
- FIXED: license line ".)." double period; too-big text said "needs about <file size>" (smaller than the budget it supposedly exceeds).
- FIXED: Settings Remove/Cancel dropped keyboard focus to the page body; focus stays on the model row now.
- Checked OK: download/pause, add model by file (preview, add, test, manage, remove), by link (bad link message, consent checkbox gates the button, download, test).
- FIXED: added models with no size info showed "0B parameters".
- FIXED: contrast. Light muted text 4.0-4.2:1 on sidebar/active rows (now #5f5f66); light green badges 4.3:1 (now #176c31); dark mode used the button blue as text (2.5-3.5:1), text now uses the link color.
- Checked OK: no sideways scrolling at 420 px on any screen; settings drawer keeps Tab inside and closes on Escape; X-ray Escape returns focus to its button.
- Checked OK: chat brain dials per chat (on, answers, kept after reload).

## Not fixed (reasons)
- docs/USER_GUIDE.md line 84 and the CLI still say "Its thinking" (outside app/src; follow-up).
- Rust "very sure" share counts spaces; UI now matches it rather than the reverse (Rust is another reviewer's area).
- Mock-only: free disk stays 214 GB after downloads; "Measured speed" numbers differ slightly between sidebar, chat and X-ray (mock estimates).
- X-ray "Models it compared" shows 7 of 8 models (row limit); brain scan word list shows raw "*" and chat markers (honest raw text).
- Compare creativity says "default" while Controls says "Automatic"; custom model license shows raw tag "apache-2.0". Cosmetic.
- Export/import tested with the mock's blob/file input only, not the native dialogs.

## Status
- Done. Dev server stopped, browser tab closed.
