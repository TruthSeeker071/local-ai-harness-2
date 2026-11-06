# Local AI Harness 2: design

Version 2 is a glass-box local AI. Version 1 decided everything for the user and explained the decision in a popover. Version 2 keeps the same engine and the same automatic picking, and adds two things for people with no engineering background:

1. **X-ray:** see what is happening under the hood, from the app's decisions down to the model's insides, in plain words first and numbers on request.
2. **Controls:** change any of it, safely, with a live preview, a plain-language change history, undo and reset.

The user's own words: "a brain scan or x-ray capability into the inner working of the AI, and the capacity to modify it."

Version 2 lives in its own folder (`~/Desktop/all/local-ai-harness-2`), has its own app identity (`com.localaiharness.v2`, "Local AI Harness 2", CLI `harness2`) and its own data folder. It reuses version 1's model files (`paths::models_dir()`). Version 1 is never modified.

## Principles

- **Plain words first.** Every screen leads with one sentence a non-engineer understands. Numbers, raw prompts and tensors sit one click deeper ("Show details").
- **Honest instruments.** Every visualization says what it measures and what it does not. Example: the brain scan shows how strongly each layer changes its internal state and what the model would say if it stopped at that layer; it is not a map of "thoughts" or feelings. No overclaiming.
- **Every control previews before it applies.** Sliders show what would change ("with these priorities, a coding question on this Mac would use Qwen 3.6 27B instead of Qwen 3.5 9B").
- **Nothing is irreversible.** Every change is logged in plain words with undo; every section has "reset to default"; settings export and import as files.
- **Safe by default.** New powers (steering, tools) keep version 1's safety model; risky tool use still asks; imported settings are validated and shown before applying.

## The X-ray: five layers of insight (per answer)

Opened from any answer ("X-ray this answer").

| Layer | Question it answers | Source |
| --- | --- | --- |
| 1. How it decided | Which model, why, what else was considered, how memory was used, solo or team | `trace::Trace` steps + `Scoreboard` + `MemoryXray` (from the picker, memory math, team plan) |
| 2. What it was told | The exact text the model received, in labeled parts (your instructions, the assistant's personality, memory notes, examples, earlier messages, files, your message), each with its size in tokens, and how full the working memory (context) was | `trace::PromptXray`, built by the prompt builder; token counts from llama-server `/tokenize` |
| 3. Its thinking | The model's thinking text (when thinking was on) | `reasoning_content` from llama-server |
| 4. Word by word | How sure the model was of each word, and the words it almost chose. Click a word, pick another, and rewrite the answer from there ("branch") | `logprobs` + `top_logprobs` from llama-server; branch via `/apply-template` + `/completion` with the answer prefix |
| 5. Brain scan (experimental) | For a chosen word: how much each layer changed the model's internal state, and at each layer what word the model would have predicted if it stopped there ("logit lens") | `lah-brain scan` (native tool on libllama; eval callback on `l_out-N` tensors; logit lens through `output_norm` and the output matrix) |

## Controls: what a person can change

| Area | What it changes | Mechanism |
| --- | --- | --- |
| Priorities | How much the picker cares about quality, speed, battery life and memory headroom (sliders, 0 to 2, default 1) | Exponents on the picker's score factors (`controls::Priorities`) |
| Task rules | "When my message mentions X, treat it as Y" | `controls::TaskRule`, applied before the built-in rules, recorded as signals |
| Models | Pin a model per task, block models, keep or skip auto-pick | `controls::ModelPrefs` |
| Answer style dials | Creativity (temperature), focus (top-p), variety (top-k, min-p), repetition, answer length, think first (on/off/auto), fixed seed | `engine::SamplingParams` sent with every request |
| Assistants | Named personalities: instructions, tone, memory notes, teach-by-example pairs, answer format, their own dials, their own brain dials, optional model pin | `controls::Assistant`, assembled by the prompt builder |
| Memory | Facts the AI should always know about you (on/off each) | `controls::MemoryNote`, injected as a labeled prompt part |
| Brain dials (steering) | Push the model's internal state toward a concept you define from examples ("more like these, less like those"), with a strength slider | Control vectors built by `lah-brain steer` (mean difference of layer outputs), loaded with llama-server `--control-vector-scaled` |
| Tools and safety | Per tool: always ask, allow, never; ask before any web fetch once files were read in that task (closes version 1's open exfiltration path) | `controls::ToolPolicies` applied in `ToolRegistry::call_checked` |
| Teams | When to use helper agents, how many at most | `controls::TeamPrefs` |

## Labs

- **Compare:** the same message with two setups (model, assistant, dials, brain dials) side by side, answers and X-rays together. Runs one after the other on 16 GB Macs.
- **Choice wheel:** an interactive demo on the real next-word probabilities of a sample sentence, showing how creativity and focus reshape them.

## Architecture additions

```
crates/harness-core/src/
  trace.rs        Trace, steps, Scoreboard, MemoryXray, PromptXray, TokenXray, EngineXray
  controls.rs     Controls (all user settings above), knob registry, load/save, change log, undo, reset, export/import
  prompt.rs       prompt builder: assistant + memory + examples + format + history + files + user, with labeled parts
  xray.rs         wrapper around the native lah-brain tool: brain scan and steering-vector builds
  engine/sampling.rs  SamplingParams, TokenInfo, TokenAlt; client gains logprobs, tokenize, apply_template, complete_raw
native/lah-brain/  C++ tool on libllama (scan, steer), built by scripts/build-brain.sh, bundled as a sidecar
app/src/ui/xray/        X-ray drawer (decision, prompt, thinking, words, brain scan)
app/src/ui/controls/    priorities, rules, models, answer style, tools, teams, choice wheel
app/src/ui/assistants/  assistant gallery and editor
app/src/ui/brain/       brain dials (create, test, use)
app/src/ui/compare/     compare lab
app/src/ui/history/     change history with undo, reset, export, import
```

Data in the version 2 data folder: `controls.json` (all controls, with its change log), `dials/<id>.gguf` (steering vectors), `conversations/`, `logs/`, `feedback.json`.

## Verified facts this design rests on (16 GB M1 Pro, llama.cpp build 11429/11476)

- `logprobs: true, top_logprobs: N` on `/v1/chat/completions` returns per-token log probability and the top N alternatives (tested on Qwen 3.5 2B: " France" at -0.007, alternatives " **", " the").
- `/tokenize` with `with_pieces` returns the token pieces ("Un|belie|vably").
- `/apply-template` renders the chat template; `/completion` with that prompt plus an answer prefix continues from the prefix, with `n_probs` alternatives (tested: prefix "My favorite fruit is the" continued " **apple**...").
- `llama-eval-callback` exposes `l_out-N` (the residual stream after layer N, `{n_embd, n_tokens}` f32) for every layer of Qwen 3.5 2B (24 layers, n_embd 2048). libllama's `cb_eval` gives the same data to our own tool. Homebrew ships `llama.h` and `libllama`.
- llama.cpp's Qwen 3.5 graph applies control vectors at every layer (`cur = build_cvec(cur, il)` right before `l_out`, src/models/qwen35.cpp line 199), and llama-server loads them with `--control-vector-scaled FILE:SCALE` and `--control-vector-layer-range`. `llama_set_adapter_cvec` exists in llama.h.
- Permanent retraining (llama-finetune does full fine-tuning) is too heavy for a 16 GB Mac and is out of scope; steering, instructions, memory and examples are the modification tools.

## Acceptance (version 2 done-when)

1. A non-technical tester can answer, from the X-ray alone: which model answered, why, what else was considered, what exact text the model saw, and how sure it was of its first word.
2. Changing the quality/speed priorities shows a live preview of different picks before saving, and the next message follows it.
3. A user-made assistant (instructions + memory + 2 examples) visibly changes answers, and its parts appear labeled in "What it was told".
4. Word by word: clicking a word shows real alternatives with probabilities; choosing one rewrites the answer from that point.
5. Brain scan: on Qwen 3.5 2B, for "The capital of France is", the logit lens shows " Paris" emerging in later layers, with an honest explainer.
6. Brain dials: a dial built from examples (for example cheerful versus gloomy) changes the tone of answers at positive strength and the opposite at negative strength, compared side by side, without changing any instructions.
7. Tool policy "ask before web fetch after reading files" is on by default and enforced.
8. Every change appears in the change history in plain words and can be undone; reset and export/import work.
9. Version 1 still builds and runs unchanged; version 2 never writes to version 1's data folder (it only reads its models).
