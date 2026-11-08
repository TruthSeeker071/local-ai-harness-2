# v2/ui-controls progress notes

Area: app shell, Controls, Assistants, History screens, chat assistant chooser, controls mock.

## Done (from earlier runs, reviewed in run 3)
- `ui/controls/model.ts`: knob list (same labels as Rust), plain-language diff, getPath/setPath for undo, validation, import parsing, choice wheel math. Tests in `app/tests/controls-model.test.mjs` pass.
- `backend/mock-v2/controls.ts`: in-memory + localStorage controls, change log, undo, reset, export/import, what-if, profiles, addDial/removeDial, `styleAnswer` (mock answers change with the assistant).
- Shell (`ui/app.ts`, `ui/sidebar.ts`, `ui/views/shell.ts`, `ui/views/icons.ts`): left navigation with blurbs, "Local AI Harness 2", screens mounted in `.screen-host`, Cmd+1..6, App settings button (v1 drawer stays reachable), unsaved dot, `#hash` deep link.
- Controls screen (`ui/controls/*`): priorities + live what-if preview, rules, models, how it writes + choice wheel, tools, teams, X-ray toggle, Save bar with plain changes.
- Assistants WIP: `templates.ts` (4 starters + blank), `tryit.ts` (Try it box).

## Next (run 3)
- controls.css was empty: write it.
- Assistants screen (gallery, editor, memory notes), History screen, composer chooser.
- Browser check (desktop/narrow, light/dark), screenshots in docs/screenshots-v2/controls/.

## Decisions
- Each screen saves only the sections it owns on top of the latest saved controls (`store.ts` hub), so screens never overwrite each other.
- Chat stays mounted under other screens so an answer keeps streaming.
- Mock `nextWords` belongs to the X-ray engineer; the wheel falls back to sample chances when it throws.
