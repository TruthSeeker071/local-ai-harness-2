# Version 2 usability review (persona: non-technical Mac user)

Notes file for the UX review task. No code changes, notes only.

## Done
- Read docs/V2_DESIGN.md. vite on 127.0.0.1:1431 (mock backend), built-in browser at 1280x820 light, then 390x844 dark.
- First launch (setup, chat empty state), first question, X-ray: all five tabs, rewrite from a word, brain scan.
- Controls: speed priority 2, preview, save, next message; own rule and rule tester; pin for coding (too-big model, then 9B); creativity to 2; choice wheel spin.
- Assistant: blank, instructions, 2 examples, new memory note, saved, Try it, used in chat; X-ray shows labeled parts.
- Brain dial: wizard from "Cheerful vs Gloomy", build, three-strength test. Chat "Brain dials" panel. Compare A vs B with the dial.
- History: undo "Set Speed", export (download intercepted in the page so no file was written), Reset everything, undo of one reset part.
- Narrow (390 px) dark: chat, sidebar, X-ray word by word, Controls. No horizontal page scroll. Keyboard: X-ray tabs move with arrows, focus stays in the drawer, Escape closes, word pieces are one tab stop.
- Real-app snapshot docs/screenshots-v2/app/app-e2e-xray-answer.png reviewed. Read code to confirm three findings (scan prompt, dial undo, preview).
- Stopped vite, closed the browser tab.

## Next
- Nothing left in this review. Import was not clicked (native file chooser); judged from the mock screenshot and code.

## Findings (most severe first)
1. Brain scan does not scan what the model read for the answer. ScanChat (crates/harness-core/src/xray.rs) holds only the user's message; v2_brain.rs:110 builds it. Mock shows 19 word pieces vs 93 in "What it was told", 58% vs 56% for "The". Explainer says "The text is scanned as the model sees it". With an assistant, memory or a dial, the scan is of a different prompt.
2. Speed preview overpromises. "With your changes, 1 of 4 sample messages would use a different model" and "Qwen 3.5 4B (not downloaded yet) Different". After Save the greeting was still answered by Qwen 3.5 9B. Only "Show details" says "Until it is, Qwen 3.5 9B answers." After saving, NOW also says Qwen 3.5 4B. No download offer.
3. Undo after "Delete dial" (code reading): delete_dial removes dials/<id>.gguf, the change log keeps an Undo, undo restores the entry without the file; respond then skips it with a note only visible in the X-ray.
4. Reset everything writes 6 separate history entries; the dialog says "you can undo this" but there is no single undo.
5. Word by word, Side by side and the scan word list show raw Markdown: "**Paris**", "Word 6: "**"". Scan list calls pieces "Word 3: "Everyth"".
6. Scan headline "After [blank line], its answer "The" settles from layer 20 of 32." leads with a chat marker. Default moment is the first word, not the interesting one.
7. "What it was told": "this text is everything it knew when it wrote the answer" ignores training.
8. How it decided: "Fits in memory 1.00 ignored" (headroom at priority 0) reads as "fit is ignored"; priority line says "memory headroom x0"; help says marks are 0 to 1 but shows "1.03 (bonus)"; "weight" never explained. Summary "the only model here that can do everyday chat right now (6 others ruled out)" when the others are just not downloaded.
9. Pin selects offer "(too big for this Mac)" and "(not downloaded)" models with no inline warning.
10. Speed units: chip "20 tok/s", sidebar "21 tok/s", X-ray "21 word pieces a second", Models "16 words a second", preview "21 tokens a second"; "Longest answer (max tokens)".
11. Stale section name: X-ray says "Controls (Answer style, Think first)" and "Controls under Answer style"; the section is "How it writes" (xray/thinking.ts:36, xray/explain.ts:98).
12. Compare answers have no X-ray (design says answers and X-rays together); results appear below the fold.
13. Duplicate dial names: the template pre-fills "Cheerful"; three identical "Cheerful" rows in chat panel, Compare, History.
14. No-assistant naming: "Default: no assistant" (chat), "Plain assistant" (gallery), "Default assistant" (Compare). Chat chip does not say which assistant answered. Try it has no X-ray link.
15. Rewrite view: the user's forced word "A" shows as "Guessing, 20% chance" with no "you chose this".
16. First launch: "The app picks the model for every message, so there is nothing to choose"; the empty chat never mentions the X-ray. "The settings from version 1 live here" in Controls.
17. Small: "Q4_K_M" and "stack" in plain lines; "<think></think>" unexplained in raw text; wheel labels upside down on the lower half; X-ray drawer and screens lag about 1 s; X-ray reopens on the last tab (Brain scan) for a new answer; narrow X-ray tab bar hides "Brain scan" off to the right; "Bullet points answers"; History details show raw JSON; X-ray step 7 "focus 0.8" vs Controls "Automatic (0.95)" (mock; real trace not checked).
- Mock-only: wheel next words for "Once upon a time, there was a" are "the, a, to"; answers ignore assistants; memory notes are pre-seeded.

## Delights
- Plain "word pieces"; "It measures numbers, not thoughts or feelings"; "does not read thoughts"; thinking notes "are not a recording of its inner workings".
- Rewrite keeps both versions side by side and lets you pick which the chat shows.
- Change list before Save with per-item Undo; History in plain words with Undo and Redo; drafts survive leaving Controls (sidebar dot).
- Rule tester: "Counts as: Coding. Signs: your rule: mentions "Excel"".
- Choice wheel spin sentence; dial test with three answers on the same seed; Compare "What differed".
- Keyboard and narrow layout work.
