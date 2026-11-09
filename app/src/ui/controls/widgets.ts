// Building blocks for the Controls, Assistants and History screens: "?"
// explainers, sections with "Reset to default", knob controls (slider,
// choice, switch, number) with an "Automatic" state, the Save bar that lists
// unsaved changes in plain words, and a confirmation dialog.

import "../../styles/controls.css";
import type { Change, Knob } from "../../backend";
import { h, setChildren, trapFocus, type Child } from "../dom";
import { fmtKnobValue, fmtNum, knobTitle, plainLabel, type ChangeDraft } from "./model";

let seq = 0;

/** A unique element id. */
export function uid(prefix: string): string {
  seq += 1;
  return `${prefix}-${seq}`;
}

export function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}

/** A "?" button and the explainer paragraph it shows and hides. */
export function help(topic: string, ...content: Child[]): { button: HTMLButtonElement; panel: HTMLElement } {
  const id = uid("help");
  const panel = h("div", { class: "help-panel", id, hidden: true }, ...content);
  const button = h("button", {
    class: "help-btn",
    type: "button",
    "aria-expanded": "false",
    "aria-controls": id,
    "aria-label": `What is ${topic}?`,
    title: `What is ${topic}?`,
    text: "?",
  });
  button.addEventListener("click", () => {
    const open = panel.hidden;
    panel.hidden = !open;
    button.setAttribute("aria-expanded", String(open));
  });
  return { button, panel };
}

export interface SectionOpts {
  id: string;
  title: string;
  /** One plain sentence under the title. */
  lead: string;
  /** The "?" explainer. */
  explain?: string;
  /** Shows "Reset to default" (changes the draft only). */
  onReset?: () => void;
}

/** A screen section: title, "?", lead sentence, optional reset, body. */
export function section(o: SectionOpts, ...body: Child[]): HTMLElement {
  const titleId = `${o.id}-title`;
  const hp = o.explain ? help(o.title, h("p", { text: o.explain })) : null;
  const reset = o.onReset
    ? h("button", { class: "link-btn small sec-reset", type: "button", onclick: o.onReset, "aria-label": `Reset ${o.title} to default` }, "Reset to default")
    : null;
  return h(
    "section",
    { class: "ctl-section", id: o.id, "aria-labelledby": titleId },
    h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: titleId, text: o.title }), hp?.button, h("span", { class: "sec-spacer" }), reset),
    h("p", { class: "sec-lead", text: o.lead }),
    hp?.panel,
    ...body,
  );
}

export interface KnobOpts {
  /** Null allowed: an "Automatic" checkbox stands for it. */
  nullable?: boolean;
  /** What null means ("Same as the main setting (0.7)"). Defaults to "Automatic (default)". */
  autoText?: string;
  /** The value in words (priorities: "Very important"). */
  words?: (v: number) => string;
  /** Hide the effect line. */
  compact?: boolean;
}

/** A control for one knob, from its descriptor. Calls `change` with the new value (null = automatic). */
export function knobControl(k: Knob, value: unknown, change: (v: unknown) => void, o: KnobOpts = {}): HTMLElement {
  const id = uid("knob");
  const effectId = `${id}-effect`;
  const hp = help(plainLabel(k), h("p", { text: k.explain }), h("p", { class: "muted", text: `Technical name: ${k.technical}.` }));
  const valueEl = h("span", { class: "knob-value" });
  const label = h("label", { class: "knob-label", for: id }, plainLabel(k), k.technical && !k.label.includes("(") ? h("span", { class: "knob-tech", text: ` (${k.technical})` }) : null);
  const head = h("div", { class: "knob-head" }, label, hp.button, valueEl);
  const effect = o.compact ? null : h("p", { class: "knob-effect", id: effectId, text: k.effect });
  const wrap = h("div", { class: `knob knob-${k.kind}` }, head);
  const autoLabel = () => o.autoText ?? `Automatic (${fmtKnobValue(k, k.default)})`;

  if (k.kind === "slider") {
    const def = typeof k.default === "number" ? k.default : (k.min ?? 0);
    const cur = typeof value === "number" ? value : null;
    const input = h("input", {
      type: "range",
      id,
      class: "knob-range",
      min: String(k.min ?? 0),
      max: String(k.max ?? 1),
      step: String(k.step ?? 0.01),
      value: String(cur ?? def),
      "aria-describedby": effect ? effectId : null,
    });
    const auto = o.nullable ? h("input", { type: "checkbox", class: "knob-auto-input", checked: cur === null, "aria-label": `${plainLabel(k)}: automatic` }) : null;
    const show = () => {
      const isAuto = auto?.checked ?? false;
      const v = Number(input.value);
      const text = isAuto ? autoLabel() : o.words ? `${o.words(v)} (${fmtNum(v)})` : fmtNum(v);
      valueEl.textContent = text;
      input.setAttribute("aria-valuetext", text);
      wrap.classList.toggle("is-auto", isAuto);
      const span = (k.max ?? 1) - (k.min ?? 0) || 1;
      input.style.setProperty("--fill", `${((v - (k.min ?? 0)) / span) * 100}%`);
    };
    input.addEventListener("input", () => {
      if (auto) auto.checked = false;
      show();
      change(Number(input.value));
    });
    auto?.addEventListener("change", () => {
      if (auto.checked) {
        input.value = String(def);
        change(null);
      } else change(Number(input.value));
      show();
    });
    const ends = h("div", { class: "knob-ends", "aria-hidden": "true" }, h("span", { text: fmtNum(k.min ?? 0) }), h("span", { text: fmtNum(k.max ?? 1) }));
    wrap.append(
      h("div", { class: "knob-row" }, h("div", { class: "knob-track" }, input, ends), auto ? h("label", { class: "knob-auto" }, auto, "Automatic") : null),
    );
    show();
  } else if (k.kind === "number") {
    const input = h("input", {
      type: "number",
      id,
      class: "text-input knob-number",
      min: k.min === null ? null : String(k.min),
      max: k.max === null ? null : String(k.max),
      step: k.step === null ? null : String(k.step),
      value: typeof value === "number" ? String(value) : "",
      placeholder: fmtKnobValue(k, null),
      inputmode: "numeric",
      "aria-describedby": effect ? effectId : null,
    });
    const warn = h("span", { class: "field-warn", role: "status" });
    const show = () => {
      const raw = input.value.trim();
      valueEl.textContent = raw === "" ? fmtKnobValue(k, null) : raw;
      const n = Number(raw);
      warn.textContent = raw !== "" && (!isFinite(n) || (k.min !== null && n < k.min) || (k.max !== null && n > k.max)) ? `Use a number from ${fmtNum(k.min ?? 0)} to ${fmtNum(k.max ?? 0)}.` : "";
    };
    input.addEventListener("input", () => {
      show();
      const raw = input.value.trim();
      change(raw === "" ? null : Math.round(Number(raw)));
    });
    const clear = h("button", {
      class: "link-btn small",
      type: "button",
      onclick: () => {
        input.value = "";
        show();
        change(null);
        input.focus();
      },
    }, o.nullable === false ? null : "Clear");
    wrap.append(h("div", { class: "knob-row" }, input, o.nullable === false ? null : clear, warn));
    show();
  } else if (k.kind === "choice") {
    const name = uid("choice");
    const cur = typeof value === "string" ? value : String(k.default);
    const group = h(
      "div",
      { class: "segmented", role: "radiogroup", "aria-labelledby": `${id}-l` },
      k.choices.map(([val, text]) => {
        const input = h("input", { type: "radio", name, value: val, checked: val === cur, class: "seg-input" });
        input.addEventListener("change", () => {
          if (!input.checked) return;
          valueEl.textContent = text;
          change(val);
        });
        return h("label", { class: "seg" }, input, h("span", { text }));
      }),
    );
    label.id = `${id}-l`;
    label.removeAttribute("for");
    valueEl.textContent = k.choices.find(([v]) => v === cur)?.[1] ?? cur;
    valueEl.hidden = true;
    wrap.append(group);
  } else {
    const input = h("input", { type: "checkbox", role: "switch", id, class: "switch-input", checked: value === true || (value === null && k.default === true) });
    input.addEventListener("change", () => change(input.checked));
    head.replaceChildren(
      h("label", { class: "switch-row knob-switch", for: id }, h("span", { class: "knob-label" }, plainLabel(k)), input, h("span", { class: "switch", "aria-hidden": "true" })),
      hp.button,
    );
  }
  if (effect) wrap.append(effect);
  wrap.append(hp.panel);
  return wrap;
}

/** "Doesn't matter" ... "Very important" for a 0..2 priority. */
export function priorityWords(v: number): string {
  if (v < 0.05) return "Doesn't matter";
  if (v < 0.75) return "Matters a little";
  if (v < 1.25) return "Normal";
  if (v < 1.75) return "Important";
  return "Very important";
}

/** A labeled on/off switch with an optional description. */
export function switchControl(label: string, checked: boolean, change: (v: boolean) => void, description?: string): HTMLElement {
  const id = uid("sw");
  const input = h("input", { type: "checkbox", role: "switch", id, class: "switch-input", checked, "aria-describedby": description ? `${id}-d` : null });
  input.addEventListener("change", () => change(input.checked));
  return h(
    "div",
    { class: "switch-block" },
    h("label", { class: "switch-row", for: id }, h("span", { class: "switch-label", text: label }), input, h("span", { class: "switch", "aria-hidden": "true" })),
    description ? h("p", { class: "switch-desc", id: `${id}-d`, text: description }) : null,
  );
}

/** Radio buttons that look like a segmented control. */
export function segmented<T extends string>(label: string, options: { value: T; label: string; help?: string }[], value: T, change: (v: T) => void): HTMLElement {
  const name = uid("seg");
  return h(
    "div",
    { class: "segmented", role: "radiogroup", "aria-label": label },
    options.map((o) => {
      const input = h("input", { type: "radio", name, value: o.value, checked: o.value === value, class: "seg-input" });
      input.addEventListener("change", () => input.checked && change(o.value));
      return h("label", { class: "seg", title: o.help ?? null }, input, h("span", { text: o.label }));
    }),
  );
}

// ---- Save bar ------------------------------------------------------------------

export interface SaveBarHost {
  save(): Promise<void>;
  discard(): void;
  /** Puts one unsaved change back. */
  revert(c: ChangeDraft): void;
  /** Link to the History screen. */
  history(): void;
}

/** The bar at the bottom of a screen: unsaved changes in plain words, Discard, Save; then what was saved. */
export class SaveBar {
  readonly el = h("div", { class: "save-bar", role: "region", "aria-label": "Unsaved changes" });
  private open = false;
  private busy = false;
  private pending: ChangeDraft[] = [];
  private problems: string[] = [];
  private saved: Change[] | null = null;
  private error = "";

  constructor(private host: SaveBarHost) {
    this.render();
  }

  update(pending: ChangeDraft[], problems: string[]): void {
    this.pending = pending;
    this.problems = problems;
    if (pending.length) this.saved = null;
    this.error = "";
    this.render();
  }

  showSaved(changes: Change[]): void {
    this.saved = changes;
    this.open = false;
    this.render();
  }

  private async doSave(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    this.error = "";
    this.render();
    try {
      await this.host.save();
    } catch (e) {
      this.error = `Could not save: ${errText(e)}`;
    } finally {
      this.busy = false;
      this.render();
    }
  }

  private render(): void {
    const n = this.pending.length;
    if (n === 0) {
      if (this.saved) {
        const s = this.saved;
        setChildren(
          this.el,
          h(
            "div",
            { class: "save-done", role: "status" },
            h("strong", { text: s.length ? `Saved. ${s.length === 1 ? "1 change" : `${s.length} changes`} made:` : "Saved. Nothing needed to change." }),
            s.length ? h("ul", { class: "change-list" }, s.map((c) => h("li", { text: c.what }))) : null,
            h(
              "div",
              { class: "save-actions" },
              h("button", { class: "btn small", type: "button", onclick: () => this.host.history() }, "See history and undo"),
              h("button", { class: "btn small", type: "button", onclick: () => { this.saved = null; this.render(); } }, "Dismiss"),
            ),
          ),
        );
      } else {
        setChildren(this.el, h("p", { class: "save-idle muted small", text: "Nothing to save. Changes here only take effect when you press Save." }));
      }
      this.el.classList.remove("has-pending");
      return;
    }
    this.el.classList.add("has-pending");
    const listId = uid("pending");
    const toggle = h("button", { class: "link-btn small", type: "button", "aria-expanded": String(this.open), "aria-controls": listId, onclick: () => { this.open = !this.open; this.render(); } }, this.open ? "Hide changes" : "Show changes");
    setChildren(
      this.el,
      this.open
        ? h(
            "ul",
            { class: "change-list pending", id: listId },
            this.pending.map((c) =>
              h("li", null, h("span", { text: c.what }), h("button", { class: "link-btn small", type: "button", "aria-label": `Undo: ${c.what}`, onclick: () => this.host.revert(c) }, "Undo")),
            ),
          )
        : null,
      this.problems.length ? h("ul", { class: "problem-list", role: "alert" }, this.problems.map((p) => h("li", { text: p }))) : null,
      this.error ? h("p", { class: "problem-list", role: "alert", text: this.error }) : null,
      h(
        "div",
        { class: "save-row" },
        h("span", { class: "save-count", role: "status", text: `${n === 1 ? "1 change" : `${n} changes`} not saved yet` }),
        toggle,
        h("span", { class: "sec-spacer" }),
        h("button", { class: "btn", type: "button", disabled: this.busy, onclick: () => this.host.discard() }, "Discard"),
        h("button", { class: "btn primary", type: "button", disabled: this.busy || this.problems.length > 0, onclick: () => void this.doSave() }, this.busy ? "Saving..." : "Save"),
      ),
    );
  }
}

// ---- Confirmation dialog -------------------------------------------------------

/** Asks before something big. Resolves true when confirmed; Escape cancels. */
export function confirmDialog(o: { title: string; text: string; confirm: string; danger?: boolean }): Promise<boolean> {
  return new Promise((resolve) => {
    const back = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const titleId = uid("dlg");
    let untrap = () => undefined as void;
    const done = (v: boolean) => {
      untrap();
      overlay.remove();
      if (back && document.contains(back)) back.focus();
      resolve(v);
    };
    const cancel = h("button", { class: "btn", type: "button", onclick: () => done(false) }, "Cancel");
    const ok = h("button", { class: `btn ${o.danger ? "danger" : "primary"}`, type: "button", onclick: () => done(true) }, o.confirm);
    const dialog = h(
      "div",
      { class: "modal", role: "alertdialog", "aria-modal": "true", "aria-labelledby": titleId, "aria-describedby": `${titleId}-t` },
      h("h2", { class: "modal-title", id: titleId, text: o.title }),
      h("p", { class: "modal-text", id: `${titleId}-t`, text: o.text }),
      h("div", { class: "modal-actions" }, cancel, ok),
    );
    dialog.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        done(false);
      }
    });
    const overlay = h("div", { class: "overlay modal-overlay", onclick: (e: Event) => e.target === overlay && done(false) }, dialog);
    document.body.appendChild(overlay);
    untrap = trapFocus(dialog);
    cancel.focus();
  });
}

/** Wraps a screen: a scrolling column with a header (title, plain lead sentence). */
export function screen(title: string, lead: string, ...body: Child[]): HTMLElement {
  return h("div", { class: "screen" }, h("div", { class: "screen-inner" }, h("header", { class: "screen-head" }, h("h1", { class: "screen-title", text: title }), h("p", { class: "screen-lead", text: lead })), ...body));
}

export { knobTitle };
