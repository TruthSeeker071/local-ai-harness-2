// X-ray tab 4, "Word by word": the answer shaded by how sure the model was of each
// word piece, the words it almost chose, "Rewrite from here", and the rewrites
// side by side with the version they came from.

import type { TokenInfo } from "../../backend/v2types";
import { h, newId, setChildren } from "../dom";
import { meter, note } from "./bits";
import { explainer, heading, section } from "./explain";
import type { TabCtx, TabView } from "./host";
import { choicesFor, firstWord, isBlank, isFormatting, LEVELS, levelOf, pct, shownIndex, showPiece, sureShare, versionName, versionOf, withoutBoldMarks } from "./model";

/** Least sure words offered as shortcuts. */
const SHORTCUTS = 5;
/** Characters of the shared start kept in the side-by-side view. */
const KEEP_START = 160;

export function wordsTab(ctx: TabCtx): TabView {
  return new WordsTab(ctx);
}

class WordsTab implements TabView {
  readonly el = h("div", { class: "xr-tab-body" });
  private textEl = h("div", { class: "xr-words-text", role: "group", "aria-label": "The answer, word by word. Use the arrow keys to move between words, Enter to pick one." });
  private panel = h("div", { class: "xr-word-panel", "aria-live": "polite" });
  private compareEl = h("section", { class: "xr-section xr-compare-wrap" });
  private selected: number | null;
  private pinned: boolean;
  private focusIdx = -1;
  private compareKey = "";
  private comparePick: number | null = null;
  private compareBodies: { idx: number; el: HTMLElement }[] = [];
  private compareStates: { idx: number; el: HTMLElement }[] = [];
  private tokensSeen = -1;
  private panelShown = "";

  constructor(private ctx: TabCtx) {
    this.selected = ctx.word;
    this.pinned = ctx.word !== null;
    this.textEl.addEventListener("keydown", (e) => this.onKey(e));
    this.textEl.addEventListener("click", (e) => this.onClick(e));
    this.textEl.addEventListener("mouseover", (e) => this.onHover(e));
    this.panel.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || this.selected === null) return;
      const word = this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${this.selected}"]`);
      if (!word) return;
      e.preventDefault();
      e.stopPropagation();
      word.focus();
    });
    this.render();
  }

  private get tokens(): TokenInfo[] {
    return versionOf(this.ctx.msg, this.ctx.version.index).tokens;
  }

  private render(): void {
    const v = this.ctx.version;
    const toks = this.tokens;
    const el = this.el;
    el.replaceChildren();
    el.append(this.lead(toks));
    if (!toks.length) {
      el.append(
        note(
          v.status === "streaming"
            ? "The words appear here as they are written."
            : "How sure the model was of each word was not recorded for this answer. It may have been written before the X-ray existed, or word confidence was turned off in Controls.",
        ),
      );
      this.renderCompare();
      el.append(this.compareEl);
      return;
    }
    el.append(this.legend());
    this.renderText();
    this.renderPanel();
    el.append(h("div", { class: "xr-words-grid" }, h("div", { class: "xr-words-col" }, this.textEl, this.coverage()), this.panel));
    this.renderCompare();
    el.append(this.compareEl);
    el.append(
      section(
        "What the percentages mean",
        "confidence",
        h(
          "p",
          { class: "xr-plain" },
          "These are the model's own chances, before your answer-style dials. If a word shows 60%, the model gave it 6 chances in 10 at that spot. The dials then reshape these odds before a word is drawn (lower creativity makes the top choice even more likely, higher spreads the chances out), so the word actually drawn can be more or less likely than shown. ",
          h("strong", { text: "A high percentage means the model expected the word, not that the statement is true." }),
        ),
      ),
    );
  }

  private lead(toks: TokenInfo[]): HTMLElement {
    const lines: HTMLElement[] = [h("p", { text: "Each word piece is shaded by how sure the model was when it wrote it. Pick a word to see what else it almost wrote there, and rewrite the answer from that point." })];
    const share = sureShare(toks);
    const first = firstWord(toks);
    if (share !== null && first) {
      // In a rewrite, the word the user chose is not the model's own pick.
      const chosen = this.ctx.version.branch?.at === toks.indexOf(first);
      lines.push(
        h(
          "p",
          { class: "xr-lead-sub" },
          `It was very sure of ${pct(share)} of the word pieces. Its first word, `,
          h("strong", { text: `"${showPiece(first.text)}"` }),
          chosen ? `, is the word you chose (the model gave it ${pct(first.prob)}).` : `, had a ${pct(first.prob)} chance.`,
        ),
      );
    }
    return h("div", { class: "xr-lead" }, lines);
  }

  private legend(): HTMLElement {
    const { button, panel } = explainer("confidence");
    return h(
      "div",
      { class: "xr-legend-wrap" },
      h(
        "div",
        { class: "xr-head" },
        h("ul", { class: "xr-word-legend", "aria-label": "Legend" }, LEVELS.map((l) => h("li", null, h("span", { class: `xr-w l${l.level}`, text: "word" }), h("span", { text: `${l.name} (${l.range})` })))),
        button,
      ),
      panel,
    );
  }

  /** Index of the first clickable piece at or after `from` going in `dir`, or -1. */
  private nextClickable(from: number, dir: 1 | -1): number {
    const toks = this.tokens;
    for (let i = from; i >= 0 && i < toks.length; i += dir) if (!isBlank(toks[i]!.text)) return i;
    return -1;
  }

  private renderText(): void {
    const toks = this.tokens;
    this.tokensSeen = toks.length;
    if (this.focusIdx < 0 || this.focusIdx >= toks.length) this.focusIdx = this.selected ?? this.nextClickable(0, 1);
    const frag: Node[] = [];
    // Markdown as the chat draws it: "**" marks are drawn faintly (still
    // clickable: the model chose them too), the words between them in bold.
    let bold = false;
    toks.forEach((t, i) => {
      if (isBlank(t.text)) {
        frag.push(document.createTextNode(t.text));
        return;
      }
      const lead = /^\s*/.exec(t.text)![0];
      const trail = /\s*$/.exec(t.text.slice(lead.length))![0];
      const core = t.text.slice(lead.length, t.text.length - trail.length);
      if (lead) frag.push(document.createTextNode(lead));
      const lv = levelOf(t.prob);
      const fmt = isFormatting(core);
      const forced = this.ctx.version.branch?.at === i;
      if (fmt && (core === "**" || core === "__")) bold = !bold;
      frag.push(
        h("span", {
          class: `xr-w l${lv}${fmt ? " fmt" : bold ? " b" : ""}${forced ? " forced" : ""}${i === this.selected ? " selected" : ""}`,
          role: "button",
          tabindex: i === this.focusIdx ? "0" : "-1",
          "data-i": String(i),
          title: forced
            ? `You chose this word (the model gave it ${pct(t.prob)})`
            : fmt
              ? "Formatting mark: the chat does not show it, it draws the text bold, as a heading or as code"
              : null,
          "aria-label": forced
            ? `"${core}", the word you chose; the model gave it ${pct(t.prob)}`
            : `"${core}"${fmt ? " (formatting mark)" : ""}, ${pct(t.prob)} sure, ${LEVELS[lv]!.name.toLowerCase()}`,
          "aria-current": i === this.selected ? "true" : null,
          text: core,
        }),
      );
      if (trail) frag.push(document.createTextNode(trail));
    });
    setChildren(this.textEl, frag);
    this.textEl.classList.toggle("streaming", this.ctx.version.status === "streaming");
  }

  private coverage(): HTMLElement | null {
    const v = this.ctx.version;
    if (v.status === "streaming") return null;
    const joined = this.tokens.map((t) => t.text).join("");
    if (joined.trim() === v.text.trim()) return null;
    return note("The word-by-word record covers only part of this answer (for team answers, the lead's final write-up).");
  }

  private wordAt(target: EventTarget | null): number | null {
    const el = target instanceof Element ? target.closest<HTMLElement>(".xr-w[data-i]") : null;
    return el ? Number(el.dataset.i) : null;
  }

  private onClick(e: MouseEvent): void {
    const i = this.wordAt(e.target);
    if (i === null) return;
    this.pick(i, true);
  }

  private onHover(e: MouseEvent): void {
    if (this.pinned) return;
    const i = this.wordAt(e.target);
    if (i === null || i === this.selected) return;
    this.selected = i;
    this.markSelected();
    this.renderPanel();
  }

  private onKey(e: KeyboardEvent): void {
    const cur = this.wordAt(e.target);
    if (cur === null) return;
    let next = -1;
    switch (e.key) {
      case "ArrowRight":
      case "ArrowDown":
        next = this.nextClickable(cur + 1, 1);
        break;
      case "ArrowLeft":
      case "ArrowUp":
        next = this.nextClickable(cur - 1, -1);
        break;
      case "Home":
        next = this.nextClickable(0, 1);
        break;
      case "End":
        next = this.nextClickable(this.tokens.length - 1, -1);
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        this.pick(cur, true);
        // Keyboard users land on the choices; Escape there comes back to the word.
        this.panel.querySelector<HTMLInputElement>("input[type=radio]:checked")?.focus();
        return;
      case "Escape":
        if (this.pinned) {
          e.preventDefault();
          e.stopPropagation();
          this.pinned = false;
          this.selected = null;
          this.markSelected();
          this.renderPanel();
        }
        return;
      default:
        return;
    }
    e.preventDefault();
    if (next >= 0) this.moveFocus(next);
  }

  private moveFocus(i: number): void {
    const old = this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${this.focusIdx}"]`);
    const el = this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${i}"]`);
    if (!el) return;
    old?.setAttribute("tabindex", "-1");
    el.setAttribute("tabindex", "0");
    this.focusIdx = i;
    el.focus();
    if (!this.pinned) {
      this.selected = i;
      this.markSelected();
      this.renderPanel();
    }
  }

  /** Selects word `i`; `pin` keeps it selected while the mouse moves on. */
  pick(i: number, pin: boolean): void {
    this.selected = i;
    this.pinned = pin;
    this.markSelected();
    this.renderPanel();
    const el = this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${i}"]`);
    if (el) {
      this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${this.focusIdx}"]`)?.setAttribute("tabindex", "-1");
      el.setAttribute("tabindex", "0");
      this.focusIdx = i;
    }
    if (window.matchMedia("(max-width: 760px)").matches) this.panel.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }

  private markSelected(): void {
    for (const el of this.textEl.querySelectorAll<HTMLElement>(".xr-w.selected")) {
      el.classList.remove("selected");
      el.removeAttribute("aria-current");
    }
    if (this.selected === null) return;
    const el = this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${this.selected}"]`);
    el?.classList.add("selected");
    el?.setAttribute("aria-current", "true");
  }

  private renderPanel(): void {
    this.panelShown = this.panelKey();
    const toks = this.tokens;
    const i = this.selected;
    const t = i !== null ? toks[i] : undefined;
    if (i === null || !t) {
      setChildren(this.panel, this.placeholder(toks));
      return;
    }
    const { choices, rest } = choicesFor(t);
    const lv = levelOf(t.prob);
    const name = `xr-alt-${newId()}`;
    let chosen: string | null = null;
    const custom = h("input", { class: "xr-custom", type: "text", "aria-label": "Your own word", placeholder: "your own word", maxlength: "40" });
    const v = this.ctx.version;
    const busy = this.ctx.host.isBusy();
    const streaming = v.status === "streaming";
    const go = h("button", { class: "btn primary", type: "button", disabled: true }, "Rewrite from here");
    const why = h("p", { class: "xr-rw-hint" });
    const lead = /^\s*/.exec(t.text)![0];
    const refresh = (): void => {
      const own = chosen === "\u0000custom";
      const word = own ? (custom.value.trim() ? lead + custom.value.trim() : null) : chosen;
      go.disabled = busy || streaming || word === null || word === t.text;
      if (streaming) why.textContent = "Wait until this version is finished.";
      else if (busy) why.textContent = "Wait for the current answer to finish.";
      else if (word === null || word === t.text) why.textContent = "Pick another word above (or type your own) to rewrite the answer from here.";
      else why.textContent = `Keeps everything before this spot, writes "${showPiece(word)}" here, and lets the same model carry on. The ${versionName(v.index).toLowerCase()} stays as it is.`;
      go.dataset.word = word ?? "";
    };
    const radios = choices.map((c) =>
      h(
        "li",
        { class: `xr-alt${c.written ? " written" : ""}` },
        h(
          "label",
          null,
          h("input", {
            type: "radio",
            name,
            value: c.text,
            checked: c.written,
            onchange: () => {
              chosen = c.written ? null : c.text;
              refresh();
            },
          }),
          h("span", { class: "xr-alt-word" }, `"${showPiece(c.text)}"`, c.written ? h("span", { class: "xr-alt-tag", text: " (written)" }) : null),
          meter(c.prob, `${pct(c.prob)} chance`, `xr-alt-bar l${levelOf(c.prob)}`),
          h("span", { class: "xr-alt-pct", text: pct(c.prob) }),
        ),
      ),
    );
    const ownRow = h(
      "li",
      { class: "xr-alt own" },
      h(
        "label",
        null,
        h("input", {
          type: "radio",
          name,
          value: "",
          onchange: () => {
            chosen = "\u0000custom";
            refresh();
            custom.focus();
          },
        }),
        h("span", { class: "xr-alt-word", text: "Your own:" }),
      ),
      custom,
    );
    custom.addEventListener("input", () => {
      const radio = ownRow.querySelector<HTMLInputElement>("input[type=radio]")!;
      if (!radio.checked) {
        radio.checked = true;
        chosen = "\u0000custom";
      }
      refresh();
    });
    custom.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !go.disabled) go.click();
    });
    go.addEventListener("click", () => {
      const word = go.dataset.word;
      if (!word || go.disabled) return;
      this.ctx.host.rewrite(this.ctx.msg, v.index, i, word);
      this.comparePick = null;
      this.compareKey = "";
      this.update();
      this.compareEl.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
    const { button: altHelp, panel: altPanel } = explainer("alternatives");
    const { button: rwHelp, panel: rwPanel } = explainer("rewrite");
    refresh();
    setChildren(
      this.panel,
      h(
        "div",
        { class: "xr-word-card" },
        h("div", { class: "xr-word-top" }, h("span", { class: `xr-word-big xr-w l${lv}`, text: showPiece(t.text) }), h("span", { class: "xr-word-sure", text: `${pct(t.prob)} sure` })),
        h("p", { class: "xr-word-sub", text: `${LEVELS[lv]!.name}. Word piece ${i + 1} of ${toks.length}.` }),
        h("div", { class: "xr-head" }, h("h4", { class: "xr-h", text: "What it could have written here" }), altHelp),
        altPanel,
        choices.length > 1
          ? h("fieldset", { class: "xr-alts-set" }, h("legend", { class: "sr-only", text: "Choose a word" }), h("ul", { class: "xr-alts" }, radios, rest > 0.0005 ? h("li", { class: "xr-alt rest" }, h("span", { class: "xr-alt-word", text: "Everything else" }), meter(rest, `${pct(rest)} chance`, "xr-alt-bar l3"), h("span", { class: "xr-alt-pct", text: pct(rest) })) : null, ownRow))
          : h("fieldset", { class: "xr-alts-set" }, h("legend", { class: "sr-only", text: "Choose a word" }), note("The engine did not report other choices for this piece."), h("ul", { class: "xr-alts" }, radios, ownRow)),
        h("div", { class: "xr-rw" }, go, rwHelp),
        rwPanel,
        why,
        h(
          "div",
          { class: "xr-word-links" },
          h("button", { class: "link-btn", type: "button", onclick: () => this.ctx.goTo("brain", i) }, "Brain scan at this word"),
          this.pinned
            ? h(
                "button",
                {
                  class: "link-btn",
                  type: "button",
                  onclick: () => {
                    this.pinned = false;
                    this.selected = null;
                    this.markSelected();
                    this.renderPanel();
                  },
                },
                "Clear",
              )
            : null,
        ),
      ),
    );
  }

  private placeholder(toks: TokenInfo[]): HTMLElement {
    const least = toks
      .map((t, i) => ({ t, i }))
      .filter((x) => !isBlank(x.t.text) && /[A-Za-z0-9]/.test(x.t.text))
      .sort((a, b) => a.t.prob - b.t.prob)
      .slice(0, SHORTCUTS)
      .sort((a, b) => a.i - b.i);
    return h(
      "div",
      { class: "xr-word-card empty" },
      h("p", { class: "xr-plain", text: "Point at or click a word in the answer to see the other words the model almost wrote there." }),
      least.length
        ? h(
            "div",
            null,
            h("p", { class: "xr-word-sub", text: "The words it was least sure of:" }),
            h(
              "ul",
              { class: "xr-least" },
              least.map((x) =>
                h("li", null, h("button", { class: `xr-chip-btn`, type: "button", onclick: () => this.pick(x.i, true) }, h("span", { class: `xr-w l${levelOf(x.t.prob)}`, text: showPiece(x.t.text) }), h("span", { class: "muted", text: pct(x.t.prob) }))),
              ),
            ),
          )
        : null,
    );
  }

  // ---- rewrites side by side -------------------------------------------------------

  /** Pairs [from, rewrite] that involve the version on screen, newest first. */
  private pairs(): [number, number][] {
    const msg = this.ctx.msg;
    const me = this.ctx.version.index;
    const out: [number, number][] = [];
    (msg.branches ?? []).forEach((b, k) => {
      const idx = k + 1;
      if (b.from === me || idx === me) out.push([b.from, idx]);
    });
    return out.reverse();
  }

  private renderCompare(): void {
    const pairs = this.pairs();
    const msg = this.ctx.msg;
    if (!pairs.length) {
      this.compareKey = "";
      this.compareEl.hidden = true;
      return;
    }
    this.compareEl.hidden = false;
    const pick = pairs.find((p) => p[1] === this.comparePick) ?? pairs[0]!;
    const [a, b] = pick;
    const branch = msg.branches![b - 1]!;
    const key = `${pairs.map((p) => p.join(">")).join(",")}|${a}>${b}|${branch.status}|${versionOf(msg, a).status}|${shownIndex(msg)}`;
    if (key === this.compareKey) {
      for (const c of this.compareBodies) this.fillColumn(c.el, c.idx, b);
      return;
    }
    this.compareKey = key;
    this.compareBodies = [];
    this.compareStates = [];
    const chooser =
      pairs.length > 1
        ? h(
            "div",
            { class: "xr-seg", role: "group", "aria-label": "Rewrite to compare" },
            pairs.map(([, idx]) =>
              h(
                "button",
                {
                  class: "xr-seg-btn",
                  type: "button",
                  "aria-pressed": idx === b ? "true" : "false",
                  onclick: () => {
                    this.comparePick = idx;
                    this.renderCompare();
                  },
                },
                versionName(idx),
              ),
            ),
          )
        : null;
    const col = (idx: number): HTMLElement => {
      const v = versionOf(msg, idx);
      const shown = shownIndex(msg) === idx;
      const body = h("div", { class: "xr-compare-text" });
      this.fillColumn(body, idx, b);
      this.compareBodies.push({ idx, el: body });
      const state = h("span", { class: "xr-compare-state", text: stateWord(v.status) });
      this.compareStates.push({ idx, el: state });
      return h(
        "div",
        { class: `xr-compare-col${idx === b ? " new" : ""}` },
        h("div", { class: "xr-compare-head" }, h("strong", { text: versionName(idx) }), state),
        body,
        h(
          "div",
          { class: "xr-compare-actions" },
          h(
            "button",
            { class: "btn small", type: "button", disabled: shown || v.status === "streaming", "aria-pressed": shown ? "true" : "false", onclick: () => this.ctx.host.showVersion(msg, idx) },
            shown ? "Shown in the chat" : "Show this in the chat",
          ),
          idx !== this.ctx.version.index ? h("button", { class: "link-btn", type: "button", onclick: () => this.ctx.selectVersion(idx) }, "See its words") : null,
        ),
      );
    };
    setChildren(
      this.compareEl,
      heading("Side by side", "rewrite"),
      h("p", { class: "xr-plain", text: `${versionName(b)} changed "${showPiece(branch.replaced)}" to "${showPiece(branch.word)}" in the ${versionName(a).toLowerCase()}. Both are kept; pick which one the chat shows. The next message you send builds on the one shown.` }),
      chooser,
      h("div", { class: "xr-compare" }, col(a), col(b)),
    );
  }

  /** The text of version `idx` around where rewrite `b` changed it: shared start muted, the change marked. */
  private fillColumn(el: HTMLElement, idx: number, b: number): void {
    const msg = this.ctx.msg;
    const branch = msg.branches![b - 1]!;
    const v = versionOf(msg, idx);
    const keep = Math.max(0, branch.prefixChars - branch.word.length);
    const start = v.text.slice(0, keep);
    let shortStart = start;
    if (start.length > KEEP_START) {
      // Start the shortened text at a word, not in the middle of one.
      const tail = start.slice(start.length - KEEP_START);
      const sp = tail.search(/\s/);
      shortStart = `...${sp >= 0 && sp < 30 ? tail.slice(sp + 1) : tail}`;
    }
    // Shown as the chat shows it: without the "**" bold marks.
    const nodes: Node[] = [h("span", { class: "xr-kept", text: withoutBoldMarks(shortStart) })];
    // Spaces before the word stay outside the mark, so only the word itself is highlighted.
    const marked = (tag: "mark" | "del", cls: string, word: string): Node[] => {
      const lead = /^\s*/.exec(word)![0];
      return [document.createTextNode(lead), h(tag, { class: cls, text: word.slice(lead.length) })];
    };
    if (idx === b) {
      nodes.push(...marked("mark", "xr-new-word", branch.word), document.createTextNode(withoutBoldMarks(v.text.slice(branch.prefixChars))));
      if (v.status === "streaming") nodes.push(h("span", { class: "xr-caret", "aria-hidden": "true" }));
    } else {
      nodes.push(...marked("del", "xr-old-word", branch.replaced), document.createTextNode(withoutBoldMarks(v.text.slice(keep + branch.replaced.length))));
    }
    setChildren(el, nodes);
    const st = this.compareStates.find((s) => s.idx === idx);
    if (st) st.el.textContent = stateWord(v.status);
  }

  update(): void {
    const v = versionOf(this.ctx.msg, this.ctx.version.index);
    this.ctx.version = v;
    if (v.tokens.length !== this.tokensSeen) {
      if (this.tokensSeen <= 0 && v.tokens.length > 0) {
        this.render();
        return;
      }
      const hadFocus = this.textEl.contains(document.activeElement);
      this.renderText();
      if (hadFocus) this.textEl.querySelector<HTMLElement>(`.xr-w[data-i="${this.focusIdx}"]`)?.focus();
    }
    this.renderCompare();
    if (this.panelKey() !== this.panelShown) this.renderPanel();
  }

  /** What the word panel depends on besides the selection. */
  private panelKey(): string {
    return `${this.ctx.host.isBusy()}|${this.ctx.version.status}|${this.selected}`;
  }
}

function stateWord(s: string): string {
  switch (s) {
    case "streaming":
      return "writing...";
    case "cancelled":
      return "stopped";
    case "error":
      return "failed";
    default:
      return "";
  }
}
