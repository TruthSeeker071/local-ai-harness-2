# v2/ui-xray progress notes

Area: the X-ray of every answer (live strip, 5-tab drawer, word-by-word rewrites, brain scan mount, mock).

## Done (WIP commits f1e8771, a598381, c1f1074, reviewed in run 3)
- Mock (`backend/mock-v2/xray.ts`, `backend/mock.ts` respond/stream/branchMessage): step, token (with alternatives), trace events; scoreboard, memory, prompt parts, engine; tokenize, nextWords, runBranch.
- Schema (`ui/state.ts`, additive): `AssistantMessage.trace/steps/tokens/branches/shown`, `AnswerBranch`; streaming rewrites become errors on load.
- `ui/xray/`: model.ts (pure helpers), host.ts, bits.ts, explain.ts ("?" explainers), strip.ts (live strip), drawer.ts (dialog, tabs, versions bar), decided.ts, told.ts, thinking.ts, words.ts, brain.ts.
- Chat: message.ts (strip part, X-ray button, version switcher), view.ts (host wiring), controller.ts (step/token/trace events, compact trace storage, rewrite + showVersion, history uses the shown version).
- `tsc --noEmit` passes (run 3 start).

## Next
- npm run build, browser pass (desktop + narrow, light + dark), fix issues.
- Unit tests for ui/xray/model.ts and mock tokenizer/branching (node --test).
- Screenshots in docs/screenshots-v2/xray/.

## Decisions
- Trace stored once per message, compacted (long prompt parts and raw text shortened, numbers rounded); reply stored without its trace.
- Rewrites ("branches") kept on the message; `shown` picks the version in the chat and in history sent to the model.
