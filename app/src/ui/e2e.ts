// The X-ray part of the E2E result: whether a trace with all nine steps and
// word confidences reached the UI, so a smoke run of the real app proves the
// X-ray pipeline end to end (docs/APP_CONTRACT.md, "E2E flow").

import type { StepKind, Trace } from "../backend/v2types";

/** Every step a solo answer's trace has, in order. */
export const ALL_STEPS: StepKind[] = ["machine", "task", "choose", "memory", "team", "prompt", "engine", "generate", "learn"];

export interface E2eXray {
  /** A `trace` event arrived on the message's stream. */
  trace_event: boolean;
  /** Live `step` events seen while the answer ran. */
  step_events: number;
  /** The trace's steps, in order. */
  steps: string[];
  all_steps: boolean;
  /** Words with a probability in the trace. */
  tokens: number;
  /** Every word carries a probability between 0 and 1. */
  confidences: boolean;
  /** The first word and how sure the model was of it. */
  first_word: { text: string; prob: number } | null;
  model_id: string | null;
  prompt_parts: string[];
}

export function e2eXray(trace: Trace | null, stepEvents: number): E2eXray {
  const steps = trace?.steps.map((s) => s.kind) ?? [];
  const tokens = trace?.tokens?.tokens ?? [];
  const first = tokens.find((t) => t.text.trim() !== "") ?? null;
  return {
    trace_event: trace !== null,
    step_events: stepEvents,
    steps,
    all_steps: ALL_STEPS.every((k) => steps.includes(k)),
    tokens: tokens.length,
    confidences: tokens.length > 0 && tokens.every((t) => Number.isFinite(t.prob) && t.prob >= 0 && t.prob <= 1),
    first_word: first ? { text: first.text, prob: first.prob } : null,
    model_id: trace?.engine.model_id ?? null,
    prompt_parts: trace?.prompt.parts.map((p) => p.label) ?? [],
  };
}
