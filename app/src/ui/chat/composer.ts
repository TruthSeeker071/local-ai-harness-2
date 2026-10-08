// The message box: auto-growing textarea, attachments (button and drag and drop),
// Enter to send, Shift+Enter for a new line, Send turns into Stop while busy.

import type { AttachmentData, Backend } from "../../backend";
import { h, setChildren } from "../dom";
import { fmtBytes } from "../format";
import { icon } from "../icons";
import { toast } from "../toast";

/** What the composer needs from the chat. */
export interface ComposerHost {
  /** Sends the message; resolves once it started (or failed to start). */
  send(text: string, attachments: AttachmentData[]): Promise<void>;
  stop(): void;
  /** "idle", "busy" (this chat runs: show Stop) or "elsewhere" (another chat runs). */
  state(): "idle" | "busy" | "elsewhere";
}

/** The composer at the bottom of the chat. */
export class Composer {
  readonly el: HTMLElement;
  private textarea: HTMLTextAreaElement;
  private chips = h("div", { class: "att-chips" });
  private sendBtn: HTMLButtonElement;
  private attachBtn: HTMLButtonElement;
  private hint = h("div", { class: "composer-hint" });
  private attachments: AttachmentData[] = [];
  private reading = 0;

  constructor(
    private backend: Backend,
    private host: ComposerHost,
  ) {
    this.textarea = h("textarea", {
      class: "composer-input",
      rows: "1",
      placeholder: "Message",
      "aria-label": "Message",
      spellcheck: "true",
    });
    this.textarea.addEventListener("input", () => {
      this.autosize();
      this.refresh();
    });
    this.textarea.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        if (this.host.state() === "idle") void this.submit();
      }
    });
    this.attachBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "Attach files", title: "Attach files", onclick: () => void this.pick() }, icon("paperclip", 18));
    this.sendBtn = h("button", { class: "send-btn", type: "button" });
    this.sendBtn.addEventListener("click", () => {
      if (this.host.state() === "busy") this.host.stop();
      else void this.submit();
    });
    this.el = h(
      "div",
      { class: "composer" },
      this.chips,
      h("div", { class: "composer-row" }, this.attachBtn, this.textarea, this.sendBtn),
      this.hint,
    );
    this.refresh();
  }

  /** Puts focus in the text box. */
  focus(): void {
    this.textarea.focus();
  }

  /** Replaces the text (used by suggestions and the E2E flow). */
  setText(text: string): void {
    this.textarea.value = text;
    this.autosize();
    this.refresh();
  }

  /** Sends the current text and attachments through the normal path. */
  async submit(): Promise<void> {
    const text = this.textarea.value.trim();
    if ((!text && this.attachments.length === 0) || this.reading > 0 || this.host.state() !== "idle") return;
    const atts = this.attachments;
    this.attachments = [];
    this.textarea.value = "";
    this.autosize();
    this.renderChips();
    this.refresh();
    await this.host.send(text, atts);
  }

  /** Reads files by path (from the picker or a drop) and adds them as chips. */
  async addPaths(paths: string[]): Promise<void> {
    this.reading += paths.length;
    this.refresh();
    for (const p of paths) {
      try {
        const a = await this.backend.readAttachment(p);
        this.attachments.push(a);
      } catch (e) {
        const name = p.split(/[\\/]/).pop() ?? p;
        toast(`Could not attach ${name}: ${e instanceof Error ? e.message : String(e)}`, "error");
      } finally {
        this.reading--;
      }
      this.renderChips();
    }
    this.refresh();
    this.textarea.focus();
  }

  /** Re-evaluates the Send/Stop button (call when busy state changes). */
  refresh(): void {
    const state = this.host.state();
    const empty = !this.textarea.value.trim() && this.attachments.length === 0;
    if (state === "busy") {
      setChildren(this.sendBtn, icon("stop", 16));
      this.sendBtn.setAttribute("aria-label", "Stop");
      this.sendBtn.title = "Stop";
      this.sendBtn.classList.add("stop");
      this.sendBtn.disabled = false;
    } else {
      setChildren(this.sendBtn, icon("send", 18));
      this.sendBtn.setAttribute("aria-label", "Send");
      this.sendBtn.title = "Send (Return)";
      this.sendBtn.classList.remove("stop");
      this.sendBtn.disabled = empty || this.reading > 0 || state === "elsewhere";
    }
    this.hint.textContent =
      state === "elsewhere"
        ? "Another chat is still answering. You can send when it finishes."
        : this.reading > 0
          ? "Reading the file..."
          : "Return to send, Shift+Return for a new line. Everything stays on this Mac.";
  }

  private async pick(): Promise<void> {
    try {
      const paths = await this.backend.pickFiles();
      if (paths.length) await this.addPaths(paths);
    } catch (e) {
      toast(`Could not open the file picker: ${e instanceof Error ? e.message : String(e)}`, "error");
    }
  }

  private autosize(): void {
    const ta = this.textarea;
    ta.style.height = "auto";
    const max = Math.max(120, Math.round(window.innerHeight * 0.4));
    ta.style.height = `${Math.min(ta.scrollHeight, max)}px`;
    ta.style.overflowY = ta.scrollHeight > max ? "auto" : "hidden";
  }

  private renderChips(): void {
    setChildren(
      this.chips,
      this.attachments.map((a, i) =>
        h(
          "span",
          { class: "att-chip" },
          icon(a.kind === "image" ? "image" : "file", 14),
          h("span", { class: "att-name", text: a.name }),
          h("span", { class: "att-size", text: fmtBytes(a.bytes) }),
          h(
            "button",
            {
              class: "att-remove",
              type: "button",
              "aria-label": `Remove ${a.name}`,
              onclick: () => {
                this.attachments.splice(i, 1);
                this.renderChips();
                this.refresh();
                this.textarea.focus();
              },
            },
            icon("close", 12),
          ),
        ),
      ),
    );
    this.chips.hidden = this.attachments.length === 0;
  }
}
