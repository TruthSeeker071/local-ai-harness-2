// Controls logic shared by the UI and the browser mock: plain-language change
// descriptions, undo by path, validation of imported files, and the
// choice-wheel math. Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  clone,
  defaultControls,
  diffControls,
  getPath,
  knobTitle,
  KNOBS,
  lowersSafety,
  parseControls,
  reshape,
  setPath,
  spin,
  validateControls,
  withSectionDefaults,
} from "../src/ui/controls/model.ts";

const names = { model: (id) => ({ "qwen3.5-9b": "Qwen 3.5 9B", "qwen3.5-2b": "Qwen 3.5 2B" })[id] ?? id };

test("knob changes read as plain sentences", () => {
  const a = defaultControls();
  a.generation.temperature = 0.7;
  const b = clone(a);
  b.generation.temperature = 1.1;
  b.xray_words = false;
  b.priorities.speed = 1.5;
  const what = diffControls(a, b).map((c) => c.what);
  assert.deepEqual(what, ["Set Speed from 1 to 1.5", "Set Creativity from 0.7 to 1.1", "Turned off Word-by-word X-ray"]);
  assert.equal(knobTitle(KNOBS.find((k) => k.path === "generation.temperature")), "Creativity (temperature)");
});

test("every change can be undone by writing its before value at its path", () => {
  const a = defaultControls();
  const b = clone(a);
  b.generation.top_p = 0.5;
  b.models.pinned.code = "qwen3.5-9b";
  b.models.blocked.push("qwen3.5-2b");
  b.tools.per_tool["fetch_url"] = "never";
  b.rules.push({ id: "r1", enabled: true, when_contains: ["invoice"], treat_as: "research", splittable: false, note: "" });
  b.assistants.push({ id: "t", name: "Tutor", icon: "", instructions: "Be kind", examples: [], format: "free", sampling: { thinking: "auto" }, dials: [], model: null, use_memory: true });
  b.default_assistant = "t";
  b.memory.push({ id: "m", text: "I like tea", enabled: true });
  b.team.max_helpers = 2;
  const changes = diffControls(a, b, KNOBS, names);
  assert.ok(changes.some((c) => c.what === "Pinned Qwen 3.5 9B for coding questions"));
  assert.ok(changes.some((c) => c.what === "Blocked Qwen 3.5 2B"));
  assert.ok(changes.some((c) => c.what === "Made Tutor the default assistant"));
  const back = clone(b);
  for (const c of [...changes].reverse()) {
    assert.deepEqual(getPath(back, c.path), c.after ?? (c.path.startsWith("generation.") ? null : c.after), c.path);
    setPath(back, c.path, c.before);
  }
  assert.deepEqual(diffControls(a, back), []);
});

test("model ids with dots survive paths", () => {
  const c = defaultControls();
  setPath(c, "models.blocked.qwen3.5-9b", true);
  assert.deepEqual(c.models.blocked, ["qwen3.5-9b"]);
  assert.equal(getPath(c, "models.blocked.qwen3.5-9b"), true);
  setPath(c, "tools.per_tool.files.read", "ask");
  assert.equal(c.tools.per_tool["files.read"], "ask");
});

test("validation catches out-of-range values and unsafe dial files", () => {
  const c = defaultControls();
  c.generation.temperature = 3;
  c.priorities.quality = -1;
  c.dials.push({ id: "d", name: "Cheerful", description: "", positive: [], negative: [], model_id: "qwen3.5-2b", file: "../evil.gguf", layer_start: 0, layer_end: 1, recommended_strength: 1, created: "" });
  const p = validateControls(c);
  assert.ok(p.some((x) => x.startsWith("Creativity")));
  assert.ok(p.some((x) => x.startsWith("Answer quality")));
  assert.ok(p.some((x) => x.includes("outside the dials folder")));
  assert.deepEqual(validateControls(defaultControls()), []);
});

test("import fills defaults, ignores the change log and rejects foreign files", () => {
  const ok = parseControls({ schema_version: 1, generation: { temperature: 0.4 }, changes: [{ id: 1 }] });
  assert.equal(ok.ok, true);
  assert.equal(ok.controls.generation.temperature, 0.4);
  assert.equal(ok.controls.tools.ask_before_web_after_reading, true);
  assert.deepEqual(ok.controls.changes, []);
  assert.equal(parseControls({ hello: 1 }).ok, false);
  assert.equal(parseControls([1, 2]).ok, false);
  assert.equal(parseControls({ schema_version: 99 }).ok, false);
});

test("reset puts one section back and leaves the others", () => {
  const c = defaultControls();
  c.generation.temperature = 1.5;
  c.priorities.speed = 2;
  const r = withSectionDefaults(c, "generation");
  assert.equal(r.generation.temperature, undefined);
  assert.equal(r.priorities.speed, 2);
});

test("choice wheel: cut-offs drop words, creativity reshapes the rest", () => {
  const alts = [
    { text: " little", prob: 0.4 },
    { text: " young", prob: 0.3 },
    { text: " small", prob: 0.2 },
    { text: " wise", prob: 0.1 },
  ];
  const plain = reshape(alts, { temperature: 1, top_p: 1, top_k: 0, min_p: 0 });
  assert.ok(Math.abs(plain[0].after - 0.4) < 1e-9);
  const focused = reshape(alts, { temperature: 1, top_p: 0.65, top_k: 0, min_p: 0 });
  assert.deepEqual(focused.map((r) => r.dropped), [null, null, "outside the focus", "outside the focus"]);
  const cold = reshape(alts, { temperature: 0, top_p: 1, top_k: 0, min_p: 0 });
  assert.equal(cold[0].after, 1);
  const hot = reshape(alts, { temperature: 2, top_p: 1, top_k: 0, min_p: 0 });
  assert.ok(hot[3].after > plain[3].after, "higher creativity gives long shots more chance");
  const shortlist = reshape(alts, { temperature: 1, top_p: 1, top_k: 1, min_p: 0 });
  assert.equal(shortlist[1].dropped, "outside the shortlist");
  assert.equal(spin(cold, 0.99).text, " little");
});

test("imported changes that lower safety are recognised", () => {
  const a = defaultControls();
  const b = clone(a);
  b.tools.per_tool.write_file = "allow";
  b.tools.ask_before_web_after_reading = false;
  b.generation.temperature = 0.5;
  const changes = diffControls(a, b, KNOBS, names);
  const flagged = changes.filter(lowersSafety).map((c) => c.path).sort();
  assert.deepEqual(flagged, ["tools.ask_before_web_after_reading", "tools.per_tool.write_file"]);
  assert.ok(lowersSafety({ path: "default_assistant", after: "pirate" }));
  assert.ok(!lowersSafety({ path: "default_assistant", after: null }));
  assert.ok(!lowersSafety({ path: "tools.per_tool.fetch_url", after: "ask" }));
});
