// The History screen: every saved change in plain words, newest first, with
// Undo; reset one section (or everything) after a confirmation; export the
// settings to a file, and import a file with a preview of what would change
// before anything is applied.

import "../../styles/controls.css";
import type { Backend, Change, Controls, ControlsSection } from "../../backend";
import { h, setChildren, type Child } from "../dom";
import { SECTIONS, diffControls, sectionOf, type ChangeDraft } from "../controls/model";
import { ALL_PATH, lowersSafety } from "../controls/model";
import { IMPORT_KEYS, hub, merged } from "../controls/store";
import { confirmDialog, errText, help, screen, uid } from "../controls/widgets";
import { toast } from "../toast";
import type { View } from "../views/registry";
import { vicon } from "../views/icons";
import { shell } from "../views/shell";
import { MACHINE } from "../machine";

const PAGE = 60;

/** "Today", "Yesterday" or the date, for grouping. */
function dayLabel(iso: string): string {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return "Earlier";
  const today = new Date();
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((start(today) - start(d)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  return d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
}

function timeOf(iso: string): string {
  const d = new Date(iso);
  return isNaN(d.getTime()) ? "" : d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

/** A value for "Show details", short and readable. */
function shown(v: unknown): string {
  if (v === null || v === undefined) return "(nothing)";
  if (typeof v === "string") return v === "" ? "(empty)" : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  const s = JSON.stringify(v, null, 2);
  return s.length > 1200 ? `${s.slice(0, 1197)}...` : s;
}

/** The full text an imported assistant or memory note would add to prompts, folded away. */
function fullText(c: { path: string; after: unknown }): Child {
  const a = c.after as { instructions?: string; examples?: { user: string; assistant: string }[]; text?: string } | string | null;
  const parts: string[] = [];
  if (typeof a === "string" && (c.path.startsWith("memory.") || c.path.endsWith(".instructions"))) parts.push(a);
  else if (a && typeof a === "object") {
    if (a.instructions) parts.push(`Instructions:\n${a.instructions}`);
    for (const [i, e] of (a.examples ?? []).entries()) parts.push(`Example ${i + 1}:\nQuestion: ${e.user}\nAnswer: ${e.assistant}`);
    if (typeof a.text === "string" && c.path.startsWith("memory.")) parts.push(a.text);
  }
  if (!parts.length) return null;
  return h("details", { class: "mini-details" }, h("summary", null, "Show the full text"), h("pre", { class: "chg-value", text: parts.join("\n\n") }));
}

/** Whether a later change (still in effect) touched the same setting. */
function touchedLater(c: Change, all: Change[]): boolean {
  return all.some((x) => x.id > c.id && !x.undone && (x.path === c.path || x.path === ALL_PATH || c.path === ALL_PATH || x.path.startsWith(`${c.path}.`) || c.path.startsWith(`${x.path}.`)));
}

function mount(el: HTMLElement, backend: Backend): () => void {
  let alive = true;
  let shownCount = PAGE;
  let filter = "";
  let busy = false;
  /** An imported file waiting for "Apply" (null when none). */
  let incoming: { controls: Controls; changes: ChangeDraft[] } | null = null;
  const live = h("p", { class: "sr-only", role: "status", "aria-live": "polite" });
  const disposers: (() => void)[] = [];

  setChildren(el, h("div", { class: "screen-loading", role: "status" }, h("span", { class: "spinner" }), " Loading your history..."));
  hub
    .load()
    .then(() => {
      if (!alive) return;
      render();
      disposers.push(hub.on(() => render()));
    })
    .catch((e: unknown) => {
      if (alive) setChildren(el, h("p", { class: "msg-error", role: "alert", text: `Could not load your history: ${errText(e)}` }));
    });

  const say = (text: string) => {
    live.textContent = text;
  };

  async function undo(c: Change): Promise<void> {
    if (busy) return;
    const all = hub.saved?.changes ?? [];
    if (touchedLater(c, all)) {
      const ok = await confirmDialog({
        title: "Undo this older change?",
        text: `A later change also touched this setting. Undoing "${c.what}" puts back the value from before it, which also replaces the later change. You can undo this undo too.`,
        confirm: "Undo anyway",
      });
      if (!ok) return;
    }
    busy = true;
    try {
      const made = await backend.undoChange(c.id);
      await hub.load();
      toast(made.what);
      say(made.what);
    } catch (e) {
      toast(`Could not undo: ${errText(e)}`, "error");
    } finally {
      busy = false;
      if (alive) render(); // the render during the call drew disabled buttons
    }
  }

  async function reset(section: ControlsSection, label: string): Promise<void> {
    if (busy) return;
    const all = section === "all";
    const ok = await confirmDialog({
      title: all ? "Reset everything to the defaults?" : `Reset ${label} to the defaults?`,
      text: all
        ? "Every section goes back to how the app started: priorities, rules, models, writing dials, tools, teams, assistants, memory notes and brain dials. The change history stays, and the reset is one entry in it: one Undo brings everything back."
        : `${label} goes back to how the app started. The other sections stay as they are. You can undo this in the list below.`,
      confirm: all ? "Reset everything" : "Reset",
      danger: true,
    });
    if (!ok) return;
    busy = true;
    try {
      const made = await backend.resetControls(section);
      await hub.load();
      const text = made.length ? `${made.length === 1 ? "1 change" : `${made.length} changes`} made: ${made.map((m) => m.what).join("; ")}.` : "Nothing needed to change: it already had the defaults.";
      toast(made.length ? `Reset done. ${made.length === 1 ? "1 change" : `${made.length} changes`} logged.` : "Already at the defaults.");
      say(text);
    } catch (e) {
      toast(`Could not reset: ${errText(e)}`, "error");
    } finally {
      busy = false;
      if (alive) render(); // the render during the call drew disabled buttons
    }
  }

  async function exportFile(): Promise<void> {
    try {
      const path = await backend.exportControlsFile();
      if (path) toast(`Saved your settings to ${path}.`);
    } catch (e) {
      toast(`Could not export: ${errText(e)}`, "error");
    }
  }

  async function importFile(): Promise<void> {
    try {
      const controls = await backend.importControlsFile();
      if (!controls || !hub.saved) return;
      const changes = diffControls(hub.saved, merged(hub.saved, controls, IMPORT_KEYS), hub.knobs, hub.namer);
      incoming = { controls, changes };
      render();
      el.querySelector<HTMLElement>("#import-preview-title")?.focus();
    } catch (e) {
      toast(`Could not import: ${errText(e)}`, "error");
    }
  }

  async function applyImport(): Promise<void> {
    if (!incoming || busy) return;
    busy = true;
    try {
      const made = await hub.save(incoming.controls, IMPORT_KEYS);
      incoming = null;
      toast(made.length ? `Imported. ${made.length === 1 ? "1 change" : `${made.length} changes`} made.` : "Imported. Nothing needed to change.");
      render();
    } catch (e) {
      toast(`Could not import: ${errText(e)}`, "error");
    } finally {
      busy = false;
      if (alive) render(); // the render during the call drew disabled buttons
    }
  }

  function changeRow(c: Change): HTMLElement {
    const sec = sectionOf(c.path);
    const redo = c.what.startsWith("Undid: ");
    const detailsId = uid("chg");
    return h(
      "li",
      { class: `chg-row${c.undone ? " undone" : ""}` },
      h("span", { class: "chg-time", text: timeOf(c.at), title: new Date(c.at).toLocaleString() }),
      h(
        "div",
        { class: "chg-main" },
        h("p", { class: "chg-what" }, h("span", { text: c.what }), c.undone ? h("span", { class: "badge", text: "Undone" }) : null),
        h(
          "div",
          { class: "chg-meta" },
          h("span", { class: "tag", text: sec.label }),
          h(
            "details",
            { class: "mini-details chg-details", id: detailsId },
            h("summary", null, "Show details"),
            h(
              "dl",
              { class: "facts" },
              h("dt", { text: "Setting" }),
              h("dd", { class: "mono", text: c.path === ALL_PATH ? "every setting" : c.path }),
              h("dt", { text: "Before" }),
              h("dd", null, h("pre", { class: "chg-value", text: shown(c.before) })),
              h("dt", { text: "After" }),
              h("dd", null, h("pre", { class: "chg-value", text: shown(c.after) })),
            ),
          ),
        ),
      ),
      c.undone
        ? h("span", { class: "chg-act muted small", text: "Undone" })
        : h(
            "button",
            {
              class: "btn small chg-act",
              type: "button",
              "aria-label": `${redo ? "Redo" : "Undo"}: ${c.what}`,
              disabled: busy,
              onclick: () => void undo(c),
            },
            vicon("undo", 14),
            redo ? "Redo" : "Undo",
          ),
    );
  }

  function list(): Child {
    const all = hub.saved?.changes ?? [];
    const rows = [...all].reverse().filter((c) => !filter || sectionOf(c.path).id === filter);
    if (rows.length === 0) {
      return h("p", { class: "empty-note", text: all.length ? "No changes in this section yet." : "No changes yet. When you save something on Controls or Assistants, it shows up here in plain words." });
    }
    const groups: { day: string; items: Change[] }[] = [];
    for (const c of rows.slice(0, shownCount)) {
      const day = dayLabel(c.at);
      const last = groups[groups.length - 1];
      if (last && last.day === day) last.items.push(c);
      else groups.push({ day, items: [c] });
    }
    return [
      groups.map((g) => h("div", { class: "chg-day" }, h("h3", { class: "sub-title", text: g.day }), h("ul", { class: "chg-list" }, g.items.map((c) => changeRow(c))))),
      rows.length > shownCount
        ? h(
            "button",
            {
              class: "btn small",
              type: "button",
              onclick: () => {
                shownCount += PAGE;
                render();
              },
            },
            `Show ${Math.min(PAGE, rows.length - shownCount)} more`,
          )
        : null,
    ];
  }

  function importPreview(): Child {
    if (!incoming) return null;
    const n = incoming.changes.length;
    // Changes that lower safety come first, marked.
    const lowers = incoming.changes.filter(lowersSafety);
    const ordered = [...lowers, ...incoming.changes.filter((c) => !lowersSafety(c))];
    return h(
      "section",
      { class: "ctl-section import-preview", "aria-labelledby": "import-preview-title" },
      h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "import-preview-title", tabindex: "-1", text: "Check before importing" })),
      h(
        "p",
        { class: "sec-lead", text: n ? `Importing this file would make ${n === 1 ? "1 change" : `${n} changes`}. Nothing has changed yet.` : "This file has the same settings you have now. Nothing would change." },
      ),
      lowers.length
        ? h("p", { class: "import-warn", role: "note" }, h("strong", { text: "Read the first changes carefully. " }), "They let tools run without asking you, stop the app asking before going online after reading your files, or change the assistant that shapes every chat.")
        : null,
      n
        ? h(
            "ul",
            { class: "change-list import-list" },
            ordered.map((c) =>
              h(
                "li",
                null,
                lowersSafety(c) ? h("span", { class: "badge warn", text: "Lowers safety" }) : null,
                h("span", { class: "tag", text: sectionOf(c.path).label }),
                " ",
                c.what,
                fullText(c),
              ),
            ),
          )
        : null,
      h("p", { class: "muted small", text: "Brain dials are not imported: they are made for the models on the " + MACHINE + " that built them. Every imported change can be undone here afterwards." }),
      h(
        "div",
        { class: "sec-foot" },
        n ? h("button", { class: "btn primary", type: "button", disabled: busy, onclick: () => void applyImport() }, n === 1 ? "Apply this change" : `Apply these ${n} changes`) : null,
        h(
          "button",
          {
            class: "btn",
            type: "button",
            onclick: () => {
              incoming = null;
              render();
            },
          },
          n ? "Cancel" : "Close",
        ),
      ),
    );
  }

  function render(): void {
    if (!alive || !hub.saved) return;
    const scrollTop = el.closest(".screen-host")?.scrollTop ?? 0;
    const focusedLabel = document.activeElement instanceof HTMLElement && el.contains(document.activeElement) ? document.activeElement.getAttribute("aria-label") : null;
    const filterId = uid("hf");
    const sel = h(
      "select",
      { class: "select", id: filterId },
      h("option", { value: "", text: "All sections", selected: filter === "" }),
      [...SECTIONS, { id: "xray", label: "Word-by-word X-ray" }].map((s) => h("option", { value: s.id, text: s.label, selected: filter === s.id })),
    );
    sel.addEventListener("change", () => {
      filter = sel.value;
      shownCount = PAGE;
      render();
      el.querySelector<HTMLElement>(`#${filterId}`)?.focus();
    });
    const resetHelp = help("reset", h("p", { text: "Reset puts one part of your settings back to how the app started. It is logged like any other change, so you can undo it here." }));
    const fileHelp = help(
      "export and import",
      h("p", { text: "Export saves all your settings (priorities, rules, models, dials, tools, teams, assistants and memory notes) to a file, for a backup or another " + MACHINE + ". Import reads such a file, checks it, and shows exactly what would change before anything is applied." }),
    );
    const n = hub.saved.changes.length;
    setChildren(
      el,
      screen(
        "History",
        "Every change you saved, in plain words, newest first. Undo any of them, reset a section, or move your settings to another " + MACHINE + " with a file.",
        importPreview(),
        h(
          "section",
          { class: "ctl-section", id: "history-list", "aria-labelledby": "history-list-title" },
          h(
            "div",
            { class: "sec-head" },
            h("h2", { class: "sec-title", id: "history-list-title", text: "Changes" }),
            h("span", { class: "muted small", text: n ? `${n} saved` : "" }),
            h("span", { class: "sec-spacer" }),
            h("label", { class: "muted small", for: filterId, text: "Show" }),
            sel,
          ),
          list(),
        ),
        h(
          "section",
          { class: "ctl-section", id: "history-reset", "aria-labelledby": "history-reset-title" },
          h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "history-reset-title", text: "Reset to the defaults" }), resetHelp.button),
          h("p", { class: "sec-lead", text: "Put one part back to how the app started. You are asked first, and you can undo it." }),
          resetHelp.panel,
          h(
            "ul",
            { class: "reset-grid" },
            SECTIONS.map((s) =>
              h("li", null, h("span", { text: s.label }), h("button", { class: "btn small", type: "button", "aria-label": `Reset ${s.label}`, disabled: busy, onclick: () => void reset(s.id, s.label) }, vicon("reset", 14), "Reset")),
            ),
          ),
          h("div", { class: "sec-foot" }, h("button", { class: "btn danger small", type: "button", disabled: busy, onclick: () => void reset("all", "everything") }, "Reset everything")),
        ),
        h(
          "section",
          { class: "ctl-section", id: "history-file", "aria-labelledby": "history-file-title" },
          h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "history-file-title", text: "Export and import" }), fileHelp.button),
          h("p", { class: "sec-lead", text: "Keep a copy of your settings in a file, or bring settings from a file. Importing shows what would change first." }),
          fileHelp.panel,
          h(
            "div",
            { class: "sec-foot" },
            h("button", { class: "btn", type: "button", onclick: () => void exportFile() }, vicon("exportFile", 15), "Export to a file"),
            h("button", { class: "btn", type: "button", onclick: () => void importFile() }, vicon("importFile", 15), "Import from a file"),
          ),
        ),
        h("p", { class: "muted small hist-foot" }, "Unsaved changes on other screens are not listed here until you save them. ", h("button", { class: "link-btn small", type: "button", onclick: () => shell.go("controls") }, "Go to Controls")),
      ),
      live,
    );
    el.closest(".screen-host")?.scrollTo({ top: scrollTop });
    if (focusedLabel) el.querySelector<HTMLElement>(`[aria-label="${CSS.escape(focusedLabel)}"]`)?.focus({ preventScroll: true });
  }

  return () => {
    alive = false;
    for (const d of disposers) d();
    el.replaceChildren();
  };
}

export const historyView: View = {
  id: "history",
  title: "History",
  blurb: "Every change you made, with undo.",
  mount,
};
