# v2/ui-controls progress notes

Area: app shell, Controls, Assistants, History screens, chat assistant chooser, controls mock.

## Done
- `ui/controls/model.ts`: knob list (same labels as Rust), plain-language diff, getPath/setPath for undo, validation, import parsing, choice wheel math. Tests in `app/tests/controls-model.test.mjs` pass.
- `backend/mock-v2/controls.ts`: in-memory + localStorage controls, change log, undo, reset, export/import, what-if, profiles, addDial/removeDial, `styleAnswer` (mock answers change with the assistant). Seeds 2 assistants, 2 memory notes and 1 sample brain dial ("Cheerful", for qwen3.5-9b) as undoable changes.
- Shell (`ui/app.ts`, `ui/sidebar.ts`, `ui/views/shell.ts`, `ui/views/icons.ts`): left navigation with blurbs, "Local AI Harness 2", screens mounted in `.screen-host`, Cmd+1..6, App settings button (v1 drawer stays reachable), unsaved dot, `#hash` deep links (also on hashchange).
- Controls screen (`ui/controls/*`): priorities + live what-if preview (4 samples + your own, "pretend this Mac is"), rules with tester, models (pin per task, never use), how it writes + choice wheel, tools, ask-before-web, teams, X-ray toggle, Save bar with plain changes and per-change undo before saving.
- Assistants screen: gallery (create from 4 templates or blank, duplicate, delete with confirm, make default), editor (name, icon, instructions + starters, examples, answer shape, memory toggle, own dials, brain dials with strength, model), Try it, memory notes list.
- History screen: plain list newest first, filter, undo/redo, reset per section and everything with confirm, export, import with preview then apply.
- Composer chooser: "Answering as" per chat, sets `assistant_id`.
- Browser check (run 4): desktop 1280 and narrow 420, light and dark, all flows clicked. Screenshots in `docs/screenshots-v2/{controls,assistants,history}/`.

## Fixed in run 4
- History buttons stayed disabled after undo/reset/import (render during the call drew them disabled): re-render after.
- Number dials (Longest answer, Seed) were squeezed to 130 px: the width rule hit the wrapper too.
- Assistant editor and form fields overflowed on narrow windows (grid 1fr min-content): minmax(0, 1fr).
- Hash links (`#history`) did nothing after load: hashchange listener.
- Mock: tutor answers got the fact-checker's "How sure I am" line; step-by-step and short formats produced broken answers.
- Wheel hub label "sample" -> "sample chances"; brain dial explainer said "every layer" (dials use a layer range).
- Teams section warns when v1's "Use agent teams" is off in App settings.

## Known gaps
- No way to pick the plain assistant for one chat when another assistant is the default (contract has no "plain" id; null means default).
- Choice wheel uses sample chances until the X-ray engineer's mock `nextWords` lands (the note says so).
- Brain dials and Compare screens show their owner's placeholders.
- Unsaved drafts are lost on a full page reload (by design: nothing applies until Save).

## Decisions
- Each screen saves only the sections it owns on top of the latest saved controls (`store.ts` hub), so screens never overwrite each other.
- Chat stays mounted under other screens so an answer keeps streaming.
- Try it uses the saved assistant (sendMessage with assistant_id), so it asks to save first.
