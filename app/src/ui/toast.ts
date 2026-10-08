// Short notices at the bottom of the window, announced politely to screen readers.

import { h } from "./dom";

let region: HTMLElement | null = null;

function ensureRegion(): HTMLElement {
  if (!region) {
    region = h("div", { class: "toasts", role: "status", "aria-live": "polite" });
    document.body.appendChild(region);
  }
  return region;
}

/** Shows `text` for a few seconds. `kind` "error" uses the warning color. */
export function toast(text: string, kind: "info" | "error" = "info"): void {
  const el = h("div", { class: `toast ${kind}`, text });
  ensureRegion().appendChild(el);
  setTimeout(() => {
    el.classList.add("leaving");
    setTimeout(() => el.remove(), 250);
  }, kind === "error" ? 6000 : 3000);
}

/** Announces `text` to screen readers without showing anything. */
export function announce(text: string): void {
  let live = document.getElementById("sr-live");
  if (!live) {
    live = h("div", { id: "sr-live", class: "sr-only", "aria-live": "polite" });
    document.body.appendChild(live);
  }
  live.textContent = "";
  const target = live;
  setTimeout(() => {
    target.textContent = text;
  }, 50);
}
