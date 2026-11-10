// Conversation logic: sending, streaming events into messages, stop, retry,
// feedback, inline model downloads and saving through the conversation commands.

import type { AgentEvent, AppEvent, AttachmentData, Backend, Decision, ImageInput, Reply, RespondRequest, Turn } from "../../backend";
import { newId } from "../dom";
import { branchFullText, branchPrefix, branchTokens, chosenPiece, compactTokens, compactTrace, replyWithoutTrace, shownIndex, versionOf } from "../xray/model";
import type { PermissionDialog } from "../permission";
import {
  Emitter,
  type AnswerBranch,
  type AssistantMessage,
  type ChatMessage,
  type Conversation,
  type Store,
  type Streams,
  type TeamState,
  type UserMessage,
  newConversation,
  parseConversation,
  serializeConversation,
  titleFrom,
} from "../state";
import { announce, toast } from "../toast";
import type { Part } from "./message";
import { chatDialOverrides } from "../brain/chatdials";
import { mergeOverrides } from "./overrides";

/** How the controller tells the view what changed. */
export interface ChatUi {
  showConversation(conv: Conversation | null): void;
  appended(conv: Conversation, msg: ChatMessage): void;
  changed(conv: Conversation, msg: AssistantMessage, ...parts: Part[]): void;
  busyChanged(): void;
}

/** Outcome of one answer, for the E2E flow. */
export type Finished = { ok: true; reply: Reply; decision: Decision | null } | { ok: false; error: string };

interface Active {
  conv: Conversation;
  msg: AssistantMessage;
  streamId: string;
  kind: "answer" | "download" | "rewrite";
}

/** Owns the conversations and every running answer. */
export class ChatController {
  /** Fires when an answer ends (not for downloads). */
  readonly finished = new Emitter<Finished>();
  private ui: ChatUi | null = null;
  private active: Active | null = null;
  private images = new Map<string, ImageInput[]>();
  private saving = new Map<string, Promise<void>>();

  constructor(
    private backend: Backend,
    private store: Store,
    private streams: Streams,
    private permissions: PermissionDialog,
  ) {}

  /** Connects the view. */
  bind(ui: ChatUi): void {
    this.ui = ui;
  }

  /** The conversation id with something running, if any. */
  busyIn(): string | null {
    return this.active?.conv.id ?? null;
  }

  /** Loads the sidebar list. */
  async loadList(): Promise<void> {
    try {
      this.store.conversations = await this.backend.listConversations();
    } catch (e) {
      toast(`Could not load your chats: ${errText(e)}`, "error");
      this.store.conversations = [];
    }
    this.store.emit("conversations");
  }

  /** Shows an empty chat; the conversation is created on the first message. */
  newChat(): void {
    this.store.current = null;
    this.store.emit("current");
    this.ui?.showConversation(null);
  }

  /** Opens a saved conversation (or the live one when it is still answering). */
  async open(id: string): Promise<void> {
    if (this.store.current?.id === id) return;
    let conv: Conversation | null = this.active?.conv.id === id ? this.active.conv : null;
    if (!conv) {
      try {
        conv = parseConversation(await this.backend.loadConversation(id), id);
      } catch (e) {
        toast(`Could not open the chat: ${errText(e)}`, "error");
        return;
      }
    }
    if (!conv) {
      toast("That chat could not be read. It may have been deleted.", "error");
      this.store.conversations = this.store.conversations.filter((c) => c.id !== id);
      this.store.emit("conversations");
      return;
    }
    this.store.current = conv;
    this.store.emit("current");
    this.ui?.showConversation(conv);
  }

  /** Deletes a conversation, stopping its answer first. */
  async remove(id: string): Promise<void> {
    if (this.active?.conv.id === id) await this.stop();
    try {
      await this.backend.deleteConversation(id);
    } catch (e) {
      toast(`Could not delete the chat: ${errText(e)}`, "error");
      return;
    }
    this.store.conversations = this.store.conversations.filter((c) => c.id !== id);
    this.store.emit("conversations");
    if (this.store.current?.id === id) this.newChat();
  }

  /** Sends a new user message in the current conversation. */
  async send(text: string, attachments: AttachmentData[]): Promise<void> {
    if (this.active) return;
    let conv = this.store.current;
    if (!conv) {
      conv = newConversation();
      this.store.current = conv;
      this.store.emit("current");
      this.ui?.showConversation(conv);
    }
    const user: UserMessage = {
      id: newId(),
      role: "user",
      text,
      attachments: attachments.map((a) => ({
        name: a.name,
        kind: a.kind,
        bytes: a.bytes,
        ...(a.mime ? { mime: a.mime } : {}),
        ...(a.kind === "text" && a.text !== undefined ? { text: a.text } : {}),
      })),
      time: Date.now(),
    };
    const images: ImageInput[] = attachments
      .filter((a) => a.kind === "image" && a.base64)
      .map((a) => ({ name: a.name, mime: a.mime ?? "image/png", bytes: a.base64! }));
    if (images.length) this.images.set(user.id, images);
    const asst = this.blankAnswer(user.id);
    if (!conv.title) conv.title = titleFrom(text || attachments.map((a) => a.name).join(", "));
    conv.messages.push(user, asst);
    this.ui?.appended(conv, user);
    this.ui?.appended(conv, asst);
    await this.run(conv, asst);
  }

  /** Stops the running answer or download. */
  async stop(): Promise<void> {
    const a = this.active;
    if (!a) return;
    try {
      await this.backend.cancelStream(a.streamId);
    } catch (e) {
      toast(`Could not stop: ${errText(e)}`, "error");
    }
  }

  /** Records a retry for the shown model, then answers the same message again. */
  async retry(msg: AssistantMessage): Promise<void> {
    if (this.active) return;
    const conv = this.store.current;
    if (!conv || !conv.messages.includes(msg)) return;
    if (msg.reply) {
      this.backend.recordFeedback(msg.reply.model_id, msg.reply.task, "retry").catch((e: unknown) => toast(`Could not record the retry: ${errText(e)}`, "error"));
    }
    this.reset(msg);
    this.ui?.changed(conv, msg);
    await this.run(conv, msg);
  }

  /** Thumbs up or down for one answer. */
  async feedback(msg: AssistantMessage, signal: "thumbs_up" | "thumbs_down"): Promise<void> {
    const conv = this.store.current;
    if (!conv || !msg.reply || msg.feedback === signal) return;
    try {
      await this.backend.recordFeedback(msg.reply.model_id, msg.reply.task, signal);
    } catch (e) {
      toast(`Could not save the feedback: ${errText(e)}`, "error");
      return;
    }
    msg.feedback = signal;
    this.ui?.changed(conv, msg, "foot");
    announce(signal === "thumbs_up" ? "Marked as a good answer" : "Marked as a bad answer");
    void this.save(conv, false);
  }

  /** Downloads the model a NeedsDownload card asked for, then answers again. */
  async download(msg: AssistantMessage): Promise<void> {
    const conv = this.store.current;
    const nd = msg.needsDownload;
    if (this.active || !conv || !nd) return;
    nd.state = "downloading";
    delete nd.error;
    const streamId = this.streams.open((e) => this.onDownloadEvent(conv, msg, e));
    msg.live = { streamId, loading: null, download: null };
    this.active = { conv, msg, streamId, kind: "download" };
    this.setBusy();
    this.ui?.changed(conv, msg, "needs", "foot", "status");
    try {
      await this.backend.downloadModel(streamId, nd.model_id);
    } catch (e) {
      this.streams.close(streamId);
      this.onDownloadEvent(conv, msg, { type: "error", message: errText(e) });
    }
  }

  /** "Not now" on a NeedsDownload card. */
  dismissDownload(msg: AssistantMessage): void {
    const conv = this.store.current;
    if (!conv || !msg.needsDownload) return;
    msg.needsDownload.state = "dismissed";
    this.ui?.changed(conv, msg, "needs", "foot");
    void this.save(conv, false);
  }

  private blankAnswer(replyTo: string): AssistantMessage {
    return { id: newId(), role: "assistant", replyTo, text: "", reasoning: "", status: "streaming", time: Date.now() };
  }

  private reset(msg: AssistantMessage): void {
    msg.text = "";
    msg.reasoning = "";
    msg.status = "streaming";
    msg.time = Date.now();
    delete msg.error;
    delete msg.decision;
    delete msg.reply;
    delete msg.team;
    delete msg.needsDownload;
    delete msg.feedback;
    delete msg.trace;
    delete msg.steps;
    delete msg.tokens;
    delete msg.branches;
    delete msg.shown;
  }

  private setBusy(): void {
    this.store.busyIn = this.active?.conv.id ?? null;
    this.store.emit("busy");
    this.ui?.busyChanged();
  }

  /** Earlier turns as complete user/answer pairs, so roles always alternate. */
  private history(conv: Conversation, upTo: string): Turn[] {
    const turns: Turn[] = [];
    const msgs = conv.messages;
    for (let i = 0; i < msgs.length; i++) {
      const m = msgs[i]!;
      if (m.id === upTo) break;
      if (m.role !== "user") continue;
      const found = msgs.find((x): x is AssistantMessage => x.role === "assistant" && x.replyTo === m.id);
      if (!found) continue;
      // The version shown in the chat is the one the conversation builds on.
      const shown = versionOf(found, shownIndex(found));
      const answer = shown.text && (shown.status === "done" || shown.status === "cancelled") ? shown : versionOf(found, 0);
      if (!answer.text || (answer.status !== "done" && answer.status !== "cancelled")) continue;
      const names = m.attachments.map((a) => a.name);
      const text = names.length ? `${m.text}\n\n(Attached: ${names.join(", ")})`.trim() : m.text;
      turns.push({ role: "user", text }, { role: "assistant", text: answer.text });
    }
    return turns;
  }

  private request(conv: Conversation, user: UserMessage): RespondRequest {
    const images = this.images.get(user.id) ?? [];
    const missing = user.attachments.filter((a) => a.kind === "image").length - images.length;
    if (missing > 0) toast("Images from before a restart are not kept. Attach them again to include them.");
    return {
      history: this.history(conv, user.id),
      text: user.text,
      files: user.attachments.filter((a) => a.kind === "text" && a.text !== undefined).map((a) => ({ name: a.name, text: a.text! })),
      images,
      allow_download: false,
      force_solo: false,
      assistant_id: conv.assistant_id ?? null,
      // Per-chat settings for this message: merge every source, never replace.
      overrides: mergeOverrides(chatDialOverrides(conv)),
      files_read_earlier: filesReadEarlier(conv, user.id),
    };
  }

  private async run(conv: Conversation, msg: AssistantMessage): Promise<void> {
    const user = conv.messages.find((m): m is UserMessage => m.role === "user" && m.id === msg.replyTo);
    if (!user) return;
    const streamId = this.streams.open((e) => this.onEvent(conv, msg, e));
    msg.live = { streamId, loading: null, download: null };
    this.active = { conv, msg, streamId, kind: "answer" };
    this.setBusy();
    conv.updated = Date.now();
    void this.save(conv, true);
    try {
      await this.backend.sendMessage(streamId, this.request(conv, user));
    } catch (e) {
      this.streams.close(streamId);
      this.onEvent(conv, msg, { type: "error", message: errText(e) });
    }
  }

  private onEvent(conv: Conversation, msg: AssistantMessage, e: AppEvent): void {
    const ui = this.ui;
    const live = msg.live ?? (msg.live = { streamId: null, loading: null, download: null });
    switch (e.type) {
      case "decided":
        msg.decision = e.decision;
        live.waiting = null;
        ui?.changed(conv, msg, "status", "foot");
        break;
      case "needs_download":
        msg.needsDownload = { model_id: e.model_id, name: e.name, bytes: e.bytes, license: e.license, reason: e.reason, state: "offered" };
        ui?.changed(conv, msg, "status", "needs");
        break;
      case "download":
        live.download = e.progress;
        ui?.changed(conv, msg, "status");
        break;
      case "engine_loading":
        live.download = null;
        live.loading = this.store.modelName(e.model_id);
        ui?.changed(conv, msg, "status");
        break;
      case "engine_ready":
        live.loading = null;
        ui?.changed(conv, msg, "status");
        void this.refreshStatus();
        break;
      case "delta":
        msg.text += e.text;
        if (live.download || live.loading) {
          live.download = null;
          live.loading = null;
          ui?.changed(conv, msg, "status");
        }
        ui?.changed(conv, msg, msg.text.length === e.text.length ? "status" : "body", "body");
        break;
      case "reasoning":
        msg.reasoning += e.text;
        ui?.changed(conv, msg, "thinking");
        break;
      case "agent":
        this.onAgent(conv, msg, e.event);
        break;
      case "permission":
        this.permissions.ask(live.streamId ?? "", e.request_id, e.request);
        break;
      case "done":
        if (msg.needsDownload && !e.reply.text) {
          // The turn ended at the download offer; keep the card instead of an empty answer.
          msg.status = "needs_download";
          this.finish(conv, msg);
          this.finished.emit({ ok: false, error: `needs download: ${msg.needsDownload.model_id}` });
          break;
        }
        if (!msg.trace && e.reply.trace) msg.trace = compactTrace(e.reply.trace);
        msg.reply = replyWithoutTrace(e.reply);
        if (e.reply.text) msg.text = e.reply.text;
        msg.status = "done";
        if (msg.team) msg.team.phase = "done";
        this.finish(conv, msg);
        announce(`Answer from ${e.reply.model_name} is ready`);
        this.finished.emit({ ok: true, reply: e.reply, decision: msg.decision ?? null });
        break;
      case "error":
        if (msg.needsDownload) {
          msg.status = "needs_download";
        } else if (e.message === "cancelled") {
          msg.status = "cancelled";
        } else {
          msg.status = "error";
          msg.error = e.message;
        }
        if (msg.team && msg.team.phase !== "done") {
          for (const s of msg.team.subtasks) if (s.status === "working" || s.status === "waiting") s.status = msg.status === "cancelled" ? "waiting" : "failed";
        }
        this.finish(conv, msg);
        this.finished.emit({ ok: false, error: e.message });
        break;
      case "step":
        (msg.steps ??= []).push(e.step);
        if (live.waiting) {
          live.waiting = null;
          ui?.changed(conv, msg, "strip", "status");
        } else {
          ui?.changed(conv, msg, "strip");
        }
        break;
      case "token":
        (msg.tokens ??= []).push(e.token);
        break;
      case "trace":
        msg.trace = compactTrace(e.trace);
        break;
      case "brain_progress":
        // Only sent to a message while a brain scan or dial build holds the model.
        live.waiting = e.message;
        ui?.changed(conv, msg, "status");
        break;
      case "setup_done":
      case "download_done":
        break;
    }
  }

  // ---- version 2: rewrite an answer from a chosen word -----------------------------

  /** Shows version `index` of an answer in the chat (0 = the original); later messages build on it. */
  showVersion(msg: AssistantMessage, index: number): void {
    const conv = this.store.current;
    if (!conv || !conv.messages.includes(msg)) return;
    const n = 1 + (msg.branches?.length ?? 0);
    if (index < 0 || index >= n || shownIndex(msg) === index) return;
    if (index === 0) delete msg.shown;
    else msg.shown = index;
    this.ui?.changed(conv, msg, "body", "strip", "foot");
    announce(index === 0 ? "Showing the original answer" : `Showing rewrite ${index}`);
    void this.save(conv, false);
  }

  /**
   * Rewrites version `from` of an answer from word piece `at`, writing `word` there
   * and letting the same model carry on. The new version is kept next to the others
   * and shown in the chat.
   */
  async rewrite(msg: AssistantMessage, from: number, at: number, word: string): Promise<void> {
    const conv = this.store.current;
    if (this.active || !conv || !conv.messages.includes(msg)) return;
    const user = conv.messages.find((m): m is UserMessage => m.role === "user" && m.id === msg.replyTo);
    const source = versionOf(msg, from);
    const original = source.tokens[at];
    const modelId = source.reply?.model_id ?? source.trace?.engine.model_id ?? msg.reply?.model_id ?? msg.trace?.engine.model_id ?? msg.decision?.pick.model_id;
    if (!user || !original || !modelId || !word) return;
    const prefix = branchPrefix(source.tokens, at, word);
    const branch: AnswerBranch = {
      id: newId(),
      from,
      at,
      replaced: original.text,
      word,
      text: prefix,
      tokens: [...source.tokens.slice(0, at), chosenPiece(original, word)],
      prefixChars: prefix.length,
      status: "streaming",
      steps: [],
      time: Date.now(),
    };
    (msg.branches ??= []).push(branch);
    msg.shown = msg.branches.length;
    const streamId = this.streams.open((e) => this.onRewriteEvent(conv, msg, branch, e));
    this.active = { conv, msg, streamId, kind: "rewrite" };
    this.setBusy();
    this.ui?.changed(conv, msg, "body", "strip", "foot");
    announce(`Rewriting from "${word.trim()}"`);
    try {
      await this.backend.branchMessage(streamId, { request: this.request(conv, user), answer_prefix: prefix, model_id: modelId, sampling: null });
    } catch (e) {
      this.streams.close(streamId);
      this.onRewriteEvent(conv, msg, branch, { type: "error", message: errText(e) });
    }
  }

  private onRewriteEvent(conv: Conversation, msg: AssistantMessage, b: AnswerBranch, e: AppEvent): void {
    const ui = this.ui;
    switch (e.type) {
      case "step":
        (b.steps ??= []).push(e.step);
        ui?.changed(conv, msg, "strip");
        break;
      case "delta":
        b.text += e.text;
        ui?.changed(conv, msg, "body");
        break;
      case "token":
        b.tokens.push(e.token);
        break;
      case "trace":
        b.trace = compactTrace(e.trace);
        break;
      case "permission":
        this.permissions.ask(this.active?.streamId ?? "", e.request_id, e.request);
        break;
      case "done": {
        const keep = b.tokens.slice(0, b.at + 1);
        b.text = branchFullText(b.text.slice(0, b.prefixChars), e.reply.text, b.text);
        b.tokens = compactTokens(branchTokens(b, keep, b.trace?.tokens?.tokens ?? e.reply.trace?.tokens?.tokens));
        if (!b.trace && e.reply.trace) b.trace = compactTrace(e.reply.trace);
        if (b.trace?.tokens) b.trace = { ...b.trace, tokens: null };
        b.reply = replyWithoutTrace({ ...e.reply, text: b.text });
        b.status = "done";
        if (b.trace?.steps.length) delete b.steps;
        this.endRewrite(conv, msg);
        announce("The rewrite is ready");
        break;
      }
      case "error":
        if (e.message === "cancelled") {
          b.status = "cancelled";
        } else {
          b.status = "error";
          b.error = e.message;
        }
        b.tokens = compactTokens(b.tokens);
        if (b.status === "error" && b.text.length <= b.prefixChars && msg.branches?.[msg.branches.length - 1] === b) {
          // Nothing was written: drop it and go back to the version it came from.
          msg.branches.pop();
          if (!msg.branches.length) delete msg.branches;
          if (b.from) msg.shown = b.from;
          else delete msg.shown;
        }
        this.endRewrite(conv, msg);
        if (b.status === "error") toast(`Could not rewrite the answer: ${e.message}`, "error");
        break;
      default:
        break;
    }
  }

  private endRewrite(conv: Conversation, msg: AssistantMessage): void {
    const streamId = this.active?.msg === msg && this.active.kind === "rewrite" ? this.active.streamId : null;
    if (streamId) this.permissions.dropStream(streamId);
    if (this.active?.msg === msg) this.active = null;
    this.setBusy();
    this.ui?.changed(conv, msg, "body", "strip", "foot");
    conv.updated = Date.now();
    void this.save(conv, true);
  }

  private team(msg: AssistantMessage): TeamState {
    return (msg.team ??= { phase: "planning", parallel: 1, subtasks: [], tools: [] });
  }

  private onAgent(conv: Conversation, msg: AssistantMessage, ev: AgentEvent): void {
    if (ev.type === "answer_delta") {
      this.onEvent(conv, msg, { type: "delta", text: ev.text });
      return;
    }
    const t = this.team(msg);
    switch (ev.type) {
      case "planning":
        t.phase = "planning";
        break;
      case "planned":
        t.phase = "working";
        t.parallel = ev.parallel;
        t.subtasks = ev.subtasks.map((s) => ({ id: s.id, title: s.title, status: "waiting" }));
        break;
      case "helper_started": {
        t.phase = "working";
        const s = t.subtasks.find((x) => x.id === ev.id);
        if (s) s.status = "working";
        else t.subtasks.push({ id: ev.id, title: ev.title, status: "working" });
        break;
      }
      case "tool_call":
        t.tools.push({ agent: ev.agent, tool: ev.tool, summary: ev.summary, ok: null });
        break;
      case "tool_result": {
        const call = [...t.tools].reverse().find((c) => c.agent === ev.agent && c.tool === ev.tool && c.ok === null);
        if (call) {
          call.ok = ev.ok;
          call.chars = ev.chars;
        }
        break;
      }
      case "helper_finished": {
        const s = t.subtasks.find((x) => x.id === ev.id);
        if (s) {
          s.status = "done";
          s.secs = ev.secs;
        }
        break;
      }
      case "helper_failed": {
        const s = t.subtasks.find((x) => x.id === ev.id);
        if (s) {
          s.status = "failed";
          s.error = ev.error;
        }
        break;
      }
      case "merging":
        t.phase = "merging";
        break;
      case "done":
        t.phase = "done";
        break;
    }
    this.ui?.changed(conv, msg, "team", "status");
  }

  private onDownloadEvent(conv: Conversation, msg: AssistantMessage, e: AppEvent): void {
    const nd = msg.needsDownload;
    const live = msg.live ?? (msg.live = { streamId: null, loading: null, download: null });
    if (e.type === "download") {
      live.download = e.progress;
      this.ui?.changed(conv, msg, "needs");
      return;
    }
    if (e.type !== "download_done" && e.type !== "error") return;
    this.permissions.dropStream(live.streamId ?? "");
    msg.live = undefined;
    this.active = null;
    this.setBusy();
    if (e.type === "download_done") {
      toast(`${nd?.name ?? "The model"} is ready.`);
      void this.refreshStatus();
      void this.refreshModels();
      this.reset(msg);
      this.ui?.changed(conv, msg);
      void this.run(conv, msg);
      return;
    }
    if (nd) {
      if (e.message === "cancelled") {
        nd.state = "paused";
      } else {
        nd.state = "failed";
        nd.error = e.message;
      }
    }
    this.ui?.changed(conv, msg, "needs", "foot", "status");
    void this.save(conv, false);
  }

  private finish(conv: Conversation, msg: AssistantMessage): void {
    // The trace holds the steps and word confidence once; drop the live copies.
    if (msg.trace?.steps.length) delete msg.steps;
    if (msg.trace?.tokens?.tokens.length) delete msg.tokens;
    else if (msg.tokens) msg.tokens = compactTokens(msg.tokens);
    const streamId = msg.live?.streamId;
    if (streamId) this.permissions.dropStream(streamId);
    msg.live = undefined;
    if (this.active?.msg === msg) this.active = null;
    this.setBusy();
    this.ui?.changed(conv, msg);
    conv.updated = Date.now();
    void this.save(conv, true);
    void this.refreshStatus();
  }

  /** Refreshes the machine status (loaded model, heat, power). */
  async refreshStatus(): Promise<void> {
    try {
      this.store.status = await this.backend.getStatus();
      this.store.emit("status");
    } catch {
      // The sidebar keeps the last known status.
    }
  }

  /** Refreshes the cached model list (names for chips and loading lines). */
  async refreshModels(): Promise<void> {
    try {
      this.store.models = await this.backend.listModels();
      this.store.emit("models");
    } catch {
      // Names fall back to the model id.
    }
  }

  /** Saves a conversation; saves of the same chat run one after another. */
  private save(conv: Conversation, touchList: boolean): Promise<void> {
    if (conv.messages.length === 0) return Promise.resolve();
    const prev = this.saving.get(conv.id) ?? Promise.resolve();
    const next = prev
      .then(() => this.backend.saveConversation(conv.id, serializeConversation(conv)))
      .catch((e: unknown) => toast(`Could not save the chat: ${errText(e)}`, "error"));
    this.saving.set(conv.id, next);
    if (touchList) this.store.upsertSummary(conv);
    return next;
  }
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}

/** Whether files were attached or read by a tool earlier in this chat (before message `upTo`); the backend then asks before web fetches. */
export function filesReadEarlier(conv: Conversation, upTo: string): boolean {
  for (const m of conv.messages) {
    if (m.id === upTo) break;
    if (m.role === "user" && m.attachments.length > 0) return true;
    if (m.role === "assistant" && m.reply?.files_read) return true;
  }
  return false;
}
