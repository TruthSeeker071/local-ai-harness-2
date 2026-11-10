# Version 2 usability review (persona: non-technical Mac user)

Notes file for the UX review task. No code changes, notes only.

## Done
- Read docs/V2_DESIGN.md. vite on 127.0.0.1:1431 (mock backend), built-in browser at 1280x820, light.
- First launch (setup, chat empty state), first question, X-ray: all five tabs, rewrite from a word, brain scan.
- Controls: speed priority 2, preview, save, next message; own rule and rule tester; pin for coding (too-big model, then 9B); creativity to 2; choice wheel spin.
- Assistant: blank, instructions, 2 examples, new memory note, saved, Try it, used in chat; X-ray shows labeled parts.

## Next
- Brain dial, compare, history undo, export, reset. Then narrow, dark, keyboard, data loss.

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
- Speed preview overpromises: "With your changes, 1 of 4 sample messages would use a different model" and "Qwen 3.5 4B (not downloaded yet) Different". After Save the greeting was answered by Qwen 3.5 9B. Only "Show details" says "Until it is, Qwen 3.5 9B answers." After saving, the NOW column also says Qwen 3.5 4B (not downloaded yet). No download offer.
- Pin select offers "too big for this Mac" and "not downloaded" models with no inline warning; only the preview details say the pin is ignored.
- Speed units for one model: chat chip "20 tok/s", sidebar "21 tok/s", X-ray "21 word pieces a second", Controls models "16 words a second", preview details "21 tokens a second". "Longest answer (max tokens)" vs "word pieces".
- X-ray step 7 "Settings: creativity 0.7, focus 0.8" while Controls shows Focus "Automatic (0.95)" (seen in mock; real trace not checked).
- Choice wheel: creativity at 2 still shows Paris 100% on the default sentence (focus and min-p cut the rest). Correct, but the first sentence hides the effect. Labels on the lower half of the wheel are upside down.
- Mock wheel next words for "Once upon a time, there was a" are "the, a, to, and" (mock only; the real app asks the model).
- Leaving Controls with unsaved changes: no prompt, but drafts are kept and a dot shows in the sidebar (good).
- Assistant chooser says "Default: no assistant", gallery says "Plain assistant". The chat answer chip does not say which assistant answered. Try it has no X-ray link and no "compare with no assistant".
- Two brain dials both called "Cheerful" (mock seed) show as two identical "Use Cheerful" rows in the assistant editor.
- Grammar on assistant cards: "Bullet points answers", "Any shape answers".
- Controls, App settings: "The settings from version 1 live here" (persona does not know version 1).
- Delights: tabs keyboard-navigable with arrows; plain "word pieces"; "measures numbers, not thoughts or feelings"; rewrite keeps both versions side by side; honest logit lens explainer; plain change list before Save with per-item Undo; rule tester ("Counts as: Coding. Signs: your rule: mentions Excel"); wheel spin result sentence; pinned-but-unusable explained in details; assistant parts labeled with sizes.
