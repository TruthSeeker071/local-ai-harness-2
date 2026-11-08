// "Try it": sends one test message as an assistant (sendMessage with
// assistant_id) and shows the answer as it streams. The test is not saved as
// a chat. It uses the saved version of the assistant, so unsaved edits are
// saved first on request.

import type { AppEvent, Backend } from "../../backend";
import { errText } from "../controls/widgets";
import { h, newId, setChildren } from "../dom";
import { renderMarkdown } from "../markdown";

export interface TryHost {
  backend: Backend;
  assistantId(): string;
  assistantName(): string;
  /** True when the assistant has unsaved changes (or was never saved). */
  unsaved(): boolean;
  /** Saves the draft; rejects with the problems. */
  save(): Promise<void>;
  modelName(id: string): string;
}

const SUGGESTIONS = ["Explain what a black hole is.", "Give me three tips for a job interview.", "Is coffee bad for your health?"];

export class TryIt {
  readonly el: HTMLElement;
  private input = h("textarea", { class: "text-input try-input", rows: "2", placeholder: "Type a test message", "aria-label": "Test message" });
  private sendBtn = h("button", { class: "btn primary", type: "button" }, "Send");
  private stopBtn = h("button", { class: "btn", type: "button", hidden: true }, "Stop");
  private notice = h("div", { class: "try-notice" });
  private status = h("p", { class: "try-status muted small", role: "status", "aria-live": "polite" });
  private answer = h("div", { class: "try-answer markdown", hidden: true });
  private foot = h("p", { class: "try-foot muted small" });
  private stream: string | null = null;
  private text = "";
  private frame = 0;
  private unsub: Promise<() => void> | null = null;

  constructor(private host: TryHost) {
    this.sendBtn.addEventListener("click", () => void this.send());
    this.stopBtn.addEventListener("click", () => void this.stop());
    this.input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        void this.send();
      }
    });
    this.el = h(
      "div",
      { class: "try card-inset", role: "region", "aria-labelledby": "try-title" },
      h("h3", { class: "sub-title", id: "try-title", text: "Try it" }),
      h("p", { class: "muted small", text: "Send a test message and see how this assistant answers. Tests do not appear in your chats." }),
      this.notice,
      h(
        "div",
        { class: "try-suggest" },
        SUGGESTIONS.map((s) =>
          h(
            "button",
            {
              class: "chip-btn",
              type: "button",
              onclick: () => {
                this.input.value = s;
                this.input.focus();
              },
            },
            s,
          ),
        ),
      ),
      this.input,
      h("div", { class: "try-actions" }, this.sendBtn, this.stopBtn),
      this.status,
      this.answer,
      this.foot,
    );
    this.refresh();
  }

  /** Re-draws the "unsaved" notice. */
  refresh(): void {
    if (this.host.unsaved()) {
      setChildren(
        this.notice,
        h(
          "p",
          { class: "info-box" },
          "Try it uses the saved version of this assistant. ",
          h("button", { class: "link-btn", type: "button", onclick: () => void this.saveThenSend() }, "Save and try"),
        ),
      );
    } else this.notice.replaceChildren();
  }

  private async saveThenSend(): Promise<void> {
    try {
      await this.host.save();
    } catch (e) {
      this.status.textContent = `Could not save: ${errText(e)}`;
      return;
    }
    this.refresh();
    await this.send();
  }

  private listen(): Promise<() => void> {
    this.unsub ??= this.host.backend.onEvent((env) => {
      if (env.stream_id === this.stream) this.onEvent(env.event);
    });
    return this.unsub;
  }

  private async send(): Promise<void> {
    const text = this.input.value.trim();
    if (!text) {
      this.input.focus();
      return;
    }
    if (this.stream) return;
    await this.listen();
    this.stream = newId();
    this.text = "";
    this.answer.hidden = true;
    this.answer.replaceChildren();
    this.foot.textContent = "";
    this.status.textContent = "Picking a model...";
    this.busy(true);
    try {
      await this.host.backend.sendMessage(this.stream, {
        history: [],
        text,
        files: [],
        images: [],
        allow_download: false,
        force_solo: true,
        assistant_id: this.host.assistantId(),
      });
    } catch (e) {
      this.finish(`Could not send: ${errText(e)}`);
    }
  }

  private async stop(): Promise<void> {
    if (!this.stream) return;
    try {
      await this.host.backend.cancelStream(this.stream);
    } catch {
      this.finish("Stopped.");
    }
  }

  private busy(on: boolean): void {
    this.sendBtn.disabled = on;
    this.stopBtn.hidden = !on;
  }

  private finish(status: string): void {
    this.stream = null;
    this.busy(false);
    this.status.textContent = status;
  }

  private draw(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.answer.hidden = !this.text;
      setChildren(this.answer, renderMarkdown(this.text, { openLink: (u) => void this.host.backend.openExternal(u) }));
    });
  }

  private onEvent(e: AppEvent): void {
    switch (e.type) {
      case "decided":
        this.status.textContent = `${this.host.modelName(e.decision.pick.model_id)} is answering as ${this.host.assistantName()}...`;
        break;
      case "engine_loading":
        this.status.textContent = `Loading ${this.host.modelName(e.model_id)}...`;
        break;
      case "reasoning":
        this.status.textContent = "Thinking first...";
        break;
      case "delta":
        this.text += e.text;
        this.draw();
        break;
      case "needs_download":
        this.finish(`This needs ${e.name}, which is not downloaded yet. Send a message in Chat to download it.`);
        break;
      case "done":
        this.text = e.reply.text || this.text;
        this.draw();
        this.foot.textContent = `Answered by ${e.reply.model_name} as ${this.host.assistantName()} in ${e.reply.secs.toFixed(1)} s.`;
        this.finish("");
        break;
      case "error":
        this.finish(e.message === "cancelled" ? "Stopped." : `Something went wrong: ${e.message}`);
        break;
      default:
        break;
    }
  }

  dispose(): void {
    if (this.stream) void this.host.backend.cancelStream(this.stream).catch(() => undefined);
    if (this.frame) cancelAnimationFrame(this.frame);
    void this.unsub?.then((off) => off());
  }
}
