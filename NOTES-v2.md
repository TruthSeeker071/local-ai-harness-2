# v2/engine progress notes

Scope: engine side of the X-ray (client.rs, sampling.rs, tests/engine_v2_*.rs).

## Done
- client.rs: sampling dials + logprobs in chat, chat_stream, chat_json bodies; per-token
  confidence parsing (plain and streamed); chat_stream_tokens; tokenize; apply_template;
  complete_raw (streamed /completion with n_probs). Unit tests for bodies and parsing,
  including streams split at every byte boundary. (WIP commits 3a59d0d, a560c9c)
- tests/engine_v2_xray.rs: live tests (confidence, streaming, thinking, tokenize,
  template, branch, seed, top_k 1, length dial) plus an ignored overhead measurement. (bf881f9)
- Reviewed after interruption: 27 engine unit tests pass; clippy clean on owned files.
- Live tests pass (3 of 3, plus the ignored measurement) on Homebrew llama-server 0.6.0
  build 11429 and on the bundled target/debug/llama-server build 11476
  (LAH_LLAMA_SERVER=target/debug/llama-server).
- Overhead measurement now interleaves runs across setups (drift-free).

## Next
- Nothing left in scope. Possible follow-ups: measure overhead on the 9B model.

## Measurements (M1 Pro 16 GB, Qwen 3.5 2B Q4_K_M, 256 tokens, greedy, median of 7 interleaved)
- off 74.5 tok/s; top 1: 69.7 (-6.5%); top 5: 70.3 (-5.7%); top 20: 69.9 (-6.1%);
  streamed off 74.3; streamed top 5: 70.3 (-5.7%). So: about 6% slower, independent of
  how many alternatives and of streaming. (Non-interleaved runs were noisy, 0 to 9%.)

## Decisions and findings
- Probability is exp(logprob) of the model's own distribution (post_sampling_probs off).
- `top_logprobs: Some(0)` sends 1 (server sends nothing for 0) and drops the alternatives.
- Thinking on (probed with curl on both builds, "12 times 3", 114 tokens): non-streamed
  logprobs cover every generated token: 109 thinking, `</think>`, "\n\n", "3", "6", end of turn.
  The client keeps only the tokens that spell `content` (aligned to the last place it appears).
  Streamed: tokens ride on the chunk they produced (109 on reasoning chunks, 2 on content
  chunks); `</think>`, the blank line and end of turn get no chunk. The client drops
  reasoning-chunk tokens; tokens of text-less chunks wait for the next content chunk.
- Held-back text (possible stop words, split UTF-8 characters) is given back to the
  holding tokens when their own bytes are known; otherwise merged, with the held part
  prefixed onto each alternative.
