// Stream helpers shared by the brain and compare screens: run a brain call with
// its progress messages, or ask one message and collect the streamed answer.

import type { AppEvent, Backend, Reply, RespondRequest } from "../../backend";
import type { Trace } from "../../backend/v2types";
import { newId } from "../dom";

export function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}

/** A running call that can be stopped. Stopping makes `result` reject with "cancelled". */
export interface Running<T> {
  result: Promise<T>;
  cancel(): void;
}

export const CANCELLED = "cancelled";

/** Runs a brain call (scan or dial build) on a fresh stream; `onProgress` gets each brain_progress message. */
export function withProgress<T>(backend: Backend, onProgress: (message: string) => void, call: (streamId: string) => Promise<T>): Running<T> {
  const streamId = newId();
  let cancelled = false;
  let rejectCancel: (e: Error) => void = () => {};
  const cancelP = new Promise<never>((_, reject) => {
    rejectCancel = reject;
  });
  const result = (async () => {
    const off = await backend.onEvent((env) => {
      if (env.stream_id !== streamId || cancelled) return;
      if (env.event.type === "brain_progress") onProgress(env.event.message);
    });
    try {
      return await Promise.race([call(streamId), cancelP]);
    } finally {
      off();
    }
  })();
  return {
    result,
    cancel() {
      if (cancelled) return;
      cancelled = true;
      void backend.cancelStream(streamId).catch(() => {});
      rejectCancel(new Error(CANCELLED));
    },
  };
}

export interface Answer {
  reply: Reply;
  trace: Trace | null;
}

/** Sends one message and collects the answer; `onText` gets the text so far. */
export function askOnce(backend: Backend, request: RespondRequest, onText: (text: string) => void): Running<Answer> {
  const streamId = newId();
  let text = "";
  let trace: Trace | null = null;
  let finish: (a: Answer) => void = () => {};
  let fail: (e: Error) => void = () => {};
  let stopped = false;
  const result = new Promise<Answer>((resolve, reject) => {
    finish = resolve;
    fail = reject;
  });
  const onEvent = (e: AppEvent) => {
    switch (e.type) {
      case "delta":
        text += e.text;
        onText(text);
        break;
      case "agent":
        if (e.event.type === "answer_delta") {
          text += e.event.text;
          onText(text);
        }
        break;
      case "trace":
        trace = e.trace;
        break;
      case "permission":
        // Side-by-side runs never use tools; refuse anything that asks.
        void backend.answerPermission(e.request_id, "deny").catch(() => {});
        break;
      case "needs_download":
        fail(new Error(`This setup needs ${e.name}, which is not installed. Download it in Settings, or pick an installed model.`));
        break;
      case "done":
        if (!text) onText(e.reply.text);
        finish({ reply: e.reply, trace: e.reply.trace ?? trace });
        break;
      case "error":
        fail(new Error(e.message === CANCELLED ? CANCELLED : e.message));
        break;
      default:
        break;
    }
  };
  void (async () => {
    const off = await backend.onEvent((env) => {
      if (env.stream_id === streamId && !stopped) onEvent(env.event);
    });
    result.finally(off).catch(() => {});
    try {
      await backend.sendMessage(streamId, request);
    } catch (e) {
      fail(new Error(errText(e)));
    }
  })();
  return {
    result,
    cancel() {
      if (stopped) return;
      void backend.cancelStream(streamId).catch(() => {});
      stopped = true;
      fail(new Error(CANCELLED));
    },
  };
}

/** A one-message request with no history, files or tools (only the setup differs between runs). */
export function singleRequest(text: string, extra: Pick<RespondRequest, "assistant_id" | "overrides">): RespondRequest {
  return { history: [], text, files: [], images: [], allow_download: false, force_solo: true, no_tools: true, ...extra };
}

/** Average confidence of the answer's words (0..1), when the trace has them. */
export function averageConfidence(trace: Trace | null): number | null {
  const t = trace?.tokens?.tokens;
  if (!t || t.length === 0) return null;
  return t.reduce((n, x) => n + x.prob, 0) / t.length;
}

/** A random seed for side-by-side runs. */
export function randomSeed(): number {
  return 1 + Math.floor(Math.random() * 999_999);
}
