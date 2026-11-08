// Small building blocks shared by the X-ray tabs: meters, definition lists, notes.

import type { Detail } from "../../backend/v2types";
import { h } from "../dom";

/** A horizontal meter, 0..1 (clamped), with an accessible label. */
export function meter(frac: number, label: string, cls = ""): HTMLElement {
  const f = Math.max(0, Math.min(1, Number.isFinite(frac) ? frac : 0));
  return h(
    "span",
    { class: `xr-meter ${cls}`.trim(), role: "img", "aria-label": label },
    h("span", { class: "xr-meter-fill", style: `width: ${(f * 100).toFixed(1)}%` }),
  );
}

/** Label/value rows with an optional plain explanation under each value. */
export function detailList(details: Detail[]): HTMLElement {
  return h(
    "dl",
    { class: "xr-dl" },
    details.map((d) => [h("dt", { text: d.label }), h("dd", null, h("span", { text: d.value }), d.explain ? h("span", { class: "xr-dd-explain", text: d.explain }) : null)]),
  );
}

/** A calm note for missing data. */
export function note(text: string): HTMLElement {
  return h("p", { class: "xr-note", text });
}

/** "a", "b and c", "a, b and c". */
export function listWords(items: string[]): string {
  if (items.length <= 1) return items[0] ?? "";
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}
