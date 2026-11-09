// The choice wheel: the model's real next-word chances for a sample sentence
// (backend.nextWords), reshaped live in the browser by the Creativity, Focus,
// Shortlist size and Drop long shots dials, drawn as bars and as a wheel you
// can spin. The math is in model.ts (reshape, spin).

import type { TokenAlt } from "../../backend";
import { h, setChildren } from "../dom";
import { vicon } from "../views/icons";
import { debounce, type Ctx } from "./ctx";
import { fmtNum, knobFor, reshape, spin, type WheelRow, type WheelSettings } from "./model";
import { hub } from "./store";
import { errText, help, uid } from "./widgets";

const SENTENCES = ["The capital of France is", "My favorite fruit is the", "Once upon a time, there was a"];

/** Shown when the model cannot be asked (no model loaded yet, or the browser demo without one). */
const FALLBACK: Record<string, [string, number][]> = {
  "The capital of France is": [
    [" Paris", 0.86], [" a", 0.035], [" the", 0.03], [" located", 0.012], [" known", 0.01], [" also", 0.008],
    [" one", 0.007], [" home", 0.006], [" Lyon", 0.004], [" famous", 0.004], [" not", 0.003], [" called", 0.003],
  ],
  "My favorite fruit is the": [
    [" mango", 0.22], [" banana", 0.16], [" apple", 0.14], [" strawberry", 0.11], [" pineapple", 0.07], [" orange", 0.06],
    [" watermelon", 0.05], [" peach", 0.04], [" kiwi", 0.03], [" avocado", 0.025], [" blueberry", 0.02], [" pomegranate", 0.015],
  ],
  "Once upon a time, there was a": [
    [" little", 0.31], [" young", 0.14], [" girl", 0.09], [" king", 0.08], [" boy", 0.06], [" small", 0.05],
    [" man", 0.045], [" beautiful", 0.04], [" princess", 0.035], [" very", 0.03], [" poor", 0.025], [" wise", 0.02],
  ],
};

const TOP_N = 12;
const COLORS = 10;

function pct(x: number): string {
  if (x <= 0) return "0%";
  if (x < 0.001) return "<0.1%";
  return x < 0.1 ? `${(x * 100).toFixed(1)}%` : `${Math.round(x * 100)}%`;
}

/** A token as a reader sees it: no leading space, visible when blank. */
function shown(t: string): string {
  const s = t.replace(/\n/g, "⏎").trim();
  return s || "(space)";
}

function num(path: string): number {
  const d = knobFor(path, hub.knobs)?.default;
  return typeof d === "number" ? d : 0;
}

const NS = "http://www.w3.org/2000/svg";

function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number>): SVGElementTagNameMap[K] {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
}

/** A ring slice from angle a0 to a1 (radians, 0 at the top, clockwise). */
function slice(cx: number, cy: number, r0: number, r1: number, a0: number, a1: number): string {
  const p = (r: number, a: number) => `${(cx + r * Math.sin(a)).toFixed(2)} ${(cy - r * Math.cos(a)).toFixed(2)}`;
  const large = a1 - a0 > Math.PI ? 1 : 0;
  return `M${p(r1, a0)} A${r1} ${r1} 0 ${large} 1 ${p(r1, a1)} L${p(r0, a1)} A${r0} ${r0} 0 ${large} 0 ${p(r0, a0)} Z`;
}

export class ChoiceWheel {
  readonly el: HTMLElement;
  private sentence = SENTENCES[0]!;
  private custom = h("input", { type: "text", class: "text-input", placeholder: "Type the start of a sentence", "aria-label": "Your own sentence", hidden: true });
  private alts: TokenAlt[] = [];
  private source: "model" | "sample" | "none" = "none";
  private note = h("p", { class: "muted small wheel-source" });
  private sentenceEl = h("p", { class: "wheel-sentence", "aria-live": "polite" });
  private bars = h("div", { class: "wheel-bars" });
  private wheelBox = h("div", { class: "wheel-box" });
  private result = h("p", { class: "wheel-result", role: "status" });
  private dialsEl = h("div", { class: "wheel-dials" });
  private rotor: SVGGElement | null = null;
  private angle = 0;
  private picked: string | null = null;
  private seq = 0;
  private fetchSoon = debounce(() => void this.fetch(), 350);

  constructor(
    private ctx: Ctx,
    private tuned: () => void,
  ) {
    const name = uid("sent");
    const choices = h(
      "div",
      { class: "segmented wheel-pick", role: "radiogroup", "aria-label": "Sample sentence" },
      [...SENTENCES, ""].map((s, i) => {
        const input = h("input", { type: "radio", name, value: s, checked: i === 0, class: "seg-input" });
        input.addEventListener("change", () => {
          if (!input.checked) return;
          this.custom.hidden = s !== "";
          if (s) this.sentence = s;
          else {
            this.custom.focus();
            if (!this.custom.value.trim()) return;
            this.sentence = this.custom.value.trim();
          }
          void this.fetch();
        });
        return h("label", { class: "seg" }, input, h("span", { text: s ? `"${s} ..."` : "Your own" }));
      }),
    );
    this.custom.addEventListener("input", () => {
      const t = this.custom.value.trim();
      if (!t) return;
      this.sentence = t;
      this.fetchSoon();
    });
    const hp = help(
      "the choice wheel",
      h(
        "p",
        { text: "A model writes one word (or piece of a word) at a time. For each next word it works out a chance for every word it knows, then picks one, like spinning a wheel where likely words get bigger slices." },
      ),
      h(
        "p",
        { text: "Creativity changes the slice sizes: lower makes the favorite even bigger, higher evens the slices out so surprising words come up more. Focus, Shortlist size and Drop long shots remove small slices before the spin. This demo shows one word; the model does this for every word it writes." },
      ),
    );
    const spinBtn = h("button", { class: "btn primary", type: "button", onclick: () => this.spinOnce() }, vicon("spin", 15), "Spin the wheel");
    this.el = h(
      "div",
      { class: "wheel card-inset", "aria-labelledby": `${name}-t` },
      h("div", { class: "wi-head" }, h("h3", { class: "sub-title", id: `${name}-t`, text: "Try it: the choice wheel" }), hp.button),
      hp.panel,
      h("p", { class: "muted small", text: "See how the writing dials change the model's choice of the next word. These are the same dials as above; changes here are part of your unsaved changes." }),
      choices,
      this.custom,
      this.sentenceEl,
      this.dialsEl,
      h("div", { class: "wheel-main" }, this.wheelBox, h("div", { class: "wheel-side" }, this.bars, h("div", { class: "wheel-actions" }, spinBtn), this.result)),
      this.note,
    );
    ctx.onDraft(() => this.draw());
    ctx.dispose(() => this.fetchSoon.cancel());
    this.renderDials();
    void this.fetch();
  }

  private settings(): WheelSettings {
    const g = this.ctx.draft.generation;
    return {
      temperature: g.temperature ?? num("generation.temperature"),
      top_p: g.top_p ?? num("generation.top_p"),
      top_k: g.top_k ?? num("generation.top_k"),
      min_p: g.min_p ?? num("generation.min_p"),
    };
  }

  private async fetch(): Promise<void> {
    const my = ++this.seq;
    const text = this.sentence;
    this.picked = null;
    this.result.textContent = "";
    this.note.textContent = "Asking the model for its next-word chances...";
    try {
      const alts = await this.ctx.backend.nextWords(null, text, TOP_N);
      if (my !== this.seq) return;
      if (!alts.length) throw new Error("the model gave no next words");
      this.alts = alts;
      this.source = "model";
      this.note.textContent = `Real chances from the model for the ${alts.length} most likely next words. Percentages are shares among these words.`;
    } catch (e) {
      if (my !== this.seq) return;
      const sample = FALLBACK[text];
      if (sample) {
        this.alts = sample.map(([t, p]) => ({ text: t, prob: p }));
        this.source = "sample";
        this.note.textContent = `Sample chances typical of a small model (the model could not be asked right now: ${errText(e)}). Percentages are shares among these 12 words.`;
      } else {
        this.alts = [];
        this.source = "none";
        this.note.textContent = `The model could not be asked right now (${errText(e)}). Pick one of the sample sentences to see sample chances.`;
      }
    }
    this.draw();
  }

  /** Mini Creativity and Focus sliders bound to the draft. */
  private renderDials(): void {
    const s = this.settings();
    const mk = (path: "temperature" | "top_p", value: number) => {
      const k = knobFor(`generation.${path}`, hub.knobs)!;
      const id = uid("wd");
      const out = h("output", { class: "knob-value", for: id, text: fmtNum(value) });
      const input = h("input", { type: "range", id, class: "knob-range", min: String(k.min ?? 0), max: String(k.max ?? 1), step: String(k.step ?? 0.05), value: String(value) });
      const fill = () => input.style.setProperty("--fill", `${((Number(input.value) - (k.min ?? 0)) / ((k.max ?? 1) - (k.min ?? 0))) * 100}%`);
      fill();
      input.addEventListener("input", () => {
        out.textContent = fmtNum(Number(input.value));
        fill();
        this.ctx.draft.generation[path] = Number(input.value);
        this.ctx.changed();
        this.tuned();
      });
      return h("div", { class: "wheel-dial" }, h("label", { for: id, class: "knob-label" }, `${k.label} `, h("span", { class: "knob-tech", text: `(${k.technical})` })), input, out);
    };
    setChildren(
      this.dialsEl,
      mk("temperature", s.temperature),
      mk("top_p", s.top_p),
      h("p", { class: "muted small wheel-other", text: `Also applied: Shortlist size ${s.top_k === 0 ? "no limit" : s.top_k}, Drop long shots ${fmtNum(s.min_p)}.` }),
    );
  }

  /** Re-draws bars and wheel from the chances and the dials. */
  draw(): void {
    if (!this.dialsEl.contains(document.activeElement)) this.renderDials();
    else {
      const other = this.dialsEl.querySelector(".wheel-other");
      const s = this.settings();
      if (other) other.textContent = `Also applied: Shortlist size ${s.top_k === 0 ? "no limit" : s.top_k}, Drop long shots ${fmtNum(s.min_p)}.`;
    }
    setChildren(this.sentenceEl, this.sentence, " ", this.picked ? h("mark", { class: "wheel-word", text: shown(this.picked) }) : h("span", { class: "wheel-blank", "aria-label": "next word" }, "___"));
    const rows = reshape(this.alts, this.settings());
    this.drawBars(rows);
    this.drawWheel(rows);
  }

  private drawBars(rows: WheelRow[]): void {
    if (!rows.length) {
      setChildren(this.bars, h("p", { class: "muted small", text: "No chances to show." }));
      return;
    }
    let color = 0;
    setChildren(
      this.bars,
      h(
        "table",
        { class: "wheel-table" },
        h("caption", { class: "sr-only", text: "Next-word chances before and after the dials" }),
        h(
          "thead",
          null,
          h("tr", null, h("th", { scope: "col", text: "Next word" }), h("th", { scope: "col" }, "Chance ", h("span", { class: "muted", text: "(grey: the model, color: with your dials)" })), h("th", { scope: "col", class: "num", text: "After" })),
        ),
        h(
          "tbody",
          null,
          rows.map((r) => {
            const c = r.after > 0 ? color++ % COLORS : -1;
            return h(
              "tr",
              { class: r.dropped ? "dropped" : "" },
              h("td", { class: "wheel-tok" }, c >= 0 ? h("span", { class: `swatch w${c}`, "aria-hidden": "true" }) : h("span", { class: "swatch none", "aria-hidden": "true" }), h("span", { text: shown(r.text) })),
              h(
                "td",
                { class: "wheel-bar-cell" },
                h("span", { class: "wbar before", style: `width:${Math.max(0.5, r.before * 100)}%`, title: `The model: ${pct(r.before)}` }),
                h("span", { class: `wbar after${c >= 0 ? ` w${c}` : ""}`, style: `width:${r.after * 100}%`, title: `With your dials: ${pct(r.after)}` }),
                h("span", { class: "sr-only", text: `The model: ${pct(r.before)}. With your dials: ${pct(r.after)}.` }),
              ),
              h("td", { class: "num" }, r.dropped ? h("span", { class: "dropped-why", text: `Removed: ${r.dropped}` }) : pct(r.after)),
            );
          }),
        ),
      ),
    );
  }

  private drawWheel(rows: WheelRow[]): void {
    const size = 220;
    const c = size / 2;
    const root = svg("svg", { viewBox: `0 0 ${size} ${size}`, width: size, height: size, class: "wheel-svg", role: "img" });
    const kept = rows.filter((r) => r.after > 0);
    root.setAttribute("aria-label", kept.length ? `Wheel of next-word chances: ${kept.map((r) => `${shown(r.text)} ${pct(r.after)}`).join(", ")}` : "Empty wheel");
    const rotor = svg("g", { class: "wheel-rotor" });
    rotor.style.transformOrigin = `${c}px ${c}px`;
    rotor.style.transform = `rotate(${this.angle}deg)`;
    let a = 0;
    kept.forEach((r, i) => {
      const span = r.after * Math.PI * 2;
      if (kept.length === 1) {
        rotor.append(svg("circle", { cx: c, cy: c, r: 80, class: `wseg w${i % COLORS}`, fill: "none", "stroke-width": 50 }));
      } else {
        rotor.append(svg("path", { d: slice(c, c, 55, 105, a, a + span), class: `wfill w${i % COLORS}` }));
      }
      if (span > 0.32) {
        const mid = a + span / 2;
        const t = svg("text", { x: c + 80 * Math.sin(mid), y: c - 80 * Math.cos(mid) + 4, class: "wheel-label", "text-anchor": "middle" });
        const word = shown(r.text);
        t.textContent = word.length > 9 ? `${word.slice(0, 8)}.` : word;
        rotor.append(t);
      }
      a += span;
    });
    root.append(rotor);
    root.append(svg("path", { d: `M${c - 9} 2 L${c + 9} 2 L${c} 20 Z`, class: "wheel-pointer" }));
    root.append(svg("circle", { cx: c, cy: c, r: 50, class: "wheel-hub" }));
    const hubText = svg("text", { x: c, y: c + 4, "text-anchor": "middle", class: "wheel-hub-text" });
    hubText.textContent = this.source === "model" ? "the model" : this.source === "sample" ? "sample chances" : "";
    root.append(hubText);
    this.rotor = rotor;
    setChildren(this.wheelBox, root);
  }

  private spinOnce(): void {
    const rows = reshape(this.alts, this.settings());
    const r = Math.random();
    const row = spin(rows, r);
    if (!row || !this.rotor) return;
    // Bring the point at r (0..1 around the wheel) under the pointer at the top.
    const target = 360 * 4 + (360 - r * 360);
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const base = this.angle - (this.angle % 360);
    this.angle = base + target;
    const rotor = this.rotor;
    rotor.style.transition = reduced ? "none" : "transform 1.4s cubic-bezier(0.15, 0.7, 0.2, 1)";
    rotor.style.transform = `rotate(${this.angle}deg)`;
    const done = () => {
      this.picked = row.text;
      this.result.textContent = `The wheel picked "${shown(row.text)}" (a ${pct(row.after)} chance with your dials, ${pct(row.before)} for the model alone).`;
      this.draw();
    };
    if (reduced) done();
    else setTimeout(done, 1450);
  }
}
