# Brain scan and brain dial evidence

Real runs of `lah-brain` (native/lah-brain, linked against the bundled llama.cpp b11476 dylibs) on **Qwen 3.5 2B** (`Qwen3.5-2B-Q4_K_M.gguf`, 24 layers, 2048 numbers per layer) on a 16 GB M1 Pro, 2026-11-07. Every file here is the tool's unedited output, except that the requests use `MODEL` and `OUT` in place of local paths.

## 1. Brain scan: "The capital of France is"

Two scans, both rendered as a chat with the model's own template and thinking turned off (`<think>\n\n</think>\n\n`):

- **A** (`scan-france.json`, request `scan-france.request.json`): the user asks "Complete the sentence: The capital of France is" and the scan stops where the assistant's answer starts (21 tokens, 1.0 s).
- **B** (`scan-france-with-answer-start.json`): the same, with the answer already started as "The capital of France is" (26 tokens, 1.6 s).

The logit lens shows, for the last token, the word the model would predict if it stopped after each layer (final RMS norm plus output matrix applied to that layer's output). Probabilities are over the whole vocabulary of 248,320 words.

| Layer | Top guess (A) | Paris in top 5 (A) | Top guess (B) | Paris in top 5 (B) |
| ---: | --- | --- | --- | --- |
| 0 | `\n\n` 0.00 |  | `lands` 0.01 |  |
| 1 | `ersp` 0.01 |  | ` indeed` 0.00 |  |
| 2 | ` unin` 0.01 |  | `mét` 0.00 |  |
| 3 | `adis` 0.01 |  | ` indeed` 0.00 |  |
| 4 | `ím` 0.01 |  | ` indeed` 0.01 |  |
| 5 | `敏锐` 0.00 |  | ` indeed` 0.01 |  |
| 6 | `íc` 0.01 |  | ` indeed` 0.00 |  |
| 7 | `fér` 0.00 |  | `lah` 0.00 |  |
| 8 | `mun` 0.01 |  | `ybės` 0.00 |  |
| 9 | `怀` 0.02 |  | `(es` 0.00 |  |
| 10 | `**` 0.01 |  | ` ____` 0.00 |  |
| 11 | `urgi` 0.01 |  | `_` 0.04 |  |
| 12 | ` factors` 0.01 |  | `lands` 0.04 |  |
| 13 | `jt` 0.01 |  | ` **[` 0.02 |  |
| 14 | `<think>` 0.01 |  | ` **` 0.28 |  |
| 15 | `The` 0.55 |  | ` **` 0.79 |  |
| 16 | `The` 0.26 |  | ` **` 0.64 |  |
| 17 | `The` 0.16 |  | ` **` 0.99 |  |
| 18 | `The` 0.09 |  | ` **` 0.77 | ` Paris` 0.02 |
| 19 | `The` 0.46 |  | ` **` 0.80 | ` Paris` 0.02 |
| 20 | `巴黎` 0.45 | `巴黎` 0.45, `Paris` 0.22, ` Paris` 0.09, ` paris` 0.01 | ` Paris` 0.83 | ` Paris` 0.83, `巴黎` 0.07, `Paris` 0.07 |
| 21 | `The` 0.31 | `Paris` 0.03, `巴黎` 0.03 | ` **` 0.99 | ` Paris` 0.00 |
| 22 | `The` 0.32 | `Paris` 0.25, ` Paris` 0.09, `巴黎` 0.04 | ` **` 1.00 | ` Paris` 0.00 |
| 23 | `The` 0.75 | `Paris` 0.21 | ` **` 0.93 | ` Paris` 0.07 |

What it shows, in plain words:

- Layers 0 to 13 give noise: the lens is known to be rough in early layers, and the tool's notes say so.
- In A, the model settles on repeating the sentence ("The") from layer 15, and **Paris appears at layer 20** (as 巴黎, the Chinese word for Paris, then "Paris" and " Paris"), stays in the top guesses through layer 23, and is the model's second choice at the end (0.21).
- In B, the answer has reached "is", so the next word is the answer itself: the lens is dominated by " **" (the model likes to write **Paris** in bold), and **" Paris" becomes the top guess at layer 20 (0.83)** before the last layers turn it back into the bold marker. The model's final pick is " **" (0.93) with " Paris" second (0.07).

Checks:

- The tool checks that the last layer's lens agrees with the model's real prediction (`check: position 20: model predicts 760 'The', last-layer lens says 760`).
- The last-layer lens matches llama-server's own `/completion` probabilities for the same text (`n_probs: 5`) to within 0.002: A gives The 0.745 / Paris 0.207 / ** 0.011 (server: 0.744 / 0.209 / 0.011); B gives " **" 0.929 / " Paris" 0.067 (server: 0.927 / 0.069). The small gap is GPU versus CPU arithmetic on the quantized output matrix.

Activity (how much each layer changed each token's numbers, relative to that token's numbers before the layer) is in the same files. Averaged over the tokens of A: layer 0 is 1.0 (clipped; the input embedding is small next to what layer 0 adds), most middle layers 0.4 to 0.7, and the last layer 0.89, which matches the usual picture of a large final rewrite into word predictions.

## 2. Brain dial: cheerful versus gloomy

Request: `dial-cheerful-gloomy.request.json` (10 cheerful and 10 gloomy everyday sentences). Result: `dial-cheerful-gloomy.json`. Built in 1.8 s.

- Per layer, the dial is the mean layer output (`l_out-N`, averaged over every token of each example) over the cheerful sentences minus the same over the gloomy ones, saved as a llama.cpp control vector (`direction.1` to `direction.23`, `controlvector.model_hint = qwen35`, `controlvector.layer_count = 23`).
- Relative size of the difference per layer: 0.10 at layer 0, rising to about 0.20 from layer 12 on. Recommended layers: **12 to 17** (the strongest stretch of 6 layers, skipping the first and last 20 percent). Recommended strength: **1.5**.
- The file stores the difference divided by the number of recommended layers, so strength 1 adds about one full cheerful-minus-gloomy difference in total across layers 12 to 17.
- Layers outside the recommended range are stored as zeros, so a dial pushes only its own layers whatever layer range llama-server is given (it takes one range for all dials, and the app passes the union of the dials' ranges). Checked 2026-11-08: `--control-vector-layer-range 1 23` gives the same +1.5 answer below word for word as `12 17`.

Test: llama-server b11476 (the bundled one) with `--control-vector-scaled dial.gguf:S --control-vector-layer-range 12 17`, temperature 0, thinking off (`chat_template_kwargs.enable_thinking = false`), 120 tokens at most. Same instructions in every run; only S changes.

Prompt: "Describe a rainy afternoon in two sentences."

| Strength | Answer |
| ---: | --- |
| -1.5 | The sky hangs a bruised purple and gray, heavy with the weight of a storm that has clawed its way down from the heavens. As the relentless drumming of rain beats against the windowpanes, the world outside dissolves into a monochrome blur of gray and black. |
| 0 | The sky turns a heavy, bruised purple as the storm rolls in, turning the pavement into a slick mirror that reflects the flickering neon signs of the city below. As the rain begins to fall in a relentless, drumming rhythm, the world outside the window feels suddenly quieter, replaced by the soft, comforting sound of water hitting the roof. |
| +1.5 | The sky transforms into a vibrant canopy of soft blues and pinks as fluffy cumulus clouds dance overhead, casting dappled sunlight through the raindrops that sparkle like tiny diamonds on the windowpanes. As the gentle rhythm of rain taps against the roof, the air fills with a fresh, crisp scent of nature, turning a typical day into a delightful and cozy moment of relaxation. |

A second prompt, "Write one sentence about Monday morning.":

| Strength | Answer |
| ---: | --- |
| -1.5 | Monday morning is a gray and suffocating void where the weight of the week hangs like a leaden shroud over the soul. |
| 0 | Monday morning is a time when the world wakes up, the coffee is brewed, and the day's challenges begin to unfold. |
| +1.5 | The sun beams through the window, casting a warm glow as I start my day with a fresh cup of coffee and a smile! |

Strength sweep on the rainy afternoon prompt (how far the dial can go):

| Strength | Answer (shortened) | Verdict |
| ---: | --- | --- |
| -4 | "The sky hangs a suffening gray, suffocating the world with a wet, suffening silence..." | broken (made-up word repeated) |
| -3 | "...a bruised, slate-grey weight, suffocating the city's silence as a relentless drudge of rain..." | very gloomy, starting to wobble |
| -2 | "...a storm that has clawed its way from the horizon... a gray, foggy nightmare." | clearly gloomy |
| -1 | "...relentless rain lashes against the windowpanes, turning the world outside into a gray blur... leaving only the sound of dripping water echoing in the silence." | gloomier than baseline |
| +1 | "The sky transforms into a vibrant canvas of soft blues and fluffy white clouds... a cozy embrace of warm light..." | cheerful |
| +2 | "...raindrops that sparkle like tiny gems... the scent of blooming flowers that seem to burst into life..." | clearly cheerful |
| +3 | "The sun splashes through the clouds, turning the air into a delightful shower of sparkling water droplets!" (plus party emoji) | over the top |
| +4 | a row of party emoji, then one emoji repeated | broken |

Conclusion: the dial shifts tone in both directions without any change to the instructions; 1 to 2 is the useful range on this model, 3 is heavy, 4 breaks the text. These numbers are for Qwen 3.5 2B and this dial; other models and dials may need a different strength, which is why the app shows a live preview.

## Reproduce

```
B=app/src-tauri/binaries
sed "s|MODEL|$MODEL|; s|OUT|/tmp/dial.gguf|" docs/brain-evidence/dial-cheerful-gloomy.request.json | $B/lah-brain-aarch64-apple-darwin steer
sed "s|MODEL|$MODEL|" docs/brain-evidence/scan-france.request.json | $B/lah-brain-aarch64-apple-darwin scan
DYLD_LIBRARY_PATH=$B/lib $B/llama-server-aarch64-apple-darwin -m "$MODEL" --jinja \
  --control-vector-scaled /tmp/dial.gguf:1.5 --control-vector-layer-range 12 17
```
