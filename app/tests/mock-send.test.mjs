// The mock backend's sendMessage: brain dials tone the answer (both ways),
// overrides.model forces the model, and the reserved "plain" assistant id
// answers without the default assistant. Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";

// Browser bits the mock reads: an in-memory localStorage, an empty URL, and
// timers that do not wait (the mock paces its streams with setTimeout).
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
store.set("lah-mock-state", JSON.stringify({ installed: ["qwen3.5-2b", "qwen3.5-9b"] }));

const { MockBackend } = await import("../src/backend/mock.ts");
const { PLAIN_ASSISTANT } = await import("../src/backend/v2types.ts");

const backend = new MockBackend();
let next = 0;

/** Send one message and wait for its reply (or error). */
function send(request) {
  const streamId = `t${++next}`;
  return new Promise((resolve, reject) => {
    let off = () => {};
    void backend.onEvent((env) => {
      if (env.stream_id !== streamId) return;
      if (env.event.type === "done") {
        off();
        resolve(env.event.reply);
      } else if (env.event.type === "error") {
        off();
        reject(new Error(env.event.message));
      }
    }).then((stop) => {
      off = stop;
      void backend.sendMessage(streamId, { history: [], files: [], images: [], allow_download: false, force_solo: true, ...request });
    });
  });
}

const text = "Write two sentences about a rainy Monday.";

test("overrides.model picks that model", async () => {
  const a = await send({ text, overrides: { model: "qwen3.5-2b" } });
  const b = await send({ text, overrides: { model: "qwen3.5-9b" } });
  assert.equal(a.model_id, "qwen3.5-2b");
  assert.equal(b.model_id, "qwen3.5-9b");
});

test("a brain dial tones the answer one way at + and the other at -, once", async () => {
  const dials = (strength) => ({ model: "qwen3.5-9b", dials: [{ dial_id: "cheerful", strength }] });
  const plain = await send({ text, assistant_id: PLAIN_ASSISTANT, overrides: { model: "qwen3.5-9b" } });
  const up = await send({ text, assistant_id: PLAIN_ASSISTANT, overrides: dials(0.8) });
  const down = await send({ text, assistant_id: PLAIN_ASSISTANT, overrides: dials(-0.8) });
  assert.notEqual(up.text, plain.text);
  assert.notEqual(down.text, plain.text);
  assert.notEqual(up.text, down.text);
  assert.equal(up.model_id, "qwen3.5-9b");
  assert.ok(up.trace?.engine?.dials?.some((d) => d.dial_id === "cheerful" && d.strength === 0.8), "the trace lists the dial");
});

test("a dial built for another model is not applied", async () => {
  const plain = await send({ text, assistant_id: PLAIN_ASSISTANT, overrides: { model: "qwen3.5-2b" } });
  const off = await send({ text, assistant_id: PLAIN_ASSISTANT, overrides: { model: "qwen3.5-2b", dials: [{ dial_id: "cheerful", strength: 0.8 }] } });
  assert.equal(off.text, plain.text);
});

test('the "plain" assistant id answers without the default assistant', async () => {
  const c = await backend.getControls();
  const def = c.assistants[0];
  assert.ok(def, "the mock seeds assistants");
  await backend.saveControls({ ...c, default_assistant: def.id });
  const q = "What is a heat pump?";
  const withDefault = await send({ text: q });
  const named = await send({ text: q, assistant_id: def.id });
  const plain = await send({ text: q, assistant_id: PLAIN_ASSISTANT });
  assert.equal(withDefault.trace?.prompt?.parts?.some((p) => p.kind === "assistant"), named.trace?.prompt?.parts?.some((p) => p.kind === "assistant"));
  assert.equal(plain.trace?.prompt?.parts?.some((p) => p.kind === "assistant") ?? false, false, "no assistant part in the plain prompt");
});

test("the preview names the model that would really answer, and the next message uses it", async () => {
  const c = await backend.getControls();
  const fast = { ...c, priorities: { ...c.priorities, speed: 2, quality: 0.3 } };
  const req = { text: "hello there", attachments: [], history_tokens: 0 };
  const w = await backend.whatIf(req, fast, null);
  assert.ok(w.pick && !w.pick.needs_download, "a downloaded model answers when one can");
  if (w.if_downloaded) assert.notEqual(w.if_downloaded.model_id, w.pick.model_id);
  await backend.saveControls(fast);
  const reply = await send({ text: "hello there", assistant_id: PLAIN_ASSISTANT });
  assert.equal(reply.model_id, w.pick.model_id, "the next message follows the preview");
  await backend.saveControls(c);
});

test("reset everything is one history entry, and one undo brings it all back", async () => {
  const c = await backend.getControls();
  const changed = {
    ...c,
    priorities: { ...c.priorities, speed: 2 },
    memory: [...c.memory, { id: "m-test", text: "I like tea.", enabled: true }],
  };
  await backend.saveControls(changed);
  const before = await backend.getControls();
  const made = await backend.resetControls("all");
  assert.equal(made.length, 1);
  assert.match(made[0].what, /^Reset everything to the defaults \(/);
  const reset = await backend.getControls();
  assert.equal(reset.memory.length, 0);
  await backend.undoChange(made[0].id);
  const back = await backend.getControls();
  const strip = (x) => ({ ...x, changes: [] });
  assert.deepEqual(strip(back), strip(before), "every section is back, memory notes included");
  await backend.saveControls(c);
});
