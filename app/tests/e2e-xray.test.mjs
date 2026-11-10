// The X-ray part of the E2E result (ui/e2e.ts). Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";
import { ALL_STEPS, e2eXray } from "../src/ui/e2e.ts";

test("the E2E X-ray summary says whether all nine steps and word confidences arrived", () => {
  const none = e2eXray(null, 0);
  assert.equal(none.trace_event, false);
  assert.equal(none.all_steps, false);
  assert.equal(none.confidences, false);

  const trace = {
    steps: ALL_STEPS.map((kind) => ({ kind })),
    tokens: { top_n: 5, tokens: [{ text: " ", prob: 1, logprob: 0, alternatives: [] }, { text: "Hello", prob: 0.82, logprob: -0.2, alternatives: [] }] },
    engine: { model_id: "qwen3.5-2b" },
    prompt: { parts: [{ label: "Your message" }] },
  };
  const ok = e2eXray(trace, 9);
  assert.equal(ALL_STEPS.length, 9);
  assert.equal(ok.all_steps, true);
  assert.equal(ok.confidences, true);
  assert.deepEqual(ok.first_word, { text: "Hello", prob: 0.82 });
  assert.equal(ok.model_id, "qwen3.5-2b");

  const missing = e2eXray({ ...trace, steps: trace.steps.slice(0, 8), tokens: null }, 8);
  assert.equal(missing.all_steps, false);
  assert.equal(missing.confidences, false);
});
