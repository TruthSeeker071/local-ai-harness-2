// The X-ray's pure helpers and the mock's word pieces and rewrites. Run with `npm test`.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  branchFullText,
  branchPrefix,
  branchTokens,
  choicesFor,
  chosenPiece,
  compactTrace,
  levelOf,
  isFormatting,
  pct,
  scannablePrompt,
  shownIndex,
  shownText,
  showPiece,
  sureShare,
  versionOf,
  withoutBoldMarks,
  wordOfPiece,
} from "../src/ui/xray/model.ts";
import { continuation, demoAnswer, splitTokens, tokenInfos } from "../src/backend/mock-v2/xray.ts";

const tok = (text, prob, alts = []) => ({ text, prob, logprob: Math.log(prob), alternatives: alts });

test("confidence levels and percentages read plainly", () => {
  assert.equal(levelOf(0.95), 0);
  assert.equal(levelOf(0.9), 0);
  assert.equal(levelOf(0.7), 1);
  assert.equal(levelOf(0.4), 2);
  assert.equal(levelOf(0.1), 3);
  assert.equal(pct(0.004), "under 1%");
  assert.equal(pct(0.997), "over 99%");
  assert.equal(pct(1), "100%");
  assert.equal(pct(0.42), "42%");
  assert.equal(showPiece("\n\n"), "(blank line)");
  assert.equal(showPiece(" "), "(space)");
  assert.equal(showPiece(" Paris"), "Paris");
});

test("choices list the written word with its alternatives, likeliest first, with the rest", () => {
  const t = tok(" model", 0.42, [{ text: " engine", prob: 0.32 }, { text: " model", prob: 0.42 }, { text: " brain", prob: 0.06 }]);
  const { choices, rest } = choicesFor(t);
  assert.deepEqual(choices.map((c) => c.text), [" model", " engine", " brain"]);
  assert.equal(choices[0].written, true);
  assert.ok(Math.abs(rest - 0.2) < 1e-9);
  assert.equal(sureShare([tok("A", 0.95), tok(" ", 0.5), tok(" b", 0.5), tok("c", 0.99)]), 0.5, "every piece counts, like the Wrote the answer step");
  assert.equal(sureShare([]), null);
});

test("a rewrite keeps the start, puts the chosen word in, and swaps the written word into the alternatives", () => {
  const toks = [tok("The", 0.6), tok(" app", 0.9), tok(" picks", 0.5, [{ text: " chooses", prob: 0.3 }])];
  assert.equal(branchPrefix(toks, 2, " chooses"), "The app chooses");
  const piece = chosenPiece(toks[2], " chooses");
  assert.equal(piece.prob, 0.3);
  assert.deepEqual(piece.alternatives[0], { text: " picks", prob: 0.5 });
  assert.equal(branchFullText("The app chooses", "The app chooses well.", "x"), "The app chooses well.");
  assert.equal(branchFullText("The app chooses", " well.", "x"), "The app chooses well.");
  assert.equal(branchFullText("The app chooses", "", "streamed"), "streamed");
  const b = { text: "The app chooses well.", tokens: [...toks.slice(0, 2), piece, tok(" well", 0.8), tok(".", 0.99)] };
  const keep = b.tokens.slice(0, 3);
  assert.equal(branchTokens(b, keep, [tok(" well", 0.7), tok(".", 0.98)]).length, 5);
  assert.equal(branchTokens(b, keep, [tok("nope", 0.7)]), b.tokens);
});

test("versions: the shown one is clamped and used as the text", () => {
  const msg = { id: "a", role: "assistant", text: "first", status: "done", time: 0, tokens: [tok("first", 0.9)], branches: [{ text: "second", tokens: [], status: "done", from: 0, at: 0, word: "second", replaced: "first", prefixChars: 6, id: "b", time: 1 }], shown: 1 };
  assert.equal(shownIndex(msg), 1);
  assert.equal(shownText(msg), "second");
  assert.equal(versionOf(msg, 0).tokens.length, 1);
  assert.equal(shownIndex({ ...msg, shown: 5 }), 0);
});

test("stored traces are shortened and rounded", () => {
  const trace = {
    steps: [],
    scoreboard: { task: "chat", rows: [], notes: [] },
    memory: {},
    prompt: { parts: [{ kind: "file", label: "big", text: "x".repeat(20_000), tokens: 5000, included: true }], context_tokens: 32768, used_tokens: 5000, rendered: "y".repeat(50_000), exact_tokens: true },
    tokens: { tokens: [tok("a", 0.123456789, [{ text: "b", prob: 0.0000123 }])], top_n: 5 },
    engine: {},
    total_secs: 1,
  };
  const c = compactTrace(trace);
  assert.ok(c.prompt.parts[0].text.length < 12_200);
  assert.match(c.prompt.parts[0].text, /Shortened here/);
  assert.ok(c.prompt.rendered.length < 40_200);
  assert.equal(c.tokens.tokens[0].prob, 0.1235);
  assert.equal(c.tokens.tokens[0].alternatives[0].prob, 0);
  assert.equal(trace.prompt.parts[0].text.length, 20_000, "the original is not changed");
});

test("the brain scan reads the answer's exact prompt only when it is stored in full and had no thinking", () => {
  const trace = (rendered, thinking = null) => ({ prompt: { parts: [], context_tokens: 4096, used_tokens: 10, rendered, exact_tokens: true }, thinking });
  const text = "<|im_start|>user\nHi<|im_end|>\n<|im_start|>assistant\n";
  assert.equal(scannablePrompt(trace(text)), text);
  assert.equal(scannablePrompt(trace(text, "Let me think")), null, "thinking notes came between prompt and answer");
  assert.equal(scannablePrompt(compactTrace({ ...trace("y".repeat(50_000)), steps: [], tokens: null })), null, "a shortened prompt cannot be scanned");
  assert.equal(scannablePrompt(trace(null)), null);
  assert.equal(scannablePrompt(null), null);
  // A rewrite's prompt ends with the kept start of the answer; the scan adds the answer itself.
  assert.equal(scannablePrompt(trace(text + "A heat pump draws"), "A heat pump draws"), text);
  assert.equal(scannablePrompt(trace(text), "not at the end"), text, "only a matching end is taken off");
});

test("mock word pieces rebuild the text exactly, with chances that add up", () => {
  const text = demoAnswer("Explain how a heat pump works");
  assert.ok(text);
  const pieces = splitTokens(text);
  assert.equal(pieces.join(""), text);
  const infos = tokenInfos(pieces, "salt");
  assert.equal(infos.length, pieces.length);
  for (const t of infos) {
    const sum = t.prob + t.alternatives.reduce((n, a) => n + a.prob, 0);
    assert.ok(t.prob > 0 && t.prob <= 1, `${t.text}: ${t.prob}`);
    assert.ok(sum <= 1.0001, `${t.text}: chances add up to ${sum}`);
    assert.ok(!t.alternatives.some((a) => a.text === t.text), "the written piece is not its own alternative");
  }
  const sure = infos.filter((t) => t.prob >= 0.9).length / infos.length;
  assert.ok(sure > 0.5 && sure < 0.95, `share of very sure pieces looks real: ${sure}`);
  assert.deepEqual(tokenInfos(pieces, "salt"), infos, "the same answer gets the same numbers");
});

test("mock rewrites carry on from the chosen word", () => {
  const original = "The app picks the model for each message. It runs offline.";
  const rest = continuation(original, "The app chooses");
  assert.ok(rest.length > 0);
  assert.ok(!rest.startsWith(" chooses"));
  assert.match(rest, /runs|works|operates|lives|functions/);
  const afterStop = continuation(original, "The app picks the model for each message!");
  assert.match(afterStop, /^ It /);
});

test("Markdown marks are told apart from words, and split words are joined", () => {
  for (const mark of ["**", " **", "*", "##", "`", "__"]) assert.ok(isFormatting(mark), mark);
  for (const word of [" Paris", "**Paris", "ing", "-", "*.", " "]) assert.ok(!isFormatting(word), word);
  assert.equal(withoutBoldMarks("The capital of France is **Paris**."), "The capital of France is Paris.");
  const pieces = ["Everyth", "ing", " is", " fine", ".", " Un", "belie", "vably"];
  assert.equal(wordOfPiece(pieces, 0), "Everything");
  assert.equal(wordOfPiece(pieces, 1), "Everything");
  assert.equal(wordOfPiece(pieces, 2), null, "a word of its own");
  assert.equal(wordOfPiece(pieces, 4), null, "punctuation after a word is not part of it");
  assert.equal(wordOfPiece(pieces, 6), "Unbelievably");
});
