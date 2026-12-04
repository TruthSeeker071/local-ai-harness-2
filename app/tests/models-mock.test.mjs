// The mock "bring your own model" flows: link parsing, previews, adding a picked file,
// adding by link (download events, then model_added), test, update and remove.

import assert from "node:assert/strict";
import { test } from "node:test";

const store = new Map();
globalThis.localStorage = {
  getItem: (k) => (store.has(k) ? store.get(k) : null),
  setItem: (k, v) => store.set(k, String(v)),
  removeItem: (k) => store.delete(k),
  key: (i) => [...store.keys()][i] ?? null,
  get length() {
    return store.size;
  },
};
globalThis.location = { search: "", href: "http://localhost/" };
const realTimeout = setTimeout;
globalThis.setTimeout = (fn, _ms, ...args) => realTimeout(fn, 0, ...args);
store.set("lah-mock-state", JSON.stringify({ installed: ["qwen3.5-2b"] }));

const { MockBackend } = await import("../src/backend/mock.ts");
const { parseLink } = await import("../src/backend/mock-v2/models.ts");

test("link forms: resolve, blob, short; wrong host and non-gguf are refused", () => {
  assert.deepEqual(parseLink("https://huggingface.co/acme/tiny/resolve/main/tiny-Q4_K_M.gguf"), { repo: "acme/tiny", file: "tiny-Q4_K_M.gguf" });
  assert.deepEqual(parseLink("https://huggingface.co/acme/tiny/blob/main/tiny.gguf"), { repo: "acme/tiny", file: "tiny.gguf" });
  assert.deepEqual(parseLink("acme/tiny/tiny.gguf"), { repo: "acme/tiny", file: "tiny.gguf" });
  assert.throws(() => parseLink("https://evil.example/acme/tiny/resolve/main/tiny.gguf"), /huggingface\.co/);
  assert.throws(() => parseLink("https://huggingface.co.evil.com/a/b/resolve/main/c.gguf"), /huggingface\.co/);
  assert.throws(() => parseLink("acme/tiny/readme.md"), /\.gguf/);
  assert.throws(() => parseLink("acme/tiny/../x.gguf"));
});

test("pick, add, list, test, update, remove", async () => {
  const b = new MockBackend();
  const p = await b.pickModelFile();
  assert.ok(p && p.source.type === "file");
  assert.ok(p.warnings.some((w) => /trust/i.test(w)));
  await assert.rejects(b.addModelFile("/not/granted.gguf", null), /file picker/);
  const m = await b.addModelFile(p.source.path, null);
  assert.ok(m.id.startsWith("my-") && m.quality_estimated);
  const rows = await b.listModels();
  const row = rows.find((r) => r.id === m.id);
  assert.ok(row && row.custom && row.installed && !row.can_download);
  assert.ok(rows.filter((r) => !r.custom).every((r) => r.can_download === !r.installed));
  const t = await b.testModel("s1", m.id);
  assert.equal(t.ok, true);
  assert.ok(t.decode_tps > 0);
  const u = await b.updateCustomModel(m.id, "Renamed", { ...m.quality, coding: 99 });
  assert.equal(u.name, "Renamed");
  assert.equal(u.quality_estimated, false);
  await assert.rejects(b.updateCustomModel(m.id, "x".repeat(81), null), /1 to 80/);
  await b.removeCustomModel(m.id, false);
  assert.equal((await b.listCustomModels()).length, 0);
  assert.ok(!(await b.listModels()).some((r) => r.id === m.id));
});

test("adding by link downloads with progress, then reports model_added", async () => {
  const b = new MockBackend();
  await assert.rejects(b.previewModelLink("https://huggingface.co/meta-llama/x/resolve/main/y.gguf"), /gated/);
  const p = await b.previewModelLink("acme/small-3B-GGUF/small-3b.Q4_K_M.gguf");
  assert.equal(p.source.type, "hugging_face");
  const events = [];
  const off = await b.onEvent((e) => e.stream_id === "dl1" && events.push(e.event));
  await b.addModelLink("dl1", "acme/small-3B-GGUF/small-3b.Q4_K_M.gguf", "Small three");
  for (let i = 0; i < 400 && !events.some((e) => e.type === "model_added" || e.type === "error"); i++) await new Promise((r) => realTimeout(r, 5));
  off();
  assert.ok(events.some((e) => e.type === "download"));
  const added = events.find((e) => e.type === "model_added");
  assert.ok(added && added.model.name === "Small three");
});
