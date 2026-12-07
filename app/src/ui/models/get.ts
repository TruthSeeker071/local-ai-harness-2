// "Download" blocks and "Get it" buttons for catalog models that are not on this Mac:
// size, license, how it fits this Mac, a plain disk-space message, and a download
// with speed, time left, Pause and Resume.

import type { ModelRow } from "../../backend";
import { h, setChildren } from "../dom";
import { fitLabel, fmtBytes, fmtDuration, fmtRate } from "../format";
import { icon } from "../icons";
import { shell } from "../views/shell";
import { modelsManager, type DlState } from "./manager";
import "../../styles/models.css";
import { MACHINE } from "../machine";

/** How much free disk the app keeps spare after a download. */
const SPARE_BYTES = 2e9;

/** The license sentence: warns when commercial use is restricted. */
export function licenseLine(m: ModelRow): HTMLElement {
  const l = m.license;
  const ok = l.commercial_use;
  return h(
    "p",
    { class: `dl-line${ok ? "" : " warn-text"}` },
    ok ? null : icon("alert", 13),
    h("span", { text: ok ? `License: ${l.name}. Free for personal and work use.` : `License: ${l.name}. Not for commercial use${l.notes ? ` (${l.notes.trim().replace(/[.\s]+$/, "")})` : ""}. Fine for personal use.` }),
  );
}

/** What this Mac can spare: "disk" says if the download fits, "memory" if the model can run. */
function diskMessage(m: ModelRow): { text: string; ok: boolean } | null {
  const hw = shell.store?.status?.hardware;
  if (!hw) return null;
  const free = hw.free_disk_bytes;
  if (free < m.size_bytes + SPARE_BYTES) {
    return { ok: false, text: `Not enough free disk space: this needs ${fmtBytes(m.size_bytes)} (and the app keeps about 2 GB spare) but only ${fmtBytes(free)} is free. Free up some space first.` };
  }
  return { ok: true, text: `Uses ${fmtBytes(m.size_bytes)} of the ${fmtBytes(free)} free on this ${MACHINE}.` };
}

function tooBigText(m: ModelRow): string {
  const budget = shell.store?.status?.hardware.ai_budget_bytes;
  if (!budget) return "Too big for this " + MACHINE + ", so no download is offered because it could not run here.";
  // The file size alone can be under the budget: the model also needs working memory while it answers.
  return m.size_bytes >= budget
    ? `Too big for this ${MACHINE}: the model alone is about ${fmtBytes(m.size_bytes)}, more than the ${fmtBytes(budget)} this ${MACHINE} lets AI use. No download is offered because it could not run here.`
    : `Too big for this ${MACHINE}: the model is about ${fmtBytes(m.size_bytes)}, and with the working memory it needs while answering it would not fit in the ${fmtBytes(budget)} this ${MACHINE} lets AI use. No download is offered because it could not run here.`;
}

function progressEl(st: DlState, size: number): HTMLElement {
  const p = st.progress;
  const done = p?.downloaded_bytes ?? 0;
  const total = p?.total_bytes ?? size;
  const frac = total > 0 ? Math.min(1, done / total) : 0;
  const left = st.speed > 0 ? (total - done) / st.speed : NaN;
  const head = st.phase === "downloading" ? "Downloading" : st.phase === "paused" ? "Paused" : "Stopped";
  const detail =
    st.phase === "downloading"
      ? [`${fmtBytes(done)} of ${fmtBytes(total)}`, st.speed > 0 ? fmtRate(st.speed) : "", isFinite(left) ? `${fmtDuration(left)} left` : ""]
      : [`${fmtBytes(done)} of ${fmtBytes(total)}`, "resumes where it stopped"];
  return h(
    "div",
    { class: "inline-progress dl-progress" },
    h("div", { class: "inline-progress-label" }, h("span", { text: head }), h("span", { class: "muted", text: detail.filter(Boolean).join(" · ") })),
    h(
      "div",
      { class: "bar", role: "progressbar", "aria-label": "Download progress", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.round(frac * 100)) },
      h("div", { class: "bar-fill", style: `width: ${(frac * 100).toFixed(1)}%` }),
    ),
  );
}

/** The full download block for one model that is not downloaded. Keeps itself up to date. */
export function downloadBlock(m: ModelRow, withFacts = false): HTMLElement {
  const el = h("div", { class: "dl-block" });
  const draw = () => {
    const st = modelsManager.state(m.id);
    const children: (HTMLElement | null)[] = [];
    const facts = [fmtBytes(m.size_bytes), `${fitLabel(m.fit)} on this ${MACHINE}`, m.est_tokens_per_sec ? `about ${Math.round(m.est_tokens_per_sec)} word pieces a second` : ""].filter(Boolean);
    if (withFacts) children.push(h("p", { class: "dl-line", text: facts.join(" · ") }));
    children.push(licenseLine(m));
    if (m.fit === "no_fit") {
      children.push(h("p", { class: "dl-line warn-text" }, icon("alert", 13), h("span", { text: tooBigText(m) })));
      setChildren(el, children);
      return;
    }
    const disk = diskMessage(m);
    if (disk && !st) children.push(h("p", { class: `dl-line${disk.ok ? "" : " warn-text"}` }, disk.ok ? null : icon("alert", 13), h("span", { text: disk.text })));
    if (st) {
      children.push(progressEl(st, m.size_bytes));
      if (st.phase === "failed") children.push(h("p", { class: "msg-error dl-error", role: "alert" }, icon("alert", 15), h("span", { text: st.error })));
      const btn =
        st.phase === "downloading"
          ? h("button", { class: "btn small", type: "button", onclick: () => void modelsManager.pause(m.id) }, icon("pause", 14), "Pause")
          : h("button", { class: "btn small primary", type: "button", onclick: () => void modelsManager.start(m.id, m.name) }, st.phase === "paused" ? "Resume" : "Try again");
      children.push(h("div", { class: "dl-actions" }, btn));
    } else {
      children.push(
        h(
          "div",
          { class: "dl-actions" },
          h(
            "button",
            { class: "btn small primary", type: "button", disabled: disk ? !disk.ok : false, "aria-label": `Download ${m.name}, ${fmtBytes(m.size_bytes)}`, onclick: () => void modelsManager.start(m.id, m.name) },
            icon("download", 14),
            `Download (${fmtBytes(m.size_bytes)})`,
          ),
        ),
      );
    }
    setChildren(el, children);
  };
  draw();
  const off = modelsManager.on(() => {
    if (!el.isConnected) {
      off();
      return;
    }
    draw();
  });
  return el;
}

/**
 * A small "Get it" button for a better model that is not downloaded. Opens the
 * download block (size, license, fit, disk) right under it, so nothing is
 * downloaded without a clear look first.
 */
export function getItButton(m: ModelRow): HTMLElement {
  const wrap = h("div", { class: "getit" });
  let open = modelsManager.state(m.id) !== undefined;
  const draw = () => {
    if (shell.store?.models.find((x) => x.id === m.id)?.installed) {
      setChildren(wrap, h("span", { class: "tag installed", text: "Downloaded" }));
      return;
    }
    const btn = h(
      "button",
      {
        class: "btn small getit-btn",
        type: "button",
        "aria-expanded": String(open),
        "aria-label": `Get ${m.name}`,
        onclick: () => {
          open = !open;
          draw();
          if (open) wrap.querySelector<HTMLButtonElement>(".dl-actions .btn")?.focus();
        },
      },
      icon("download", 14),
      open ? "Hide" : m.fit === "no_fit" ? "Why not?" : "Get it",
    );
    setChildren(wrap, btn, open ? downloadBlock(m, true) : null);
  };
  draw();
  const off = modelsManager.on(() => {
    if (!wrap.isConnected) {
      off();
      return;
    }
    if (shell.store?.models.find((x) => x.id === m.id)?.installed) draw();
  });
  return wrap;
}
