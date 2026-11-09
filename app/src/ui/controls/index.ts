// The Controls screen: what matters to you (with a live preview), your
// rules, models, how it writes (with the choice wheel), safety and tools,
// teams, the word-by-word X-ray, and the way to version 1's app settings.
// Everything is a draft until Save; Save lists the changes it made.

import type { Backend, Controls } from "../../backend";
import { h, setChildren } from "../dom";
import { toast } from "../toast";
import type { View } from "../views/registry";
import { shell } from "../views/shell";
import type { Ctx, LiveSection } from "./ctx";
import { clone, setPath } from "./model";
import { modelsSection } from "./models";
import { prioritiesSection } from "./preview";
import { rulesSection } from "./rules";
import { appSettingsSection, teamSection, toolsSection, writingSection, xraySection } from "./sections";
import { CONTROLS_KEYS, hub, merged } from "./store";
import { SaveBar, errText, screen } from "./widgets";

/** The unsaved draft, kept while you visit other screens. */
let kept: Controls | null = null;

function mount(el: HTMLElement, backend: Backend): () => void {
  let alive = true;
  const disposers: (() => void)[] = [];
  setChildren(el, h("div", { class: "screen-loading", role: "status" }, h("span", { class: "spinner" }), " Loading your controls..."));
  hub
    .load()
    .then(() => {
      if (alive) build();
    })
    .catch((e: unknown) => {
      if (alive) setChildren(el, h("p", { class: "msg-error", role: "alert", text: `Could not load your controls: ${errText(e)}` }));
    });

  function build(): void {
    let draft: Controls = kept ? kept : clone(hub.saved!);
    const listeners = new Set<() => void>();
    const sections: LiveSection[] = [];
    const ctx: Ctx = {
      backend,
      get draft() {
        return draft;
      },
      effective: () => merged(hub.saved!, draft, CONTROLS_KEYS),
      changed: (rerender) => {
        for (const id of rerender ?? []) sections.find((s) => s.id === id)?.refresh();
        update();
        for (const fn of listeners) fn();
      },
      onDraft: (fn) => {
        listeners.add(fn);
        return () => listeners.delete(fn);
      },
      dispose: (fn) => disposers.push(fn),
    };
    const bar = new SaveBar({
      save: async () => {
        const changes = await hub.save(draft, CONTROLS_KEYS);
        draft = clone(hub.saved!);
        kept = null;
        refreshAll();
        bar.showSaved(changes);
        toast(changes.length ? `Saved ${changes.length === 1 ? "1 change" : `${changes.length} changes`}.` : "Saved.");
      },
      discard: () => {
        draft = clone(hub.saved!);
        kept = null;
        refreshAll();
      },
      revert: (c) => {
        setPath(draft, c.path, c.before);
        refreshAll();
      },
      history: () => shell.go("history"),
    });
    const update = () => {
      const pending = hub.pending(draft, CONTROLS_KEYS);
      bar.update(pending, hub.problems(draft, CONTROLS_KEYS));
      kept = pending.length ? draft : null;
      shell.dirty("controls", pending.length > 0);
    };
    const refreshAll = () => {
      for (const s of sections) s.refresh();
      update();
      for (const fn of listeners) fn();
    };

    sections.push(prioritiesSection(ctx), rulesSection(ctx), modelsSection(ctx), writingSection(ctx), toolsSection(ctx), teamSection(ctx), xraySection(ctx));
    const toc = h(
      "nav",
      { class: "toc", "aria-label": "Sections" },
      h(
        "ul",
        null,
        sections.map((s) =>
          h("li", null, h("a", { href: `#${s.id}`, onclick: (e: Event) => jump(e, s.el), text: s.el.querySelector(".sec-title")?.textContent ?? s.id })),
        ),
        h("li", null, h("a", { href: "#app-settings", onclick: (e: Event) => jump(e, el.querySelector("#app-settings")), text: "App settings" })),
      ),
    );
    setChildren(
      el,
      screen(
        "Controls",
        "Change how the app picks a model and how the model writes. Nothing changes until you press Save, and every change can be undone in History.",
        toc,
        sections.map((s) => s.el),
        appSettingsSection(),
      ),
      bar.el,
    );
    update();

    // Saved controls changed elsewhere (History undo, Assistants): follow them unless this screen has unsaved work.
    disposers.push(
      hub.on(() => {
        if (hub.pending(draft, CONTROLS_KEYS).length === 0) {
          draft = clone(hub.saved!);
          refreshAll();
        } else update();
      }),
    );
    // A model downloaded or removed in App settings: refresh the model list.
    const store = shell.store;
    if (store) {
      disposers.push(
        store.on("models", () => {
          hub.models = store.models;
          sections.find((s) => s.id === "models")?.refresh();
        }),
      );
    }
  }

  function jump(e: Event, target: Element | null): void {
    e.preventDefault();
    if (!target) return;
    target.scrollIntoView({ behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
    const heading = target.querySelector<HTMLElement>(".sec-title");
    if (heading) {
      heading.setAttribute("tabindex", "-1");
      heading.focus({ preventScroll: true });
    }
  }

  return () => {
    alive = false;
    for (const d of disposers) d();
    el.replaceChildren();
  };
}

export const controlsView: View = {
  id: "controls",
  title: "Controls",
  blurb: "How the app picks a model and how the model writes.",
  mount,
};
