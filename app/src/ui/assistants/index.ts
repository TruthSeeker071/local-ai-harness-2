// The Assistants screen: a gallery of assistants (create from a starter,
// duplicate, delete, make default), the editor for one assistant with its
// "Try it" box, and the memory notes. Everything is a draft until Save; Save
// lists the changes it made.

import type { Assistant, Backend, Controls } from "../../backend";
import { h, setChildren } from "../dom";
import { clone, formatName, makeId, setPath } from "../controls/model";
import { ASSISTANT_KEYS, hub } from "../controls/store";
import { SaveBar, confirmDialog, errText, screen } from "../controls/widgets";
import { toast } from "../toast";
import type { View } from "../views/registry";
import { vicon } from "../views/icons";
import { shell } from "../views/shell";
import { editor, type EditorFocus } from "./editor";
import { memorySection, type MemoryFocus } from "./memory";
import { glyph } from "./glyphs";
import { TEMPLATES, blank } from "./templates";
import { TryIt } from "./tryit";

/** The unsaved draft and the open assistant, kept while you visit other screens. */
let kept: Controls | null = null;
let keptEditing: string | null = null;

function preview(text: string): string {
  const t = text.trim().replace(/\s+/g, " ");
  if (!t) return "No instructions yet.";
  return t.length > 150 ? `${t.slice(0, 147)}...` : t;
}

function facts(a: Assistant, c: Controls): string {
  const parts = [formatName(a.format)];
  if (a.examples.length) parts.push(`${a.examples.length} ${a.examples.length === 1 ? "example" : "examples"}`);
  parts.push(a.use_memory ? "uses memory notes" : "no memory notes");
  const dials = a.dials.filter((d) => c.dials.some((x) => x.id === d.dial_id)).length;
  if (dials) parts.push(`${dials} brain ${dials === 1 ? "dial" : "dials"}`);
  if (a.model) parts.push(`always ${hub.modelName(a.model)}`);
  return `${parts.join(", ")}.`;
}

function mount(el: HTMLElement, backend: Backend): () => void {
  let alive = true;
  const disposers: (() => void)[] = [];
  const tries = new Map<string, TryIt>();
  setChildren(el, h("div", { class: "screen-loading", role: "status" }, h("span", { class: "spinner" }), " Loading your assistants..."));
  hub
    .load()
    .then(() => {
      if (alive) build();
    })
    .catch((e: unknown) => {
      if (alive) setChildren(el, h("p", { class: "msg-error", role: "alert", text: `Could not load your assistants: ${errText(e)}` }));
    });

  function build(): void {
    let draft: Controls = kept ? kept : clone(hub.saved!);
    let editing: string | null = keptEditing && draft.assistants.some((a) => a.id === keptEditing) ? keptEditing : null;
    const body = h("div", { class: "asst-body" });

    const bar = new SaveBar({
      save: async () => {
        const changes = await hub.save(draft, ASSISTANT_KEYS);
        draft = clone(hub.saved!);
        kept = null;
        if (editing && !draft.assistants.some((a) => a.id === editing)) editing = null;
        render();
        bar.showSaved(changes);
        toast(changes.length ? `Saved ${changes.length === 1 ? "1 change" : `${changes.length} changes`}.` : "Saved.");
      },
      discard: () => {
        draft = clone(hub.saved!);
        kept = null;
        if (editing && !draft.assistants.some((a) => a.id === editing)) editing = null;
        render();
      },
      revert: (c) => {
        setPath(draft, c.path, c.before);
        if (editing && !draft.assistants.some((a) => a.id === editing)) editing = null;
        render();
      },
      history: () => shell.go("history"),
    });

    const update = () => {
      const pending = hub.pending(draft, ASSISTANT_KEYS);
      bar.update(pending, hub.problems(draft, ASSISTANT_KEYS));
      kept = pending.length ? draft : null;
      keptEditing = editing;
      shell.dirty("assistants", pending.length > 0);
      if (editing) tries.get(editing)?.refresh();
    };

    const changed = (redraw: boolean, focus?: EditorFocus | MemoryFocus) => {
      if (redraw) render(focus ?? null);
      else update();
    };

    const open = (id: string | null, focusTop = true) => {
      editing = id;
      render();
      el.closest(".screen-host")?.scrollTo({ top: 0 });
      if (focusTop) (el.querySelector<HTMLElement>(id ? "#ed-title" : "#asst-gallery-title") ?? el).focus?.({ preventScroll: true });
    };

    const create = (a: Omit<Assistant, "id">) => {
      const id = makeId(a.name, draft.assistants.map((x) => x.id));
      draft.assistants.push({ ...clone(a), id });
      open(id);
      queueMicrotask(() => el.querySelector<HTMLInputElement>(".ed-name")?.select());
    };

    const remove = async (a: Assistant) => {
      const ok = await confirmDialog({
        title: `Delete ${a.name.trim() || "this assistant"}?`,
        text: "Chats that used it will answer as your default assistant. You can bring it back with Discard before saving, or with Undo in History after saving.",
        confirm: "Delete",
        danger: true,
      });
      if (!ok) return;
      draft.assistants = draft.assistants.filter((x) => x.id !== a.id);
      if (draft.default_assistant === a.id) draft.default_assistant = null;
      tries.get(a.id)?.dispose();
      tries.delete(a.id);
      open(null);
    };

    const tryFor = (a: Assistant): TryIt => {
      let t = tries.get(a.id);
      if (!t) {
        t = new TryIt({
          backend,
          assistantId: () => a.id,
          assistantName: () => draft.assistants.find((x) => x.id === a.id)?.name.trim() || "this assistant",
          unsaved: () => {
            const saved = hub.saved?.assistants.find((x) => x.id === a.id);
            const now = draft.assistants.find((x) => x.id === a.id);
            return !saved || JSON.stringify(saved) !== JSON.stringify(now) || hub.pending(draft, ["memory"]).length > 0;
          },
          save: async () => {
            const changes = await hub.save(draft, ASSISTANT_KEYS);
            draft = clone(hub.saved!);
            kept = null;
            render();
            bar.showSaved(changes);
          },
          modelName: (id) => hub.modelName(id),
        });
        tries.set(a.id, t);
      }
      return t;
    };

    const card = (a: Assistant | null): HTMLElement => {
      const isDefault = (draft.default_assistant ?? null) === (a?.id ?? null);
      const name = a ? a.name.trim() || "Unnamed assistant" : "Plain (no assistant)";
      const makeDefault = h(
        "button",
        {
          class: "btn small",
          type: "button",
          onclick: () => {
            draft.default_assistant = a?.id ?? null;
            render();
          },
        },
        vicon("star", 14),
        "Make default",
      );
      return h(
        "li",
        { class: `asst-card${isDefault ? " is-default" : ""}` },
        h(
          "div",
          { class: "asst-card-head" },
          h("span", { class: "asst-icon", "aria-hidden": "true" }, glyph(a ? a.icon : "chat", a ? a.name : "Plain", 22)),
          h("div", { class: "asst-card-title" }, h("h3", { class: "asst-name", text: name }), isDefault ? h("span", { class: "badge ok", text: "Default for new chats" }) : null),
        ),
        h("p", { class: "asst-desc", text: a ? preview(a.instructions) : "No extra instructions: the model's usual behavior, with your writing dials from Controls." }),
        a ? h("p", { class: "asst-facts", text: facts(a, draft) }) : null,
        h(
          "div",
          { class: "asst-actions" },
          a ? h("button", { class: "btn small primary", type: "button", "aria-label": `Edit ${name}`, onclick: () => open(a.id) }, vicon("edit", 14), "Edit") : null,
          a
            ? h(
                "button",
                {
                  class: "btn small",
                  type: "button",
                  "aria-label": `Duplicate ${name}`,
                  onclick: () => create({ ...clone(a), name: `${a.name.trim() || "Assistant"} (copy)` }),
                },
                vicon("duplicate", 14),
                "Duplicate",
              )
            : null,
          isDefault ? null : makeDefault,
          a ? h("button", { class: "icon-btn asst-del", type: "button", title: `Delete ${name}`, "aria-label": `Delete ${name}`, onclick: () => void remove(a) }, vicon("trash", 16)) : null,
        ),
      );
    };

    const gallery = (focus: MemoryFocus): HTMLElement[] => [
      h(
        "section",
        { class: "ctl-section", id: "asst-gallery", "aria-labelledby": "asst-gallery-title" },
        h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "asst-gallery-title", tabindex: "-1", text: "Your assistants" })),
        h("p", { class: "sec-lead", text: "New chats use the default. You can switch assistant for any chat with the chooser under the message box." }),
        h("ul", { class: "asst-grid" }, card(null), draft.assistants.map((a) => card(a))),
      ),
      h(
        "section",
        { class: "ctl-section", id: "asst-new", "aria-labelledby": "asst-new-title" },
        h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "asst-new-title", text: "Make a new assistant" })),
        h("p", { class: "sec-lead", text: "Start from one of these and change anything, or start blank." }),
        h(
          "ul",
          { class: "tpl-grid" },
          TEMPLATES.map((t) =>
            h(
              "li",
              null,
              h(
                "button",
                { class: "tpl-btn", type: "button", onclick: () => create(t.make()) },
                h("span", { class: "asst-icon", "aria-hidden": "true" }, glyph(t.icon, t.name, 22)),
                h("span", { class: "tpl-text" }, h("strong", { text: t.name }), h("span", { class: "muted small", text: t.pitch })),
              ),
            ),
          ),
          h(
            "li",
            null,
            h(
              "button",
              { class: "tpl-btn blank", type: "button", onclick: () => create(blank()) },
              h("span", { class: "asst-icon", "aria-hidden": "true" }, vicon("plus", 20)),
              h("span", { class: "tpl-text" }, h("strong", { text: "Start blank" }), h("span", { class: "muted small", text: "Write everything yourself." })),
            ),
          ),
        ),
        draft.assistants.length >= 64 ? h("p", { class: "field-warn", text: "You have the most assistants allowed (64). Delete one to make a new one." }) : null,
      ),
      memorySection({ draft: () => draft, changed: (redraw, f) => changed(redraw, f) }, focus),
    ];

    function render(focus: EditorFocus | MemoryFocus = null): void {
      const a = editing ? draft.assistants.find((x) => x.id === editing) : undefined;
      if (editing && !a) editing = null;
      if (a) {
        const ed = editor(a, { draft: () => draft, changed, back: () => open(null), remove: (x) => void remove(x), editMemory, tryIt: tryFor }, typeof focus === "object" ? focus : null);
        setChildren(body, h("div", { class: "screen" }, h("div", { class: "screen-inner wide" }, ed)));
      } else {
        setChildren(
          body,
          screen(
            "Assistants",
            "An assistant is a personality for the AI: instructions, examples of good answers, an answer shape and its own dials. Nothing changes until you press Save.",
            gallery(typeof focus === "string" ? focus : null),
          ),
        );
      }
      update();
    }

    function editMemory(): void {
      open(null, false);
      const sec = el.querySelector<HTMLElement>("#memory-notes");
      sec?.scrollIntoView({ block: "start" });
      sec?.querySelector<HTMLElement>(".sec-title")?.setAttribute("tabindex", "-1");
      sec?.querySelector<HTMLElement>(".sec-title")?.focus({ preventScroll: true });
    }

    setChildren(el, h("div", { class: "asst-screen" }, body), bar.el);
    render();

    // Saved controls changed elsewhere (History undo, a new brain dial): follow them unless this screen has unsaved work.
    disposers.push(
      hub.on(() => {
        if (hub.pending(draft, ASSISTANT_KEYS).length === 0) {
          const scrollTop = el.closest(".screen-host")?.scrollTop ?? 0;
          draft = clone(hub.saved!);
          render();
          el.closest(".screen-host")?.scrollTo({ top: scrollTop });
        } else {
          // Keep the unsaved work but pick up dials made elsewhere.
          draft.dials = clone(hub.saved!.dials);
          update();
        }
      }),
    );
  }

  return () => {
    alive = false;
    for (const d of disposers) d();
    for (const t of tries.values()) t.dispose();
    el.replaceChildren();
  };
}

export const assistantsView: View = {
  id: "assistants",
  title: "Assistants",
  blurb: "Personalities you build and use.",
  mount,
};
