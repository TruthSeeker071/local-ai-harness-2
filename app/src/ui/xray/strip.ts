// The live "under the hood" strip under an answer while it is being written:
// the steps as they arrive, in plain words, with the newest one's summary.

import type { TraceStep } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { STEP_WORDS } from "./model";
import "../../styles/xray.css";

/** Steps shown while the model works, before the engine reports "generate". */
const WRITING: TraceStep = { kind: "generate", title: "Writing the answer", summary: "Writing the answer, one word piece at a time.", details: [], ms: 0 };
const THINKING: TraceStep = { kind: "generate", title: "Thinking first", summary: "Writing notes to itself before the answer (thinking mode).", details: [], ms: 0 };

/** What the model is doing right now, when it is generating. */
export type LiveActivity = "thinking" | "writing" | null;

/** Draws `steps` into `el`; hides it when there are none. `now`: what is arriving right now. */
export function renderStrip(el: HTMLElement, live: TraceStep[], now: LiveActivity = null): void {
  const extra = now === "writing" ? WRITING : now === "thinking" ? THINKING : null;
  const steps = extra && live.length && !live.some((s) => s.kind === "generate") ? [...live, extra] : live;
  el.hidden = steps.length === 0;
  if (!steps.length) {
    el.replaceChildren();
    return;
  }
  const last = steps[steps.length - 1]!;
  setChildren(
    el,
    h("div", { class: "xr-strip-label", "aria-hidden": "true", text: "Under the hood" }),
    h(
      "ol",
      { class: "xr-strip-steps", "aria-label": "Under the hood: steps so far" },
      steps.map((s, i) =>
        h(
          "li",
          { class: `xr-strip-step${i === steps.length - 1 ? " current" : ""}`, title: s.summary },
          h("span", { class: "xr-strip-dot", "aria-hidden": "true" }),
          s === WRITING || s === THINKING ? s.title : (STEP_WORDS[s.kind] ?? s.title),
        ),
      ),
    ),
    h("p", { class: "xr-strip-now" }, h("span", { class: "sr-only", text: "Latest step: " }), last.summary),
  );
}

const NS = "http://www.w3.org/2000/svg";

/** The X-ray button's icon: a scan frame with a line across. Hidden from screen readers. */
export function xrayIcon(size = 16): SVGSVGElement {
  const svg = document.createElementNS(NS, "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 24 24", width: String(size), height: String(size), fill: "none", stroke: "currentColor", "stroke-width": "1.8", "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true", focusable: "false" })) {
    svg.setAttribute(k, v);
  }
  svg.classList.add("icon");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", "M4 8.5V6a2 2 0 0 1 2-2h2.5M15.5 4H18a2 2 0 0 1 2 2v2.5M20 15.5V18a2 2 0 0 1-2 2h-2.5M8.5 20H6a2 2 0 0 1-2-2v-2.5M7 12h10M9.5 8.5h5M9.5 15.5h5");
  svg.appendChild(path);
  return svg;
}
