// Per-chat overrides come from several sources (the chat's brain dials, other
// per-chat choices); merging must never let one source wipe out another.
// Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";
import { mergeOverrides } from "../src/ui/chat/overrides.ts";

test("merging keeps every source; a later one wins per field and per dial", () => {
  assert.equal(mergeOverrides(null, undefined, {}), null);
  const dials = { dials: [{ dial_id: "cheerful", strength: 1 }, { dial_id: "formal", strength: -1 }] };
  const other = { model: "qwen3.5-2b", sampling: { temperature: 0.2 }, dials: [{ dial_id: "formal", strength: 2 }] };
  const out = mergeOverrides(dials, other, { sampling: { top_p: 0.9 } });
  assert.equal(out.model, "qwen3.5-2b");
  assert.deepEqual(out.sampling, { temperature: 0.2, top_p: 0.9 });
  assert.deepEqual(out.dials, [
    { dial_id: "cheerful", strength: 1 },
    { dial_id: "formal", strength: 2 },
  ]);
});
