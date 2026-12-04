# UI models notes (branch v2/ui-models)
## Done
- Task 1: emoji removed; line-icon glyphs in app/src/ui/assistants/glyphs.ts (Assistant.icon is a name); app/tests/no-emoji.test.mjs.
- Types, Backend methods, tauri wrappers, mock-v2/models.ts (custom models live in MOCK_MODELS so picker/pins/X-ray see them).
- Tasks 2-4 coded: ui/models/{manager,get,manage,add,words}.ts, styles/models.css; wired into Settings, Controls > Models, X-ray scoreboard, priorities preview. npm test (34) and build green.
- Task 5 done: clicked through Settings downloads (pause/resume), add file, add link (errors, consent, progress), test, manage, pin, Get it in X-ray and priorities preview; narrow+light and desktop+dark; screenshots in docs/screenshots-v2/models/.
## Next
- Nothing for UI; real Tauri backend not exercised (mock only).
## Findings
- Check mark U+2713 and arrow are allowed by the no-emoji test (plain typography, not pictographs).
- Pause on a download = cancelStream; Resume = start again (backend resumes the partial file).
