// Brain dials for one chat: a "Brain dials" button above the message box opens
// a small panel where dials can be switched on for this chat only. The choice
// is saved with the conversation (Conversation.dials) and sent with every
// message as overrides.dials, together with the dial's model (a dial works
// only for the model it was built for).
//
// The chat calls two things: `new ChatDialsButton(...)` (placed above the
// composer) and `chatDialOverrides(conv)` (spread into the RespondRequest).

import "../../styles/brain.css";
import type { Backend } from "../../backend";
import type { Dial, Overrides } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { icon } from "../icons";
import { type ChatDials, type Conversation, type Store, serializeConversation } from "../state";
import { announce } from "../toast";
import { getControls } from "./data";
import { helpButton } from "./explain";
import { errText } from "./run";
import { signed } from "./words";

/** The choice for a chat that does not exist yet (the first message creates it). */
let pending: ChatDials | null = null;
let pendingAt = 0;

/** A choice made on "New chat" moves into the conversation the first message creates. */
function adopt(conv: Conversation): void {
  if (pending && !conv.dials && conv.created >= pendingAt) {
    conv.dials = pending;
    pending = null;
  }
}

function choiceFor(conv: Conversation | null): ChatDials | null {
  if (!conv) return pending;
  adopt(conv);
  return conv.dials ?? null;
}

/**
 * Overrides for a message in `conv`: the chat's brain dials and their model, or
 * null when none are on.
 */
export function chatDialOverrides(conv: Conversation): Overrides | null {
  adopt(conv);
  const d = conv.dials;
  if (!d || d.on.length === 0) return null;
  return { model: d.model_id, dials: d.on.map((x) => ({ dial_id: x.dial_id, strength: x.strength })) };
}

/** The "Brain dials" button and its panel. */
export class ChatDialsButton {
  readonly el: HTMLElement;
  private btn: HTMLButtonElement;
  private panel = h("div", { class: "bx-cd-panel", role: "dialog", "aria-label": "Brain dials for this chat", hidden: true, tabindex: "-1" });
  private dials: Dial[] = [];
  private off: (() => void)[] = [];

  constructor(
    private backend: Backend,
    private store: Store,
  ) {
    this.btn = h("button", { class: "bx-cd-btn", type: "button", "aria-expanded": "false", "aria-haspopup": "dialog" });
    this.btn.addEventListener("click", () => (this.panel.hidden ? void this.open() : this.close(true)));
    this.panel.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        this.close(true);
      }
    });
    this.el = h("div", { class: "bx-cd" }, this.btn, this.panel);
    this.off.push(
      store.on("current", () => {
        this.close(false);
        this.renderButton();
      }),
    );
    const onDoc = (e: Event) => {
      if (!this.panel.hidden && !this.el.contains(e.target as Node)) this.close(false);
    };
    document.addEventListener("pointerdown", onDoc, true);
    this.off.push(() => document.removeEventListener("pointerdown", onDoc, true));
    this.renderButton();
  }

  destroy(): void {
    for (const f of this.off) f();
    this.el.remove();
  }

  private choice(): ChatDials | null {
    return choiceFor(this.store.current);
  }

  private renderButton(): void {
    const c = this.choice();
    const n = c?.on.length ?? 0;
    setChildren(this.btn, icon("sliders", 14), h("span", { text: n ? `Brain dials: ${n} on` : "Brain dials" }));
    this.btn.classList.toggle("on", n > 0);
    this.btn.title = n ? `This chat uses ${this.store.modelName(c!.model_id)} with ${n} brain dial${n === 1 ? "" : "s"} on.` : "Switch brain dials on for this chat";
  }

  private async open(): Promise<void> {
    this.panel.hidden = false;
    this.btn.setAttribute("aria-expanded", "true");
    setChildren(this.panel, h("p", { class: "bx-cd-note" }, h("span", { class: "spinner small" }), " Loading your dials..."));
    try {
      this.dials = (await getControls(this.backend)).dials;
    } catch (e) {
      setChildren(this.panel, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not load your brain dials: ${errText(e)}` })));
      return;
    }
    if (this.panel.hidden) return;
    this.renderPanel();
    this.panel.focus();
  }

  private close(focusButton: boolean): void {
    if (this.panel.hidden) return;
    this.panel.hidden = true;
    this.btn.setAttribute("aria-expanded", "false");
    if (focusButton) this.btn.focus();
  }

  private setChoice(next: ChatDials | null): void {
    const conv = this.store.current;
    const value = next && next.on.length ? next : null;
    if (conv) {
      conv.dials = value;
      void this.backend.saveConversation(conv.id, serializeConversation(conv)).catch(() => {});
    } else {
      pending = value;
      pendingAt = Date.now();
    }
    this.renderButton();
  }

  private renderPanel(): void {
    const head = h("div", { class: "bx-cd-head" }, h("strong", { text: "Brain dials for this chat" }), helpButton("dial"));
    if (this.dials.length === 0) {
      setChildren(this.panel, head, h("p", { class: "bx-cd-note", text: "You have no brain dials yet. Make one on the Brain dials screen, then switch it on here." }));
      return;
    }
    const choice = this.choice();
    const rows = this.dials.map((d) => {
      const on = choice?.on.find((x) => x.dial_id === d.id);
      const otherModel = !!choice && choice.on.length > 0 && choice.model_id !== d.model_id;
      const installed = this.store.models.length === 0 || this.store.models.some((m) => m.id === d.model_id && m.installed);
      const id = `bx-cd-${d.id}`;
      const box = h("input", { type: "checkbox", id, checked: !!on, disabled: (otherModel && !on) || !installed }) as HTMLInputElement;
      const slider = h("input", { type: "range", min: "-4", max: "4", step: "0.1", value: String(on?.strength ?? d.recommended_strength), class: "bx-slider", "aria-label": `Strength of ${d.name}`, hidden: !on }) as HTMLInputElement;
      const val = h("output", { class: "bx-strength-val", text: signed(Number(slider.value)), hidden: !on });
      const model = this.store.modelName(d.model_id);
      const note = !installed ? `${model} is not installed.` : otherModel && !on ? `Built for ${model}. Turn the other dials off first: one chat uses one model.` : `For ${model}. Suggested ${signed(d.recommended_strength)}.`;
      box.addEventListener("change", () => {
        const cur = this.choice();
        const list = (cur?.on ?? []).filter((x) => x.dial_id !== d.id);
        if (box.checked) list.push({ dial_id: d.id, strength: Number(slider.value) });
        this.setChoice(list.length ? { model_id: d.model_id, on: list } : null);
        announce(box.checked ? `${d.name} is on for this chat.` : `${d.name} is off.`);
        this.renderPanel();
        this.panel.querySelector<HTMLInputElement>(`#${CSS.escape(id)}`)?.focus();
      });
      slider.addEventListener("input", () => {
        val.textContent = signed(Number(slider.value));
      });
      slider.addEventListener("change", () => {
        const cur = this.choice();
        if (!cur) return;
        this.setChoice({ ...cur, on: cur.on.map((x) => (x.dial_id === d.id ? { ...x, strength: Math.round(Number(slider.value) * 10) / 10 } : x)) });
      });
      return h(
        "li",
        { class: `bx-cd-row${on ? " on" : ""}` },
        h("label", { class: "bx-cd-label", for: id }, box, h("span", { class: "bx-cd-name", text: d.name })),
        h("div", { class: "bx-cd-strength" }, slider, val),
        h("p", { class: "bx-cd-note small", text: note }),
      );
    });
    const active = choice && choice.on.length ? this.store.modelName(choice.model_id) : null;
    setChildren(
      this.panel,
      head,
      h("ul", { class: "bx-cd-list" }, rows),
      h(
        "p",
        { class: "bx-cd-note small" },
        active
          ? `Applies to this chat only, from your next message. While a dial is on, this chat answers with ${active}, the model the dial was built for.`
          : "Applies to this chat only, from your next message. Strong settings can make answers ramble or break.",
      ),
    );
  }
}
