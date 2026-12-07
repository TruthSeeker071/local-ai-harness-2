// Pure helpers behind the X-ray: answer versions (the original and rewrites),
// confidence levels, rewrite prefixes, and keeping stored traces small. No DOM
// here, so the unit tests can load it directly.

import type { Decision, Reply } from "../../backend";
import type { ScoreRow, Scoreboard, StepKind, TokenAlt, TokenInfo, Trace, TraceStep } from "../../backend/v2types";
import type { AnswerBranch, AssistantMessage } from "../state";
import { MACHINE } from "../machine";

/** One version of an answer: 0 is the original, n is branches[n - 1]. */
export interface AnswerVersion {
  index: number;
  text: string;
  tokens: TokenInfo[];
  /** This version's own trace (a rewrite has one once it finishes). */
  trace: Trace | null;
  reply: Reply | null;
  status: AssistantMessage["status"];
  branch: AnswerBranch | null;
}

/** The version shown in the chat, clamped to what exists. */
export function shownIndex(msg: AssistantMessage): number {
  const n = msg.shown ?? 0;
  return n > 0 && msg.branches && n <= msg.branches.length ? n : 0;
}

/** Number of versions: the original plus each rewrite. */
export function versionCount(msg: AssistantMessage): number {
  return 1 + (msg.branches?.length ?? 0);
}

/** Word pieces of the original answer with the model's confidence. */
export function originalTokens(msg: AssistantMessage): TokenInfo[] {
  return msg.trace?.tokens?.tokens ?? msg.tokens ?? [];
}

export function versionOf(msg: AssistantMessage, index: number): AnswerVersion {
  const b = index > 0 ? msg.branches?.[index - 1] : undefined;
  if (b) return { index, text: b.text, tokens: b.tokens, trace: b.trace ?? null, reply: b.reply ?? null, status: b.status, branch: b };
  return { index: 0, text: msg.text, tokens: originalTokens(msg), trace: msg.trace ?? null, reply: msg.reply ?? null, status: msg.status, branch: null };
}

/** The text shown in the chat and sent as history: the chosen version. */
export function shownText(msg: AssistantMessage): string {
  return versionOf(msg, shownIndex(msg)).text;
}

/** Short name of a version for buttons: "Original", "Rewrite 2". */
export function versionName(index: number): string {
  return index === 0 ? "Original" : `Rewrite ${index}`;
}

/** Steps for the live strip: the shown rewrite's while it runs, else the answer's. */
export function liveSteps(msg: AssistantMessage): TraceStep[] {
  const b = shownIndex(msg) > 0 ? msg.branches![shownIndex(msg) - 1]! : null;
  if (b) return b.status === "streaming" ? (b.steps ?? []) : [];
  return msg.status === "streaming" ? (msg.steps ?? []) : [];
}

/** The trace with the decision (the original's: a rewrite reuses the same model). */
export function decisionTrace(msg: AssistantMessage): Trace | null {
  return msg.trace ?? null;
}

/** Steps to draw in "How it decided": the trace's, else the ones that arrived live. */
export function decisionSteps(msg: AssistantMessage): TraceStep[] {
  const t = msg.trace;
  return t && t.steps.length ? t.steps : (msg.steps ?? []);
}

// ---- confidence -----------------------------------------------------------------

export type Level = 0 | 1 | 2 | 3;

export const LEVELS: { level: Level; name: string; range: string }[] = [
  { level: 0, name: "Very sure", range: "90% or more" },
  { level: 1, name: "Fairly sure", range: "60 to 90%" },
  { level: 2, name: "Unsure", range: "30 to 60%" },
  { level: 3, name: "Guessing", range: "under 30%" },
];

export function levelOf(prob: number): Level {
  if (prob >= 0.9) return 0;
  if (prob >= 0.6) return 1;
  if (prob >= 0.3) return 2;
  return 3;
}

/** "97%", "under 1%", "100%" (rounded down from 99.95). */
export function pct(prob: number): string {
  if (prob > 0 && prob < 0.01) return "under 1%";
  if (prob >= 0.995 && prob < 1) return "over 99%";
  return `${Math.round(prob * 100)}%`;
}

export interface Choice {
  text: string;
  prob: number;
  /** The piece the model actually wrote. */
  written: boolean;
}

/** What the model wrote plus what it almost wrote, likeliest first, without duplicates. */
export function choicesFor(t: TokenInfo): { choices: Choice[]; rest: number } {
  const seen = new Set<string>([t.text]);
  const alts: Choice[] = [];
  for (const a of t.alternatives as TokenAlt[]) {
    if (seen.has(a.text)) continue;
    seen.add(a.text);
    alts.push({ text: a.text, prob: a.prob, written: false });
  }
  const choices = [{ text: t.text, prob: t.prob, written: true }, ...alts].sort((a, b) => b.prob - a.prob);
  const rest = Math.max(0, 1 - choices.reduce((n, c) => n + c.prob, 0));
  return { choices, rest };
}

/** A word piece made readable: quotes around it, spaces kept, new lines named. */
export function showPiece(text: string): string {
  if (/^\n+$/.test(text)) return text.length > 1 ? "(blank line)" : "(new line)";
  if (!text.trim()) return "(space)";
  return text.replace(/\n/g, " ").trim();
}

/** A piece that is only Markdown formatting ("**", "*", "##", "`"): the chat draws it as bold, a heading or code, not as text. */
export function isFormatting(text: string): boolean {
  return /^\s*(\*{1,3}|_{2,3}|#{1,6}|`{1,3}|~~)\s*$/.test(text);
}

/** Answer text as the chat shows it: without the "**" and "__" marks that make text bold. */
export function withoutBoldMarks(text: string): string {
  return text.replace(/\*\*|__/g, "");
}

/**
 * The whole word a piece belongs to, when the tokenizer split that word
 * ("Everyth" + "ing"): the joined word, or null when the piece is a word of its own.
 */
export function wordOfPiece(pieces: string[], i: number): string | null {
  const joins = (k: number): boolean => k > 0 && k < pieces.length && /^[\p{L}\p{N}]/u.test(pieces[k]!) && /[\p{L}\p{N}]$/u.test(pieces[k - 1]!);
  let a = i;
  while (joins(a)) a--;
  let b = i;
  while (joins(b + 1)) b++;
  if (a === b) return null;
  return pieces.slice(a, b + 1).join("").trim();
}

/** The first piece with a letter or digit (skips Markdown marks like "#" or "**"). */
export function firstWord(tokens: TokenInfo[]): TokenInfo | undefined {
  return tokens.find((t) => /[\p{L}\p{N}]/u.test(t.text)) ?? tokens.find((t) => !isBlank(t.text));
}

/** True for pieces that are only spaces or new lines (not clickable). */
export function isBlank(text: string): boolean {
  return !text.trim();
}

/**
 * The share of pieces the model was very sure of, or null without pieces. It
 * counts every piece, spaces included, the same way the "Wrote the answer" step
 * does, so the two numbers on screen always agree.
 */
export function sureShare(tokens: TokenInfo[]): number | null {
  if (!tokens.length) return null;
  return tokens.filter((t) => t.prob >= 0.9).length / tokens.length;
}

// ---- rewrites ("branches") --------------------------------------------------------

/** The answer start a rewrite keeps: every piece before `at`, then the chosen word. */
export function branchPrefix(tokens: TokenInfo[], at: number, word: string): string {
  return tokens
    .slice(0, at)
    .map((t) => t.text)
    .join("") + word;
}

/** The chosen word as a piece: its own chance, and the written piece among its alternatives. */
export function chosenPiece(original: TokenInfo, word: string): TokenInfo {
  const prob = original.alternatives.find((a) => a.text === word)?.prob ?? 0;
  return {
    text: word,
    prob,
    logprob: Math.log(Math.max(prob, 1e-6)),
    alternatives: [{ text: original.text, prob: original.prob }, ...original.alternatives.filter((a) => a.text !== word)],
  };
}

/** Full text of a finished rewrite, whether the engine sent the whole text or only the continuation. */
export function branchFullText(prefix: string, replyText: string, streamed: string): string {
  if (replyText.startsWith(prefix)) return replyText;
  if (replyText) return prefix + replyText;
  return streamed;
}

/**
 * Word pieces of a finished rewrite. The trace's pieces win when they cover the
 * whole text or exactly the continuation; otherwise the pieces that streamed in stay.
 */
export function branchTokens(b: AnswerBranch, keep: TokenInfo[], traceTokens: TokenInfo[] | null | undefined): TokenInfo[] {
  if (!traceTokens?.length) return b.tokens;
  const joined = traceTokens.map((t) => t.text).join("");
  if (joined === b.text) return traceTokens;
  if (keep.map((t) => t.text).join("") + joined === b.text) return [...keep, ...traceTokens];
  return b.tokens;
}

// ---- storage ----------------------------------------------------------------------

/** Longest prompt part kept in the chat file; the model still read all of it. */
const PART_KEEP = 12_000;
const RENDERED_KEEP = 40_000;
const SHORTENED_MARK = "[Shortened here to keep the chat file small.";

function shorten(text: string, keep: number): string {
  if (text.length <= keep) return text;
  const more = text.length - keep;
  return `${text.slice(0, keep)}\n\n${SHORTENED_MARK} The model read ${more.toLocaleString("en-US")} more characters that are not stored.]`;
}

function round4(n: number): number {
  return Math.round(n * 10_000) / 10_000;
}

/** Word pieces with numbers rounded, for storage. */
export function compactTokens(tokens: TokenInfo[]): TokenInfo[] {
  return tokens.map((t) => ({
    text: t.text,
    prob: round4(t.prob),
    logprob: round4(t.logprob),
    alternatives: t.alternatives.map((a) => ({ text: a.text, prob: round4(a.prob) })),
  }));
}

/** A copy of `trace` small enough to store with every message: long files and raw text shortened, numbers rounded. */
export function compactTrace(trace: Trace): Trace {
  return {
    ...trace,
    prompt: {
      ...trace.prompt,
      parts: trace.prompt.parts.map((p) => ({ ...p, text: shorten(p.text, PART_KEEP) })),
      rendered: trace.prompt.rendered ? shorten(trace.prompt.rendered, RENDERED_KEEP) : trace.prompt.rendered,
    },
    tokens: trace.tokens ? { ...trace.tokens, tokens: compactTokens(trace.tokens.tokens) } : trace.tokens,
  };
}

/**
 * The exact text the model read for an answer, when a brain scan can read it
 * too: stored in full (not shortened by `compactTrace`), and with no thinking
 * notes (those came between the prompt and the answer).
 *
 * A rewrite's stored prompt ends with the start of the answer it kept
 * (`keptStart`). The scan adds the answer itself, so that start is taken off
 * here; otherwise "the first word" would scan after the kept start, and a later
 * word would see the kept start twice.
 */
export function scannablePrompt(trace: Trace | null | undefined, keptStart = ""): string | null {
  const rendered = trace?.prompt.rendered ?? null;
  if (!rendered || rendered.includes(SHORTENED_MARK) || trace?.thinking) return null;
  return keptStart && rendered.endsWith(keptStart) ? rendered.slice(0, rendered.length - keptStart.length) : rendered;
}

/** A reply without its trace (the message keeps the trace once, separately). */
export function replyWithoutTrace(reply: Reply): Reply {
  const { trace: _drop, ...rest } = reply;
  return rest;
}

// ---- answers saved before version 2 -------------------------------------------------

/** A scoreboard rebuilt from version 1's decision, for answers saved without a trace. */
export function scoreboardFromDecision(d: Decision, modelName: (id: string) => string): Scoreboard {
  const row = (id: string, fit: ScoreRow["fit"], s: Decision["pick"]["score"], chosen: boolean, tps: number | null, rejected?: string): ScoreRow => ({
    model_id: id,
    name: modelName(id),
    installed: s.installed > 1,
    fit,
    factors: [
      { key: "quality", label: "Good at this task", value: s.quality, weight: 1, explain: "" },
      { key: "fit", label: "Fits in memory", value: s.fit, weight: 1, explain: "" },
      { key: "speed", label: "Fast enough", value: s.speed, weight: 1, explain: "" },
      { key: "feedback", label: "Your ratings", value: s.feedback, weight: 1, explain: "" },
      { key: "installed", label: "Already downloaded", value: s.installed, weight: 1, explain: "" },
      { key: "conditions", label: "Battery and heat", value: s.conditions, weight: 1, explain: "" },
    ],
    total: s.total,
    chosen,
    rejected: rejected ?? null,
    tokens_per_sec: tps,
  });
  const p = d.pick;
  return {
    task: p.task,
    rows: [row(p.model_id, p.fit, p.score, true, p.est_tokens_per_sec), ...p.alternatives.map((a) => row(a.model_id, a.fit, a.score, false, a.est_tokens_per_sec, a.rejected))],
    notes: [],
  };
}

// ---- words for steps -------------------------------------------------------------------

/** Plain names for the steps, used when a step arrives without a title and in the live strip. */
export const STEP_WORDS: Record<StepKind, string> = {
  machine: "Checked this " + MACHINE,
  task: "Understood the request",
  choose: "Chose a model",
  memory: "Planned the memory",
  team: "Solo or team",
  prompt: "Prepared the text",
  engine: "Started the engine",
  generate: "Wrote the answer",
  learn: "Took notes",
};

/** "0.2 s", "1.4 s", "instant" (under 50 ms). */
export function fmtMs(ms: number): string {
  if (ms < 50) return "instant";
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.round(ms / 1000)} s`;
}

/** "1,240". */
export function fmtInt(n: number): string {
  return Math.round(n).toLocaleString("en-US");
}

/** "5.7 GB" with one decimal, never negative zero. */
export function fmtGb(bytes: number): string {
  const v = bytes / 1e9;
  return `${(Math.abs(v) < 0.05 ? 0 : v).toFixed(1)} GB`;
}

/** "a" or "an" for the word that follows. */
export function aOrAn(word: string): string {
  return /^[aeiou]/i.test(word) ? "an" : "a";
}
