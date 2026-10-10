# Picker eval (phase 4): does a router model beat the rules?

Phase 4 done-when: "picks beat rules-only on your own test set of real requests." This file has the method, every number, and the decision. Short answer: **a router does improve the picks (the 9B by a lot), but no router setting did so within the latency budget, so the default stays rules only (`RouterChoice::Off`).**

## The set

`crates/harness-core/tests/eval/requests.jsonl`: 160 requests in 6 task kinds, with attachments described by kind and size (`text_chars`) and earlier-conversation size (`history_tokens`). They include hard cases on purpose: coding words in everyday senses, "research" phrasing for one fact, attachments unrelated to the question, long code pastes, other languages (Spanish, French, German, Chinese).

Two labelers labeled it independently (`labels_b.jsonl` is the second pass). They agreed on the task for 158 of 160 lines and on task and splittable flag for 157. `agreed` marks those 157. **Headline numbers use agreed lines only**; every table also has all lines.

Split, fixed before any tuning: **dev** = ids whose number is divisible by 3, **test** = the rest.

| Split | Lines | Agreed | chat | code | long_document | reasoning | research | vision | splittable |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| dev | 53 | 51 | 11 | 10 | 9 | 8 | 10 | 5 | 11 |
| test | 107 | 106 | 34 | 25 | 11 | 12 | 15 | 10 | 12 |

The two splits are not alike (test has three times the share of chat), and they are small: one test line is 0.94 points.

## Metrics

- **Task %**: classified task equals the gold task. **Macro F1**: mean F1 over the task kinds present.
- **Split %**: splittable flag equals the gold flag.
- **Pick mac-16gb % / mac-32gb %** (the one that matters): the model the picker chooses from the predicted classification is the model it chooses from the gold classification. Simulated profiles, plugged in, nominal thermal, downloads allowed, curated models only, no feedback, nothing installed (the phase 1 acceptance setup). The gold classification keeps the rules' reading of the inputs (images, context size) and swaps in the gold task and splittable flag.
- **Router calls %**: share of requests sent to the router. **Mean ms**: mean router latency per call (failed calls included). **Added ms**: router time added to an average request = calls % x mean ms. **Errors**: calls that failed or timed out (the rules result is used then).

## Methods

- **Rules only**: `picker::rules`, before (commit 28783b6) and after the dev fixes below.
- **Rules + loaded-model router below threshold T**: `LoadedModelRouter`, the app's default router choice until now. `harness eval` loads the model in llama-server (one slot, 8192 context, Q4_K_M, thinking off), greedy, schema-forced JSON, 8 s timeout. The router answers only when the rules' confidence is below T. Measured with **qwen3.5-9b** (the 16 GB default) and **qwen3.5-2b** (the 8 GB class).
- **Router always**: the same router on every request (T = 2).
- Thresholds are tuned on dev only: every threshold between two neighboring rule confidences is scored from one router pass, and `harness eval` reports the best one (mean pick agreement, then task accuracy, then fewer calls) and the best one that adds at most 1,000 ms per request (`eval::LATENCY_BUDGET_MS`).
- Not measured live: **Apple's on-device model** (Apple Intelligence is turned off on this Mac; `harness eval --router apple` stops with "Apple Intelligence is turned off in System Settings") and **Arch-Router** (never downloaded automatically because of its license; `harness eval --router arch` stops and says how to get it). Both are tested with fake helpers and servers.

Commands (from the repo root; the router runs need llama-server and the models installed):

```
harness eval --split dev --errors                                   # rules only, with the dev mistakes
harness eval --split dev --router loaded --router-model qwen3.5-9b  # sweep thresholds on dev
harness eval --split test --router loaded --router-model qwen3.5-9b --threshold 0.575
harness eval --split test --router loaded --router-model qwen3.5-9b --threshold 2   # router always
```

`--split test` refuses `--errors` and requires `--threshold`, so the test split cannot be used for tuning by accident.

## Dev work (dev split only)

**Rule fixes** (each with a unit test in `tests/picker_rules.rs`), from the dev mistakes of the rules:

- Programming words the rules missed: `localStorage`, `sessionStorage`, JWT, cron and crontab, shell one-liners and commands.
- Counting problems are reasoning: "how many ways / combinations / arrangements", combinatorics, permutations.
- "lit review" is a research ask.
- Ranking several attached files, or going through them one by one, is a compare ask, so with 3 or more files it is research.
- A greeting word counts as small talk only in a message of at most 12 words ("ok, based on the report above, write a summary" is not small talk).
- A short follow-up on a long conversation (input plus history over 24k tokens) is a long_document task.
- Confidence: a signal-free message of 9 to 25 words was "chat, 0.9"; it is now "chat, 0.55", because many real asks the rules cannot read (other languages, unlisted words) look like that. This changes no rules-only result; it lets a router see them.

**Router prompt** (`ROUTER_SYSTEM` in `picker/router.rs`, also used by the Apple helper), router always on dev:

| Prompt | 9B task % | 9B pick 16 / 32 GB % | 9B errors | 2B task % | 2B pick 16 / 32 GB % |
| --- | --- | --- | --- | --- | --- |
| v0 (the phase 3 prompt) | 92.2 | 94.1 / 92.2 | 4 | not run | |
| v1: software questions are code; only research is splittable | 94.1 | 98.0 / 98.0 | 5 | 66.7 | 90.2 / 78.4 |
| v2 (kept): attachments named, one line per field, "false for every other task kind" | 100.0 | 100.0 / 100.0 | 0 | 68.6 | 90.2 / 74.5 |

The 9B mistakes under v0 were software questions answered as chat (JWT storage, a docker exit code, a cron expression) and reasoning answers marked splittable. Since only research ever runs as a team (`agents::plan_team`) and the rules mark only research splittable, `classification_from_answer` now ignores the router's splittable flag for other task kinds. The v1 and v2 9B errors are timeouts while other processes loaded the machine; v1 to v2 for the 9B is therefore partly load, not prompt. 100% on dev is overfitting to dev, as the test numbers show.

### Dev results (final rules and prompt), agreed lines

| Method | n | Task % | Macro F1 | Split % | Pick 16 GB % | Pick 32 GB % | Calls % | Mean ms | Added ms | Errors |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Rules only, before fixes | 51 | 68.6 | 0.728 | 90.2 | 92.2 | 86.3 | 0 | | 0 | 0 |
| Rules only, after fixes | 51 | 82.4 | 0.838 | 94.1 | 98.0 | 94.1 | 0 | | 0 | 0 |
| 9B below 0.525 | 51 | 86.3 | 0.875 | 94.1 | 98.0 | 94.1 | 3.9 | 3059 | 120 | 0 |
| 9B below 0.575 | 51 | 94.1 | 0.940 | 100.0 | 98.0 | 94.1 | 21.6 | 2833 | 611 | 0 |
| 9B below 0.675 | 51 | 96.1 | 0.958 | 100.0 | 100.0 | 96.1 | 52.9 | 2953 | 1563 | 0 |
| 9B below 0.935 | 51 | 98.0 | 0.977 | 100.0 | 100.0 | 98.0 | 88.2 | 3003 | 2650 | 0 |
| 9B always | 51 | 100.0 | 1.000 | 100.0 | 100.0 | 100.0 | 100 | 3018 | 3018 | 0 |
| 2B below 0.525 | 51 | 86.3 | 0.875 | 94.1 | 98.0 | 94.1 | 3.9 | 778 | 31 | 0 |
| 2B below 0.575 | 51 | 92.2 | 0.922 | 94.1 | 98.0 | 92.2 | 21.6 | 782 | 169 | 0 |
| 2B below 0.675 | 51 | 86.3 | 0.872 | 86.3 | 96.1 | 88.2 | 52.9 | 786 | 416 | 0 |
| 2B always | 51 | 68.6 | 0.705 | 80.4 | 90.2 | 74.5 | 100 | 816 | 816 | 0 |

(Rows at 0.625, 0.775 and 0.875 are in the `harness eval` output; they add nothing new. All dev lines give the same picture.)

Tuned on dev:

- 9B: best overall **always** (T = 2); best within 1,000 ms **0.575** (any T in (0.55, 0.6] behaves the same).
- 2B: best overall and within budget **0.525**. The 2B is a poor sorter: it calls many requests chat (software questions, image questions, long documents) and rarely marks research splittable, so every larger threshold makes the picks worse.

## Decision rule (written down before the first test run)

A router setting becomes the default only if, on the test split's agreed lines:

1. its mean pick agreement over mac-16gb and mac-32gb is higher than rules only (after the fixes),
2. neither profile is lower than rules only, and
3. its added router time per request is at most 1,000 ms.

If several qualify, the highest mean pick agreement wins. Otherwise the default is rules only.

## Test results (run once), agreed lines

| Method | n | Task % | Macro F1 | Split % | Pick 16 GB % | Pick 32 GB % | Calls % | Mean ms | Added ms | Errors |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Rules only, before fixes | 106 | 65.1 | 0.649 | 89.6 | 87.7 | 85.8 | 0 | | 0 | 0 |
| Rules only, after fixes | 106 | 65.1 | 0.649 | 89.6 | 87.7 | 85.8 | 0 | | 0 | 0 |
| 9B below 0.575, first run | 106 | 74.5 | 0.779 | 92.5 | 87.7 | 85.8 | 36.8 | 4544 | 1672 | 10 |
| 9B below 0.575, rerun | 106 | 82.1 | 0.846 | 91.5 | 90.6 | 88.7 | 36.8 | 2871 | 1056 | 0 |
| 9B always | 106 | 92.5 | 0.914 | 97.2 | 99.1 | 97.2 | 100 | 3103 | 3103 | 0 |
| 2B below 0.525 | 106 | 69.8 | 0.716 | 89.6 | 87.7 | 85.8 | 6.6 | 2379 | 157 | 0 |
| 2B always | 106 | 77.4 | 0.761 | 88.7 | 90.6 | 81.1 | 100 | 1184 | 1184 | 0 |

All lines (107) give the same picture: rules only 64.5% task, picks 87.9 / 86.0; 9B always 92.5%, 99.1 / 97.2; 9B below 0.575 (rerun) 81.3%, 90.7 / 88.8, 1,046 ms added.

The first 9B-below-0.575 run overlapped a burst of work from other processes (load average 28): 10 of its 39 router calls hit the 8 s timeout and fell back to the rules. The same setting was run once more right after (load average about 7, no timeouts); the router's answers are deterministic (greedy), so the rerun only recovers the timed-out calls. Both runs are shown. No setting, prompt or rule was changed after the test runs.

## Decision

**Rules only stays the default** (`HarnessConfig::default().router = RouterChoice::Off`, and `"off"` in the app's settings defaults). The default threshold stays 0.6, inside the dev-tuned range for the 9B, for users who turn a router on in Settings.

- 9B always: by far the best picks (+11.4 points mean over the two profiles, 92.5% task accuracy against 65.1%), but it adds about 3.1 s to every message. Fails condition 3.
- 9B below 0.575: better picks on both profiles (+2.9 points mean) and 82.1% task accuracy, but it adds 1,056 ms per request in the clean run (1,672 ms in the first). Fails condition 3, narrowly. It calls the router on 37% of test requests against 22% on dev.
- 2B below 0.525: cheap (157 ms) but the same picks as the rules. Fails condition 1.
- 2B always: worse on 32 GB than the rules. Fails conditions 2 and 3.

So phase 4's "picks beat rules-only" holds for the 9B router, but only at a latency cost this rule calls too big; the shipped default does not take it.

## Caveats

- **Latency was measured on a busy machine** (16 GB M1 Pro with other agents building and running models; load averages 5 to 28, swap in use). The llama-server log shows the 9B decoding at about 6 to 11 tokens per second during these runs, and the router answer is about 40 tokens, so decoding is most of each call. An idle-machine speed was not measured. The 9B below 0.575 might fit the budget on an idle Mac, but that is a guess, so the decision does not use it.
- **The dev fixes did not generalize**: the rule fixes moved dev from 68.6% to 82.4% task accuracy and changed nothing on test (every metric identical). They were mostly vocabulary seen on dev. The router prompt went from 100% on dev to 92.5% on test.
- **The loaded-model router uses whatever model is loaded.** On a 16 GB Mac a coding request loads gpt-oss-20b, which then sorts the next unclear message; only qwen3.5-9b and qwen3.5-2b were measured. On the first message nothing is loaded and the rules decide.
- **Small set**: 106 test lines; differences of 1 to 3 points are one to three requests.
- **Pick agreement depends on the catalog**: on mac-16gb most tasks pick qwen3.5-9b, so many classification mistakes do not change the model there.
- **Not measured**: Apple's on-device model (unavailable here) and Arch-Router (not downloaded). Both are faster than a 9B by design and are the obvious next candidates: `harness eval --router apple` or `--router arch` on a Mac that has them, with the same decision rule.
