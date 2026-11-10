# Version 2 usability review (persona: non-technical Mac user)

Notes file for the UX review task. No code changes, notes only.

## Done
- Read docs/V2_DESIGN.md. vite on 127.0.0.1:1431 (mock backend), built-in browser at 1280x820, light.
- First launch (setup, chat empty state), first question, X-ray: all five tabs, rewrite from a word, brain scan.

## Next
- Controls (priorities to speed, own rule, pin for coding, creativity, choice wheel), assistant, brain dial, compare, history undo, export, reset. Then narrow, dark, keyboard, data loss.

## Findings so far (raw, sorted at the end)
- Brain scan scans only the user's message (ScanChat has no system prompt, memory, assistant, history, dials): 19 pieces vs 93 in "What it was told", 58% vs 56% for "The". Explainer says "The text is scanned as the model sees it". Real code: crates/harness-core/src/xray.rs ScanChat, v2_brain.rs:110.
- Scan headline "After [blank line], its answer "The" settles from layer 20 of 32." leads with a chat marker.
- Default scan moment is the first word ("The"), not an interesting word like "Paris".
- Word by word, Side by side and the scan word list show raw Markdown: "**Paris**", Word 6: "**".
- "What it was told": "this text is everything it knew when it wrote the answer" ignores what the model learned in training.
- How it decided: "Fits in memory ... ignored" (the headroom factor at priority 0) reads as "the app ignores whether it fits". Priority line calls it "memory headroom x0"; help says marks are 0 to 1 but "Already downloaded 1.03 (bonus)"; "weight" column never explained.
- Summary "the only model here that can do everyday chat right now (6 others ruled out)": others are just not downloaded.
- Jargon in plain lines: "tok/s" (chat chip, sidebar "Measured speed"), "Q4_K_M" (step 7), "stack", "<think></think>" in raw text unexplained.
- First launch: setup says "The app picks the model for every message, so there is nothing to choose" (v2 is about choosing); chat empty state never mentions the X-ray.
- X-ray drawer opens after a visible lag (about 1 s+).
- Delights: tabs keyboard-navigable with arrows; plain "word pieces"; "measures numbers, not thoughts or feelings"; rewrite keeps both versions side by side; honest logit lens explainer.
