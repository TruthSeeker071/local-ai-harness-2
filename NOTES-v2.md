# v2/ui-brain progress notes

## Done (from earlier interrupted runs, reviewed in run 3)
- mock-v2/brain.ts: realistic scans (24 layers 2B, 32 layers 9B), lens guesses junk -> related -> answer, dial builds with progress, local dial store, fallback controls (assistants + change log) while mock-v2/controls.ts throws "not built yet", dialTone() hook for mock.ts sendMessage.
- ui/brain: index.ts (tabs: Your dials, Look inside), scan.ts (mountBrainScan: heatmap, layer-by-layer guesses with slider + play, explainer, numbers table), dials.ts (list), wizard.ts (create), templates.ts (5 starters), testbench.ts (-s/0/+s side by side, same seed), useit.ts (assistant or chat), chatdials.ts (per-chat toggle in chat composer), explain.ts ("?" popovers), confirm.ts, run.ts (stream helpers), data.ts, words.ts, lookinside.ts.
- ui/compare/index.ts: two setups, sequential run, "what differed" list.
- styles/brain.css.
- Small additive edits outside my area: ui/state.ts (Conversation.dials, parsed with defaults), ui/chat/controller.ts (overrides from chat dials), ui/chat/view.ts (dials button above composer).
- app/dev-brain.html: dev-only page that mounts brainView and compareView (the shell does not route to them yet).
- npm run build: clean at start of run 3.

## Run 3 / 4 (browser review, vite on 127.0.0.1:1431, own browser tab)
- Checked at 1200 px light: dials list, wizard (Formal vs Casual starter, examples, "?" popover, model, build progress), test bench (-1/0/+1 side by side), add to assistant + undo, brain scan (heatmap, word picker, replay walking up layers, explainer), Compare (A with Cheerful vs B on 9B, what differed). All work.
- Checked dark at 1200 and 390 px: scan, list, Compare. No page-level sideways scroll at 390 px (heatmap and numbers table scroll inside their own boxes).
- Fixed: heatmap caption said "darker = bigger", wrong in dark mode (the scale flips); now theme-neutral.
- Fixed: chat "Brain dials" button now lines up with the composer (same max width).
- Chat toggle verified in the main app: conversation stores dials {model_id, on[]} and the controller passes them as overrides.dials.
- Screenshots in docs/screenshots-v2/brain/.

## Next
- Click through every flow at desktop + narrow, light + dark; fix issues; screenshots in docs/screenshots-v2/brain/.

## Decisions
- Controls mock still throws in this worktree: ui/brain/data.ts falls back to the brain mock's own store only for the mock backend and only on "not built yet" errors.
