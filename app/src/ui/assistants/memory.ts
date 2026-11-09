// "Memory notes": facts the AI should always know about you, each with an
// on/off switch. Edited in the Assistants draft; nothing applies until Save.

import type { Controls } from "../../backend";
import { h } from "../dom";
import { makeId } from "../controls/model";
import { help, switchControl, uid } from "../controls/widgets";
import { vicon } from "../views/icons";

export interface MemoryHost {
  draft(): Controls;
  /** After a change; `redraw` re-draws the list and puts focus where `focus` says. */
  changed(redraw: boolean, focus?: MemoryFocus): void;
}

const MAX_NOTE = 400;

/** Where focus goes after a re-draw: the newest note, or the "new note" box. */
export type MemoryFocus = "last" | "add" | null;

/** The memory notes section. */
export function memorySection(host: MemoryHost, focus: MemoryFocus = null): HTMLElement {
  const notes = host.draft().memory;
  const lead = h("span");
  const count = () => {
    const on = notes.filter((n) => n.enabled).length;
    lead.textContent = notes.length ? `${on} of ${notes.length} ${notes.length === 1 ? "note is" : "notes are"} on.` : "";
  };
  count();
  const hp = help(
    "memory notes",
    h("p", { text: "Memory notes are short facts about you that are added to what the model is told, before your message. The model does not remember anything between chats by itself; these notes are how it knows them." }),
    h("p", { text: "Only notes that are on are sent, and only to assistants that use memory notes. Each note takes a little of the model's working memory (its context), so keep them short." }),
  );
  const addInput = h("input", {
    type: "text",
    class: "text-input",
    id: uid("mem-new"),
    maxlength: String(MAX_NOTE),
    placeholder: "For example: I am a nurse and work night shifts.",
    "aria-label": "New memory note",
  });
  const add = () => {
    const text = addInput.value.trim();
    if (!text) {
      addInput.focus();
      return;
    }
    const d = host.draft();
    d.memory.push({ id: makeId(text.split(/\s+/).slice(0, 3).join(" "), d.memory.map((m) => m.id)), text, enabled: true });
    host.changed(true, "add");
  };
  addInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing) {
      e.preventDefault();
      add();
    }
  });

  const rows = notes.map((n, i) => {
    const id = uid("mem");
    const input = h("input", { type: "text", class: "text-input memory-text", id, value: n.text, maxlength: String(MAX_NOTE), "aria-label": `Memory note ${i + 1}` });
    const warn = h("span", { class: "field-warn", role: "status" });
    input.addEventListener("input", () => {
      n.text = input.value;
      warn.textContent = input.value.trim() ? "" : "A note cannot be empty. Delete it instead.";
      host.changed(false);
    });
    const sw = switchControl("Use", n.enabled, (v) => {
      n.enabled = v;
      row.classList.toggle("off", !v);
      count();
      host.changed(false);
    });
    sw.querySelector("input")?.setAttribute("aria-label", `Use memory note ${i + 1}`);
    const del = h(
      "button",
      {
        class: "icon-btn",
        type: "button",
        title: "Delete this note",
        "aria-label": `Delete memory note ${i + 1}`,
        onclick: () => {
          const d = host.draft();
          d.memory = d.memory.filter((m) => m.id !== n.id);
          host.changed(true, "add");
        },
      },
      vicon("trash", 16),
    );
    if (focus === "last" && i === notes.length - 1) queueMicrotask(() => input.focus());
    const row = h("li", { class: `memory-row${n.enabled ? "" : " off"}` }, sw, h("div", { class: "memory-main" }, input, warn), del);
    return row;
  });
  if (focus === "add") queueMicrotask(() => addInput.focus());

  return h(
    "section",
    { class: "ctl-section", id: "memory-notes", "aria-labelledby": "memory-notes-title" },
    h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "memory-notes-title", text: "Memory notes" }), hp.button),
    h("p", { class: "sec-lead" }, "Facts the AI should always know about you. ", lead),
    hp.panel,
    notes.length ? h("ul", { class: "memory-list" }, rows) : h("p", { class: "empty-note", text: "No memory notes yet. Add a fact you would otherwise repeat in every chat." }),
    h("div", { class: "memory-add" }, addInput, h("button", { class: "btn", type: "button", onclick: add }, vicon("plus", 15), "Add note")),
  );
}
