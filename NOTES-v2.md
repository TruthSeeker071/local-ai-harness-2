# v2/engine progress notes

Scope: engine side of the X-ray (client.rs, sampling.rs, tests/engine_v2_*.rs).

## Done
- client.rs: sampling dials + logprobs in chat, chat_stream, chat_json bodies; per-token
  confidence parsing (plain and streamed); chat_stream_tokens; tokenize; apply_template;
  complete_raw (streamed /completion with n_probs). Unit tests for bodies and parsing,
  including streams split at every byte boundary. (WIP commits 3a59d0d, a560c9c)
- tests/engine_v2_xray.rs: live tests (confidence, streaming, thinking, tokenize,
  template, branch, seed, top_k 1, length dial) plus an ignored overhead measurement. (bf881f9)
- Reviewed after interruption: 27 engine unit tests pass.

## Next
- Run live tests on Homebrew llama-server 0.6.0 (build 11429) and the bundled
  target/debug/llama-server (build 11476, via LAH_LLAMA_SERVER).
- Measure logprob overhead on decode speed.

## Decisions and findings
- Probability is exp(logprob) of the model's own distribution (post_sampling_probs off).
- `top_logprobs: Some(0)` sends 1 (server sends nothing for 0) and drops the alternatives.
- Thinking on: non-streamed logprobs cover thinking + `</think>` + answer; the client keeps
  only the tokens that spell `content` (aligned to the last place it appears).
  Streamed: tokens of reasoning chunks are dropped, tokens of text-less chunks wait.
- Held-back text (possible stop words, split UTF-8 characters) is given back to the
  holding tokens when their own bytes are known; otherwise merged, with the held part
  prefixed onto each alternative.
