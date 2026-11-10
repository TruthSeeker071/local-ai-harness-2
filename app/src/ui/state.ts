// App state: the conversation schema the UI owns, a small store with change
// topics, and the router that hands each stream's events to its owner.

import type {
  AppEvent,
  Backend,
  ConversationSummary,
  Decision,
  DownloadProgress,
  License,
  ModelRow,
  Reply,
  Settings,
  Status,
} from "../backend";
import type { DialSetting, TokenInfo, Trace, TraceStep } from "../backend/v2types";
import { newId } from "./dom";
import { prettyModelId } from "./format";

/** An attachment as stored with a user message. Image bytes are kept in memory only. */
export interface AttachmentMeta {
  name: string;
  kind: "text" | "image";
  bytes: number;
  mime?: string;
  /** Text content, kept so Retry works after a restart. */
  text?: string;
}

export interface UserMessage {
  id: string;
  role: "user";
  text: string;
  attachments: AttachmentMeta[];
  time: number;
}

export type SubtaskStatus = "waiting" | "working" | "done" | "failed";

/** Progress of an agent team inside one assistant message. */
export interface TeamState {
  phase: "planning" | "working" | "merging" | "done";
  parallel: number;
  subtasks: { id: number; title: string; status: SubtaskStatus; error?: string; secs?: number }[];
  tools: { agent: string; tool: string; summary: string; ok: boolean | null; chars?: number }[];
}

/** The inline "this needs a download" card. */
export interface NeedsDownloadState {
  model_id: string;
  name: string;
  bytes: number;
  license: License;
  reason: string;
  state: "offered" | "downloading" | "failed" | "dismissed" | "paused";
  error?: string;
}

/** Transient per-message state that is never saved. */
export interface LiveState {
  streamId: string | null;
  /** Model name while the engine loads it. */
  loading: string | null;
  download: DownloadProgress | null;
  /** Why the answer has not started yet (a brain scan or dial build holds the model). */
  waiting?: string | null;
}

/** Version 2: an answer rewritten from a chosen word ("branch"). */
export interface AnswerBranch {
  id: string;
  /** The version it was rewritten from: 0 = the original answer, n = branches[n - 1]. */
  from: number;
  /** Index of the replaced word piece in that version's word list. */
  at: number;
  /** The word piece the model had written there, and the one chosen instead. */
  replaced: string;
  word: string;
  /** Full text: the kept start, the chosen word, then the rewrite. */
  text: string;
  /** Word pieces of the full text with the model's confidence. */
  tokens: TokenInfo[];
  /** Characters of `text` kept from the earlier version (including the chosen word). */
  prefixChars: number;
  status: "streaming" | "done" | "error" | "cancelled";
  error?: string;
  reply?: Reply;
  trace?: Trace;
  /** Steps as they arrived; dropped once the trace (which has them all) comes. */
  steps?: TraceStep[];
  time: number;
}

export interface AssistantMessage {
  id: string;
  role: "assistant";
  /** Id of the user message this answers. */
  replyTo: string;
  text: string;
  reasoning: string;
  status: "streaming" | "done" | "error" | "cancelled" | "needs_download";
  error?: string;
  decision?: Decision;
  reply?: Reply;
  team?: TeamState;
  needsDownload?: NeedsDownloadState;
  feedback?: "thumbs_up" | "thumbs_down";
  time: number;
  live?: LiveState;
  /** Version 2: the X-ray of this answer (from the trace event or the reply). */
  trace?: Trace;
  /** Version 2: steps as they arrived; kept only when no trace came. */
  steps?: TraceStep[];
  /** Version 2: per-word confidence as it arrived; kept only when the trace has none. */
  tokens?: TokenInfo[];
  /** Version 2: answers rewritten from a chosen word. */
  branches?: AnswerBranch[];
  /** Version 2: the version shown in the chat: 0 or absent = the original, n = branches[n - 1]. */
  shown?: number;
}

export type ChatMessage = UserMessage | AssistantMessage;

/** The conversation JSON the backend stores opaquely. "title" and "updated" are read by list_conversations. */
export interface Conversation {
  version: 1;
  id: string;
  title: string;
  /** Milliseconds since the epoch. */
  created: number;
  /** Milliseconds since the epoch. */
  updated: number;
  messages: ChatMessage[];
  /** Version 2: the assistant this chat answers as (absent or null = the default assistant). */
  assistant_id?: string | null;
  /** Version 2: brain dials switched on for this chat only (all built for `model_id`). */
  dials?: ChatDials | null;
}

/** Brain dials on for one chat; they force the chat onto the model they were built for. */
export interface ChatDials {
  model_id: string;
  on: DialSetting[];
}

/** Title from the first user message: trimmed, one line, at most 80 characters. */
export function titleFrom(text: string): string {
  const t = text.trim().replace(/\s+/g, " ");
  return t.length > 80 ? `${t.slice(0, 79).trimEnd()}...` : t;
}

/** A new, empty conversation. */
export function newConversation(): Conversation {
  const now = Date.now();
  return { version: 1, id: newId(), title: "", created: now, updated: now, messages: [] };
}

/** Validates a loaded conversation. Answers cut off by a quit are marked as stopped. */
export function parseConversation(raw: unknown, id: string): Conversation | null {
  if (!raw || typeof raw !== "object") return null;
  const c = raw as Partial<Conversation>;
  if (!Array.isArray(c.messages)) return null;
  const messages = c.messages.filter((m): m is ChatMessage => !!m && typeof m === "object" && (m.role === "user" || m.role === "assistant"));
  for (const m of messages) {
    if (m.role === "assistant") {
      delete m.live;
      m.text ??= "";
      m.reasoning ??= "";
      if (m.status === "streaming") {
        m.status = "error";
        m.error = "The app closed before this answer finished.";
      }
      for (const b of Array.isArray(m.branches) ? m.branches : []) {
        if (b.status === "streaming") {
          b.status = "error";
          b.error = "The app closed before this rewrite finished.";
        }
      }
    } else {
      m.attachments ??= [];
    }
  }
  return {
    version: 1,
    id: typeof c.id === "string" ? c.id : id,
    title: typeof c.title === "string" ? c.title : "Untitled",
    created: typeof c.created === "number" ? c.created : Date.now(),
    updated: typeof c.updated === "number" ? c.updated : Date.now(),
    messages,
    assistant_id: typeof c.assistant_id === "string" ? c.assistant_id : null,
    dials: parseChatDials(c.dials),
  };
}

function parseChatDials(raw: unknown): ChatDials | null {
  if (!raw || typeof raw !== "object") return null;
  const d = raw as Partial<ChatDials>;
  if (typeof d.model_id !== "string" || !Array.isArray(d.on)) return null;
  const on = d.on.filter((x): x is DialSetting => !!x && typeof x.dial_id === "string" && typeof x.strength === "number");
  return on.length ? { model_id: d.model_id, on } : null;
}

/** The saved form: transient fields removed. */
export function serializeConversation(c: Conversation): object {
  return JSON.parse(JSON.stringify(c, (k, v) => (k === "live" ? undefined : v))) as object;
}

/** Change topics the views subscribe to. */
export type Topic = "status" | "settings" | "models" | "conversations" | "current" | "busy" | "speed";

/** Shared app state with simple change notifications. */
export class Store {
  status: Status | null = null;
  settings: Settings = { agents_enabled: true, router: "off", workspace_roots: [], mcp_servers: [], show_reasoning: false };
  models: ModelRow[] = [];
  conversations: ConversationSummary[] = [];
  current: Conversation | null = null;
  /** Conversation id with an answer or download running, if any. */
  busyIn: string | null = null;
  /** The first-launch speed test (null when it has not run in this session). */
  speedTest: "running" | "done" | "failed" | null = null;

  private listeners = new Map<Topic, Set<() => void>>();

  /** Calls `fn` whenever `topic` changes. Returns an unsubscribe function. */
  on(topic: Topic, fn: () => void): () => void {
    let set = this.listeners.get(topic);
    if (!set) {
      set = new Set();
      this.listeners.set(topic, set);
    }
    set.add(fn);
    return () => set.delete(fn);
  }

  /** Notifies subscribers of `topic`. */
  emit(topic: Topic): void {
    for (const fn of this.listeners.get(topic) ?? []) fn();
  }

  /** Display name for a model id, from the catalog when known. */
  modelName(id: string): string {
    return this.models.find((m) => m.id === id)?.name ?? prettyModelId(id);
  }

  /** Inserts or moves a conversation summary to the top of the list. */
  upsertSummary(c: Conversation): void {
    const row: ConversationSummary = { id: c.id, title: c.title || "New chat", updated: c.updated };
    this.conversations = [row, ...this.conversations.filter((x) => x.id !== c.id)];
    this.emit("conversations");
  }
}

/** Events that end a stream. */
function isTerminal(e: AppEvent): boolean {
  return e.type === "done" || e.type === "error" || e.type === "setup_done" || e.type === "download_done";
}

/** Routes "harness://event" payloads to the handler that opened each stream. */
export class Streams {
  private handlers = new Map<string, (e: AppEvent) => void>();

  /** Subscribes to the backend's event channel. Await before opening streams. */
  async attach(backend: Backend): Promise<void> {
    await backend.onEvent((env) => {
      const h = this.handlers.get(env.stream_id);
      if (!h) return;
      if (isTerminal(env.event)) this.handlers.delete(env.stream_id);
      h(env.event);
    });
  }

  /** Registers a handler and returns the new stream id. */
  open(handler: (e: AppEvent) => void): string {
    const id = newId();
    this.handlers.set(id, handler);
    return id;
  }

  /** Drops a handler (the stream failed to start). */
  close(id: string): void {
    this.handlers.delete(id);
  }
}

/** A minimal typed event emitter. */
export class Emitter<T> {
  private fns = new Set<(v: T) => void>();

  on(fn: (v: T) => void): () => void {
    this.fns.add(fn);
    return () => this.fns.delete(fn);
  }

  emit(v: T): void {
    for (const fn of this.fns) fn(v);
  }
}
