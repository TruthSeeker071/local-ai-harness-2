// Brain scan view: used by the X-ray drawer's "Brain scan" tab and by the
// "Look inside" tab of the brain screen. Owned by the Brain UI engineer; the
// X-ray engineer only calls mountBrainScan.
//
// Shows (1) a heatmap of layer activity (rows = layers, first at the bottom;
// columns = the last words of the text; stronger shade = bigger change), (2) the
// layer-by-layer guesses for one chosen word with a slider and a play button,
// and (3) an honest explainer of what both measure and what they do not.

import "../../styles/brain.css";
import type { Backend } from "../../backend";
import type { BrainScan, BrainTarget, LensPosition } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { prettyModelId } from "../format";
import { icon } from "../icons";
import { announce } from "../toast";
import { CONCEPTS, closeExplainer, details, helpButton, labelWithHelp } from "./explain";
import { CANCELLED, type Running, errText, withProgress } from "./run";
import { isMarker, pct, pieceLabel, quoted } from "./words";

/** Words shown in the heatmap before "Show more words". */
const DEFAULT_COLUMNS = 14;
/** Milliseconds per layer when playing. */
const PLAY_MS = 380;
const SVG_NS = "http://www.w3.org/2000/svg";

function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, text?: string): SVGElementTagNameMap[K] {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  if (text !== undefined) el.textContent = text;
  return el;
}

/** The first layer from which the top guess stays the final answer (1-based). */
function settleLayer(pos: LensPosition): number | null {
  const layers = pos.layers;
  const final = layers[layers.length - 1]?.top[0]?.text;
  if (final === undefined) return null;
  let at = layers.length;
  for (let i = layers.length - 1; i >= 0; i--) {
    if (layers[i]!.top[0]?.text === final) at = i + 1;
    else break;
  }
  return at;
}

/** The text just before (and including) a position, for "After ...". */
function contextBefore(tokens: string[], index: number): string {
  let s = "";
  for (let i = index; i >= 0 && s.length < 34; i--) {
    const t = tokens[i]!;
    if (isMarker(t) && i !== index) break;
    s = (isMarker(t) ? ` ${pieceLabel(t)}` : t.replace(/\n/g, " ")) + s;
  }
  s = s.trim();
  return index > 0 && s.length >= 34 ? `…${s}` : s;
}

class ScanView {
  private root = h("div", { class: "bx-scan" });
  private status = h("div", { class: "bx-status", role: "status", "aria-live": "polite" });
  private body = h("div", { class: "bx-scan-body" });
  private scan: BrainScan | null = null;
  private lens = new Map<number, LensPosition>();
  private selected = 0;
  private layer = 1;
  private wide = false;
  private running: Running<BrainScan> | null = null;
  private lensRun: Running<BrainScan> | null = null;
  private timer: number | null = null;
  private destroyed = false;
  private modelName: string;
  // Parts re-rendered when the selection or the layer changes.
  private heatBox = h("div", { class: "bx-heat-box" });
  private chipsBox = h("div", { class: "bx-chips", role: "group", "aria-label": "Words in the text" });
  private lensBox = h("section", { class: "bx-section bx-lens", "aria-label": "Layer by layer guesses" });
  private tableBox = h("div");

  constructor(
    private el: HTMLElement,
    private backend: Backend,
    private target: BrainTarget,
  ) {
    const intro = h(
      "p",
      { class: "bx-lead" },
      "A look inside the model while it reads this text: how much each layer changes each word, and what it would answer if it stopped at each layer. ",
      helpButton("layer"),
    );
    this.root.append(intro, this.status, this.body);
    setChildren(el, this.root);
    this.modelName = prettyModelId(target.model_id);
    backend
      .listModels()
      .then((ms) => {
        const m = ms.find((x) => x.id === target.model_id);
        if (m) this.modelName = m.name;
      })
      .catch(() => {});
  }

  start(): void {
    this.lens.clear();
    this.scan = null;
    setChildren(this.body);
    const steps = h("ol", { class: "bx-steps" });
    const now = h("span", { text: "Starting the scan..." });
    const stop = h("button", { class: "btn small", type: "button" }, "Stop");
    setChildren(this.status, h("div", { class: "bx-progress" }, h("span", { class: "spinner" }), now, stop), steps);
    let last = "";
    const run = withProgress(
      this.backend,
      (m) => {
        if (last) steps.append(h("li", { text: last }));
        last = m;
        now.textContent = `${m}...`;
      },
      (id) => this.backend.brainScan(id, this.target),
    );
    this.running = run;
    stop.addEventListener("click", () => run.cancel());
    run.result.then(
      (scan) => {
        if (this.destroyed || this.running !== run) return;
        this.running = null;
        setChildren(this.status);
        this.show(scan);
      },
      (e: unknown) => {
        if (this.destroyed || this.running !== run) return;
        this.running = null;
        this.showError(errText(e));
      },
    );
  }

  private showError(message: string): void {
    const cancelled = message === CANCELLED;
    setChildren(
      this.status,
      h(
        "div",
        { class: cancelled ? "bx-note" : "msg-error", role: cancelled ? null : "alert" },
        cancelled ? null : icon("alert", 16),
        h("span", { text: cancelled ? "Scan stopped." : `The scan did not finish: ${message}` }),
      ),
      h("button", { class: "btn small", type: "button", onclick: () => this.start() }, cancelled ? "Scan again" : "Try again"),
    );
  }

  private show(scan: BrainScan): void {
    this.scan = scan;
    for (const p of scan.lens) this.lens.set(p.token_index, p);
    this.selected = scan.lens[0]?.token_index ?? scan.tokens.length - 1;
    this.layer = scan.n_layers;
    const first = scan.lens[0];
    const settle = first ? settleLayer(first) : null;
    const finalGuess = first?.layers[first.layers.length - 1]?.top[0];
    const model = this.modelName;
    const headline =
      first && finalGuess && settle
        ? `${quoted(first.token).startsWith("[") || !first.token.trim() ? "Just before its next word" : `After ${quoted(first.token)}`}, ${quoted(finalGuess.text)} became the top guess at layer ${settle} of ${scan.n_layers} and stayed there.`
        : `Scanned ${scan.n_layers} layers.`;
    announce(`Scan finished. ${headline}`);
    setChildren(
      this.body,
      h(
        "div",
        { class: "bx-summary" },
        h("p", { class: "bx-headline", text: headline }),
        // Whether it read the answer's exact text or the message alone (said first by the backend).
        scan.notes[0]?.startsWith("This scan read") ? h("p", { class: "small", text: scan.notes[0] }) : null,
        h(
          "p",
          { class: "muted small" },
          `${model}: ${scan.n_layers} layers, ${scan.tokens.length} word pieces, scanned in ${scan.secs.toFixed(1)} seconds.`,
          this.target.dials.length ? ` Brain dials were on during the scan.` : null,
          " ",
          h("button", { class: "link-btn", type: "button", onclick: () => this.start() }, "Scan again"),
        ),
      ),
      h(
        "section",
        { class: "bx-section", "aria-label": "Pick a word" },
        h("div", { class: "bx-section-head" }, labelWithHelp("Pick a word to inspect", "position", "h3", { class: "bx-h bx-label" })),
        this.chipsBox,
      ),
      h(
        "section",
        { class: "bx-section", "aria-label": "Activity by layer" },
        h("div", { class: "bx-section-head" }, labelWithHelp("How much each layer changed each word", "activity", "h3", { class: "bx-h bx-label" })),
        h("p", { class: "bx-sub", text: "Rows are layers (the first at the bottom, the last at the top); columns are the last words of the text. The stronger the color of a square (see the key below), the more that layer changed its numbers for that word." }),
        this.heatBox,
      ),
      this.lensBox,
      this.explainer(scan),
      details("Show the numbers", this.tableBox),
    );
    this.renderAll();
  }

  private renderAll(): void {
    this.renderChips();
    this.renderHeat();
    this.renderLens();
    this.renderTable();
  }

  /** Token indices shown as columns. */
  private columns(): number[] {
    const scan = this.scan!;
    const from = scan.activity_from;
    const end = scan.tokens.length;
    const start = this.wide ? from : Math.max(from, Math.min(end - DEFAULT_COLUMNS, this.selected));
    const out: number[] = [];
    for (let i = start; i < end; i++) out.push(i);
    return out;
  }

  private renderChips(): void {
    const scan = this.scan!;
    const cols = this.columns();
    const chips = cols.map((i) => {
      const t = scan.tokens[i]!;
      const has = this.lens.has(i);
      return h(
        "button",
        {
          class: `bx-chip${isMarker(t) ? " marker" : ""}${i === this.selected ? " selected" : ""}`,
          type: "button",
          "aria-pressed": String(i === this.selected),
          "aria-label": `${pieceLabel(t)}${has ? ", guesses ready" : ""}`,
          title: has ? "Guesses ready" : "Click to read this word's guesses (a few seconds)",
          onclick: () => this.select(i),
        },
        pieceLabel(t),
        has ? h("span", { class: "bx-chip-dot", "aria-hidden": "true" }) : null,
      );
    });
    const covered = scan.tokens.length - scan.activity_from;
    const more =
      covered > DEFAULT_COLUMNS
        ? h(
            "button",
            {
              class: "link-btn small",
              type: "button",
              onclick: () => {
                this.wide = !this.wide;
                this.renderChips();
                this.renderHeat();
              },
            },
            this.wide ? "Show fewer words" : `Show more words (${covered})`,
          )
        : null;
    setChildren(this.chipsBox, chips, more);
  }

  private renderHeat(): void {
    const scan = this.scan!;
    const cols = this.columns();
    const n = scan.n_layers;
    const cw = 30;
    const ch = Math.max(7, Math.min(12, Math.floor(264 / n)));
    const left = 62;
    const top = 6;
    const labelH = 74;
    const width = left + cols.length * cw + 6;
    const height = top + n * ch + labelH;
    const root = svg("svg", { width, height, viewBox: `0 0 ${width} ${height}`, class: "bx-heat", role: "img", "aria-label": `Heatmap of ${n} layers by ${cols.length} words. The table under "Show the numbers" has the same data.` });
    // Layer axis: layer 1 at the bottom.
    for (let l = 0; l < n; l++) {
      const y = top + (n - 1 - l) * ch;
      const label = l === 0 || l === n - 1 || (l + 1) % 4 === 0;
      if (label) root.append(svg("text", { x: left - 8, y: y + ch / 2 + 3.5, "text-anchor": "end", class: "bx-axis" }, l === n - 1 ? `${l + 1} (last)` : l === 0 ? "1 (first)" : String(l + 1)));
    }
    cols.forEach((ti, ci) => {
      const x = left + ci * cw;
      const row = ti - scan.activity_from;
      for (let l = 0; l < n; l++) {
        const v = scan.activity[l]?.[row] ?? 0;
        const y = top + (n - 1 - l) * ch;
        const cell = svg("rect", { x: x + 1, y: y + 0.5, width: cw - 2, height: ch - 1, rx: 1.5, class: "bx-cell", "fill-opacity": (0.06 + 0.94 * v).toFixed(3) });
        cell.append(svg("title", {}, `Layer ${l + 1}, ${quoted(scan.tokens[ti]!)}: activity ${v.toFixed(2)}`));
        root.append(cell);
      }
      const label = pieceLabel(scan.tokens[ti]!);
      const short = label.length > 11 ? `${label.slice(0, 10)}…` : label;
      const tx = x + cw / 2 + 3;
      const ty = top + n * ch + 8;
      root.append(svg("text", { x: tx, y: ty, transform: `rotate(-55 ${tx} ${ty})`, "text-anchor": "end", class: `bx-word${ti === this.selected ? " selected" : ""}` }, short));
      const hit = svg("rect", { x, y: top, width: cw, height: n * ch + labelH - 4, class: "bx-hit" });
      hit.addEventListener("click", () => this.select(ti));
      root.append(hit);
    });
    const si = cols.indexOf(this.selected);
    if (si >= 0) root.append(svg("rect", { x: left + si * cw + 0.5, y: top - 1, width: cw - 1, height: n * ch + 2, rx: 3, class: "bx-sel" }));
    const ly = top + (n - this.layer) * ch;
    root.append(svg("rect", { x: left - 3, y: ly - 0.5, width: cols.length * cw + 6, height: ch + 1, rx: 2, class: "bx-layer-mark" }));
    const legend = h(
      "div",
      { class: "bx-legend", "aria-hidden": "true" },
      h("span", { text: "Small change" }),
      h("span", { class: "bx-ramp" }),
      h("span", { text: "Big change" }),
    );
    const busiest = this.busiestLayers(scan);
    const scroller = h("div", { class: "bx-heat-scroll", tabindex: "0", "aria-label": "Activity heatmap (scrolls sideways)" }, root);
    setChildren(this.heatBox, scroller, legend, busiest ? h("p", { class: "bx-sub", text: busiest }) : null);
    // On narrow screens keep the chosen word's column in view.
    if (si >= 0 && scroller.scrollWidth > scroller.clientWidth) {
      const x = left + si * cw;
      if (x + cw > scroller.scrollLeft + scroller.clientWidth || x < scroller.scrollLeft) scroller.scrollLeft = Math.max(0, x + cw * 2 - scroller.clientWidth);
    }
  }

  private busiestLayers(scan: BrainScan): string | null {
    const avg = scan.activity.map((row) => row.reduce((a, b) => a + b, 0) / Math.max(1, row.length));
    if (avg.length < 4) return null;
    // Skip the first and last layer: they translate between words and numbers.
    let best = 1;
    let bestSum = -1;
    for (let l = 1; l + 3 < avg.length - 1; l++) {
      const sum = avg[l]! + avg[l + 1]! + avg[l + 2]! + avg[l + 3]!;
      if (sum > bestSum) {
        bestSum = sum;
        best = l;
      }
    }
    return `Away from the first and last layer (which translate between words and numbers), the busiest stretch is layers ${best + 1} to ${best + 4}.`;
  }

  private select(index: number): void {
    if (!this.scan) return;
    this.stopPlay();
    this.selected = index;
    this.renderChips();
    this.renderHeat();
    this.renderTable();
    if (this.lens.has(index)) {
      this.renderLens();
      return;
    }
    this.fetchLens(index);
  }

  /** Runs a scan for one more position (the tool reads guesses for a few positions per run). */
  private fetchLens(index: number): void {
    this.lensRun?.cancel();
    const msg = h("span", { text: "Reading this word's guesses..." });
    setChildren(this.lensBox, this.lensHead(), h("div", { class: "bx-progress" }, h("span", { class: "spinner" }), msg));
    const run = withProgress(
      this.backend,
      (m) => {
        msg.textContent = `${m}...`;
      },
      (id) => this.backend.brainScan(id, { ...this.target, positions: [index] }),
    );
    this.lensRun = run;
    run.result.then(
      (scan) => {
        if (this.destroyed || this.lensRun !== run) return;
        this.lensRun = null;
        for (const p of scan.lens) this.lens.set(p.token_index, p);
        this.renderChips();
        if (this.selected === index) this.renderLens();
        this.renderTable();
      },
      (e: unknown) => {
        if (this.destroyed || this.lensRun !== run) return;
        this.lensRun = null;
        const m = errText(e);
        if (m === CANCELLED) return;
        setChildren(
          this.lensBox,
          this.lensHead(),
          h("div", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not read this word's guesses: ${m}` })),
          h("button", { class: "btn small", type: "button", onclick: () => this.fetchLens(index) }, "Try again"),
        );
      },
    );
  }

  private lensHead(): HTMLElement {
    return h("div", { class: "bx-section-head" }, labelWithHelp("Layer by layer: what it would say next", "lens", "h3", { class: "bx-h bx-label" }));
  }

  private renderLens(): void {
    const scan = this.scan!;
    const pos = this.lens.get(this.selected);
    if (!pos) {
      setChildren(this.lensBox, this.lensHead(), h("p", { class: "bx-sub", text: "Pick a word above to see its guesses." }));
      return;
    }
    const n = scan.n_layers;
    const settle = settleLayer(pos);
    const finalTop = pos.layers[n - 1]?.top[0];
    const ctx = contextBefore(scan.tokens, pos.token_index);

    const slider = h("input", {
      type: "range",
      min: "1",
      max: String(n),
      step: "1",
      value: String(this.layer),
      class: "bx-slider",
      "aria-label": "Layer",
    });
    const playBtn = h("button", { class: "btn small bx-play", type: "button", "aria-label": "Play: walk up the layers" }, "Play");
    const layerLabel = h("span", { class: "bx-layer-label" });
    const card = h("div", { class: "bx-guess-card", "aria-live": "off" });
    const ladder = h("ol", { class: "bx-ladder", "aria-label": "Top guess at each layer, last layer first" });

    const update = () => {
      const L = this.layer;
      slider.value = String(L);
      const layer = pos.layers[L - 1]!;
      const top = layer.top[0];
      layerLabel.textContent = `Layer ${L} of ${n}`;
      slider.setAttribute("aria-valuetext", `Layer ${L} of ${n}${top ? `, top guess ${pieceLabel(top.text)}, ${pct(top.prob)}` : ""}`);
      const phase = L / n < 0.34 ? "Early layer: guesses here are rough and often look like nonsense." : L === n ? "Last layer: this is what the model actually predicts." : settle !== null && L >= settle ? "From here on, the top guess matches the final answer." : "Middle layer: related words start to appear.";
      setChildren(
        card,
        h("div", { class: "bx-card-head" }, h("strong", { text: `If it stopped at layer ${L}` }), h("span", { class: "muted small", text: phase })),
        h(
          "ul",
          { class: "bx-bars" },
          layer.top.map((g, i) =>
            h(
              "li",
              { class: `bx-bar-row${i === 0 ? " top" : ""}${finalTop && g.text === finalTop.text ? " final" : ""}` },
              h("span", { class: "bx-bar-word", text: quoted(g.text) }),
              h("span", { class: "bx-bar-track" }, h("span", { class: "bx-bar-fill", style: `width:${Math.max(1.5, g.prob * 100).toFixed(1)}%` })),
              h("span", { class: "bx-bar-pct", text: pct(g.prob) }),
            ),
          ),
        ),
      );
      for (const li of ladder.children) {
        const l = Number((li as HTMLElement).dataset.layer);
        li.classList.toggle("current", l === L);
        li.classList.toggle("ahead", l > L);
        const btn = li.querySelector("button");
        btn?.setAttribute("aria-current", l === L ? "step" : "false");
      }
      const cur = ladder.querySelector<HTMLElement>("li.current");
      if (cur && ladder.scrollHeight > ladder.clientHeight) {
        const target = cur.offsetTop - ladder.clientHeight / 2;
        ladder.scrollTop = Math.max(0, target);
      }
      playBtn.textContent = this.timer !== null ? "Pause" : L === n ? "Replay" : "Play";
      playBtn.setAttribute("aria-label", this.timer !== null ? "Pause" : "Play: walk up the layers");
      this.markLayer();
    };

    for (let l = n; l >= 1; l--) {
      const top = pos.layers[l - 1]?.top[0];
      const isSettle = settle === l && l < n;
      ladder.append(
        h(
          "li",
          { "data-layer": String(l), class: isSettle ? "settle" : "" },
          h(
            "button",
            {
              type: "button",
              onclick: () => {
                this.stopPlay();
                this.layer = l;
                update();
              },
            },
            h("span", { class: "bx-ladder-n", text: String(l) }),
            h("span", { class: "bx-ladder-word", text: top ? quoted(top.text) : "-" }),
            h("span", { class: "bx-ladder-pct", text: top ? pct(top.prob) : "" }),
            isSettle ? h("span", { class: "bx-ladder-tag", text: "settles here" }) : null,
          ),
        ),
      );
    }

    slider.addEventListener("input", () => {
      this.stopPlay();
      this.layer = Number(slider.value);
      update();
    });
    playBtn.addEventListener("click", () => {
      if (this.timer !== null) {
        this.stopPlay();
        update();
        return;
      }
      if (this.layer >= n) this.layer = 1;
      update();
      this.timer = window.setInterval(() => {
        if (this.layer >= n) {
          this.stopPlay();
          announce(`Last layer: ${finalTop ? pieceLabel(finalTop.text) : ""}`);
        } else this.layer++;
        update();
      }, PLAY_MS);
      update();
    });

    setChildren(
      this.lensBox,
      this.lensHead(),
      h(
        "p",
        { class: "bx-sub" },
        `After `,
        h("strong", { text: `“${ctx}”` }),
        `, if the model stopped at a given layer, these would be its top guesses for the next word. Press Play to walk up from the first layer to the last and watch the answer form.`,
      ),
      h("div", { class: "bx-lens-controls" }, playBtn, h("label", { class: "bx-slider-wrap" }, layerLabel, slider)),
      h("div", { class: "bx-lens-grid" }, card, h("div", { class: "bx-ladder-wrap" }, h("div", { class: "bx-ladder-title muted small", text: "Top guess at each layer" }), ladder)),
      finalTop
        ? h(
            "p",
            { class: "bx-final" },
            `Final answer (layer ${n}): `,
            h("strong", { text: quoted(finalTop.text) }),
            `, ${pct(finalTop.prob)} sure.`,
            settle !== null && settle < n ? ` It is the top guess from layer ${settle} on.` : " It only becomes the top guess at the last layer.",
          )
        : null,
    );
    update();
  }

  /** Moves the heatmap's layer marker without re-rendering it. */
  private markLayer(): void {
    const mark = this.heatBox.querySelector<SVGRectElement>(".bx-layer-mark");
    const scan = this.scan;
    if (!mark || !scan) return;
    const n = scan.n_layers;
    const ch = Math.max(7, Math.min(12, Math.floor(264 / n)));
    mark.setAttribute("y", String(6 + (n - this.layer) * ch - 0.5));
  }

  private stopPlay(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  private renderTable(): void {
    const scan = this.scan!;
    const pos = this.lens.get(this.selected);
    const row = this.selected - scan.activity_from;
    const rows = [];
    for (let l = scan.n_layers; l >= 1; l--) {
      const v = row >= 0 ? scan.activity[l - 1]?.[row] : undefined;
      const top = pos?.layers[l - 1]?.top ?? [];
      rows.push(
        h(
          "tr",
          null,
          h("td", { class: "num", text: String(l) }),
          h("td", { class: "num", text: v === undefined ? "-" : v.toFixed(2) }),
          h("td", { text: top.length ? top.slice(0, 3).map((g) => `${quoted(g.text)} ${pct(g.prob)}`).join(", ") : "-" }),
        ),
      );
    }
    setChildren(
      this.tableBox,
      h("p", { class: "bx-sub", text: `For ${quoted(scan.tokens[this.selected]!)} (word piece ${this.selected + 1} of ${scan.tokens.length}). Activity is 0 to 1.` }),
      h(
        "div",
        { class: "table-wrap" },
        h(
          "table",
          { class: "why-table bx-table" },
          h("thead", null, h("tr", null, h("th", { text: "Layer" }), h("th", { text: "Activity" }), h("th", { text: "Top guesses (logit lens)" }))),
          h("tbody", null, rows),
        ),
      ),
    );
  }

  private explainer(scan: BrainScan): HTMLElement {
    const c = CONCEPTS;
    return h(
      "section",
      { class: "bx-section bx-explain", "aria-label": "What this shows" },
      h("h3", { class: "bx-h", text: "What this shows, and what it does not" }),
      h(
        "ul",
        { class: "bx-list" },
        h("li", { text: "A layer is one step of the model's work. Your text goes in at layer 1; the next word comes out after the last layer." }),
        h("li", { text: "The squares show the size of each layer's change to a word's numbers. They do not show meaning, importance, thoughts or feelings." }),
        h("li", { text: "The guesses use a shortcut called the logit lens: each layer is read with the last layer's word decoder, as if the model stopped there. It is an approximation, rough in early layers, so nonsense there is normal." }),
        scan.notes.map((n) => h("li", { text: n })),
      ),
      details(
        "Learn more",
        h("h4", { class: "bx-h4", text: c.layer.title }),
        h("p", { text: c.layer.text }),
        c.layer.more.map((p) => h("p", { class: "muted", text: p })),
        h("h4", { class: "bx-h4", text: c.activity.title }),
        c.activity.more.map((p) => h("p", { class: "muted", text: p })),
        h("h4", { class: "bx-h4", text: c.lens.title }),
        c.lens.more.map((p) => h("p", { class: "muted", text: p })),
        h("h4", { class: "bx-h4", text: "This scan" }),
        h(
          "p",
          { class: "muted" },
          `Model ${this.target.model_id}, ${scan.n_layers} layers of ${scan.n_embd} numbers per word, ${scan.tokens.length} word pieces (activity from piece ${scan.activity_from + 1}), ${scan.lens.length} word${scan.lens.length === 1 ? "" : "s"} lensed with the top ${this.target.top_k} guesses, ${scan.secs.toFixed(2)} seconds.`,
        ),
      ),
    );
  }

  destroy(): void {
    this.destroyed = true;
    this.stopPlay();
    this.running?.cancel();
    this.lensRun?.cancel();
    closeExplainer();
    this.el.replaceChildren();
  }
}

/** Render a brain scan for `target` into `el` (runs the scan); returns a cleanup function. */
export function mountBrainScan(el: HTMLElement, backend: Backend, target: BrainTarget): () => void {
  const view = new ScanView(el, backend, target);
  view.start();
  return () => view.destroy();
}
