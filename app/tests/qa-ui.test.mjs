// Small wording checks from the interface quality pass. Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.localStorage ??= { getItem: () => null, setItem() {}, removeItem() {}, key: () => null, length: 0 };
globalThis.location ??= { search: "", href: "http://localhost/", hash: "" };

const { optionLabel } = await import("../src/ui/controls/model.ts");
const { KNOBS } = await import("../src/ui/controls/model.ts");

test("a model option puts every note in one bracket", () => {
  const m = { name: "Qwen 3 14B", custom: false, installed: false, fit: "no_fit" };
  assert.equal(optionLabel(m), "Qwen 3 14B (not downloaded, too big for this Mac)");
  assert.equal(optionLabel({ ...m, installed: true, fit: "comfortable" }), "Qwen 3 14B");
  assert.equal(optionLabel({ ...m, custom: true, installed: true, fit: "comfortable" }), "Qwen 3 14B (your model)");
});

test("no knob repeats its own name as its technical name", () => {
  for (const k of KNOBS) assert.notEqual(k.technical.toLowerCase(), k.label.toLowerCase(), k.path);
});

test("a date inside a sentence reads naturally", async () => {
  const { fmtWhenInSentence } = await import("../src/ui/format.ts");
  assert.match(fmtWhenInSentence(Date.now()), /^today at /);
  const n = new Date();
  assert.equal(fmtWhenInSentence(new Date(n.getFullYear(), n.getMonth(), n.getDate() - 1, 12).getTime()), "yesterday");
  assert.match(fmtWhenInSentence("2020-03-05T10:00:00Z"), /^on /);
  assert.equal(fmtWhenInSentence("not a date"), "");
});
