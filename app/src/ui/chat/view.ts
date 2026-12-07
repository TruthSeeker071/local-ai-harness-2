// The main chat column: the message list (windowed for long chats), the empty
// state, the composer and the drop overlay. Implements the controller's ChatUi.

import type { Backend } from "../../backend";
import { h, setChildren } from "../dom";
import { icon } from "../icons";
import type { AssistantMessage, ChatMessage, Conversation, Store, UserMessage } from "../state";
import { closeXray, openXray, xrayChanged } from "../xray/drawer";
import type { XrayHost } from "../xray/host";
import { Composer } from "./composer";
import type { ChatController, ChatUi } from "./controller";
import { AssistantMessageView, type MessageActions, type Part, UserMessageView, messageView } from "./message";
import { closeWhy } from "./why";
import { ChatDialsButton } from "../brain/chatdials";
import { MACHINE } from "../machine";

/** Messages rendered at first and added per "Show earlier messages" click. */
const PAGE = 40;

/** Distance from the bottom (px) within which new content keeps the list pinned. */
const STICK = 80;

const SUGGESTIONS = [
  "Explain how a heat pump works, in simple words",
  "Write a Python function that removes duplicates from a list and keeps the order",
  "Research and compare three note-taking apps for a small team",
];

/** The chat column. */
export class ChatView implements ChatUi {
  readonly el: HTMLElement;
  readonly composer: Composer;
  private list = h("div", { class: "messages-inner" });
  private scroller: HTMLElement;
  private earlierBtn = h("button", { class: "btn small earlier", type: "button" }, "Show earlier messages");
  private dropOverlay = h("div", { class: "drop-overlay", hidden: true, "aria-hidden": "true" }, h("div", { class: "drop-card" }, icon("paperclip", 22), h("span", { text: "Drop files to attach them" })));
  private views = new Map<string, UserMessageView | AssistantMessageView>();
  private shown: Conversation | null = null;
  /** Index of the first rendered message in `shown.messages`. */
  private firstIndex = 0;
  private pinned = true;
  private actions: MessageActions;
  private xrayHost: XrayHost;

  constructor(
    private backend: Backend,
    private store: Store,
    private chat: ChatController,
  ) {
    this.composer = new Composer(backend, {
      send: (text, atts) => this.chat.send(text, atts),
      stop: () => void this.chat.stop(),
      state: () => this.composerState(),
    });
    this.actions = {
      feedback: (m, s) => void this.chat.feedback(m, s),
      retry: (m) => void this.chat.retry(m),
      download: (m) => void this.chat.download(m),
      dismissDownload: (m) => this.chat.dismissDownload(m),
      stop: () => void this.chat.stop(),
      openLink: (u) => void this.backend.openExternal(u),
      modelName: (id) => this.store.modelName(id),
      showReasoning: () => this.store.settings.show_reasoning,
      isBusy: () => this.store.busyIn !== null,
      rendered: () => this.keepPinned(),
      xray: (m, anchor) => openXray(m, this.xrayHost, { returnFocus: anchor }),
      showVersion: (m, i) => this.chat.showVersion(m, i),
    };
    this.xrayHost = {
      backend: this.backend,
      modelName: (id) => this.store.modelName(id),
      question: (m) => this.shown?.messages.find((x): x is UserMessage => x.role === "user" && x.id === m.replyTo)?.text ?? "",
      isBusy: () => this.store.busyIn !== null,
      rewrite: (m, from, at, word) => void this.chat.rewrite(m, from, at, word),
      showVersion: (m, i) => this.chat.showVersion(m, i),
    };
    this.earlierBtn.addEventListener("click", () => this.showEarlier());
    this.scroller = h("div", { class: "messages", role: "log", "aria-label": "Messages", "aria-live": "off", tabindex: "-1" }, this.list);
    this.scroller.addEventListener("scroll", () => {
      this.pinned = this.scroller.scrollHeight - this.scroller.scrollTop - this.scroller.clientHeight < STICK;
      closeWhy(false);
    });
    const dials = new ChatDialsButton(backend, store);
    this.el = h("div", { class: "chat" }, this.scroller, h("div", { class: "composer-wrap" }, dials.el, this.composer.el), this.dropOverlay);
    chat.bind(this);
    this.showConversation(null);
  }

  /** Shows or hides the "drop files here" overlay. */
  setDropHover(active: boolean): void {
    this.dropOverlay.hidden = !active;
  }

  /** Re-renders the thinking sections after the reasoning setting changed. */
  settingsChanged(): void {
    for (const v of this.views.values()) if (v instanceof AssistantMessageView) v.update("thinking");
  }

  showConversation(conv: Conversation | null): void {
    closeWhy(false);
    if (conv !== this.shown) closeXray();
    this.shown = conv;
    this.views.clear();
    this.pinned = true;
    if (!conv || conv.messages.length === 0) {
      setChildren(this.list, this.emptyState());
      this.composer.refresh();
      return;
    }
    this.firstIndex = Math.max(0, conv.messages.length - PAGE);
    const nodes = conv.messages.slice(this.firstIndex).map((m) => this.viewFor(m).el);
    setChildren(this.list, this.firstIndex > 0 ? this.earlierBtn : null, nodes);
    this.composer.refresh();
    this.scrollToBottom();
  }

  appended(conv: Conversation, msg: ChatMessage): void {
    if (conv !== this.shown) return;
    if (conv.messages.length === 1 || this.list.querySelector(".empty")) setChildren(this.list);
    this.list.appendChild(this.viewFor(msg).el);
    if (msg.role === "user") this.pinned = true;
    this.scrollToBottom();
  }

  changed(conv: Conversation, msg: AssistantMessage, ...parts: Part[]): void {
    if (conv !== this.shown) return;
    const v = this.views.get(msg.id);
    if (v instanceof AssistantMessageView) v.update(...parts);
    xrayChanged(msg);
  }

  busyChanged(): void {
    this.composer.refresh();
    for (const v of this.views.values()) if (v instanceof AssistantMessageView) v.update("foot", "needs");
  }

  private composerState(): "idle" | "busy" | "elsewhere" {
    const busy = this.store.busyIn;
    if (busy === null) return "idle";
    return this.shown && busy === this.shown.id ? "busy" : "elsewhere";
  }

  private viewFor(msg: ChatMessage): UserMessageView | AssistantMessageView {
    let v = this.views.get(msg.id);
    if (!v) {
      v = messageView(msg, this.actions);
      this.views.set(msg.id, v);
    }
    return v;
  }

  private showEarlier(): void {
    const conv = this.shown;
    if (!conv || this.firstIndex === 0) return;
    const from = Math.max(0, this.firstIndex - PAGE);
    const nodes = conv.messages.slice(from, this.firstIndex).map((m) => this.viewFor(m).el);
    this.firstIndex = from;
    const before = this.scroller.scrollHeight;
    this.earlierBtn.remove();
    this.list.prepend(...nodes);
    if (from > 0) this.list.prepend(this.earlierBtn);
    // Keep the message the user was reading in place.
    this.scroller.scrollTop += this.scroller.scrollHeight - before;
  }

  private keepPinned(): void {
    if (this.pinned) this.scrollToBottom();
  }

  private scrollToBottom(): void {
    this.scroller.scrollTop = this.scroller.scrollHeight;
  }

  private emptyState(): HTMLElement {
    return h(
      "div",
      { class: "empty" },
      h("h1", { class: "empty-title", text: "What can I help with?" }),
      h("p", { class: "empty-text", text: "Everything runs on this " + MACHINE + ". The app picks the right model for each message and brings in helpers when a task needs them. After any answer, press X-ray to see how it was made." }),
      h(
        "div",
        { class: "suggestions" },
        SUGGESTIONS.map((s) =>
          h(
            "button",
            {
              class: "suggestion",
              type: "button",
              onclick: () => {
                this.composer.setText(s);
                this.composer.focus();
              },
            },
            s,
          ),
        ),
      ),
    );
  }
}
