// "Your dials" tab of the brain screen: the list of brain dials, one dial's
// page (test bench, use it, details, delete) and the create wizard.

import type { Backend } from "../../backend";
import type { Dial } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { fmtWhenInSentence } from "../format";
import { icon } from "../icons";
import { announce } from "../toast";
import { confirmDialog } from "./confirm";
import { type DialData, assistantsUsing, isInstalled, layersText, loadDialData, modelName } from "./data";
import { details, helpButton, labelWithHelp } from "./explain";
import { errText } from "./run";
import { mountTestBench } from "./testbench";
import { mountUseIt } from "./useit";
import { type WizardDraft, mountWizard } from "./wizard";
import { signed } from "./words";
import { MACHINE } from "../machine";

type Route = { at: "list" } | { at: "dial"; id: string; built: boolean } | { at: "create"; draft: WizardDraft | null };

/** Mounts the dials tab; returns a cleanup function. */
export function mountDials(el: HTMLElement, backend: Backend): () => void {
  let data: DialData | null = null;
  let route: Route = { at: "list" };
  let inner: (() => void) | null = null;
  let destroyed = false;
  const notice = h("div", { class: "bx-notice-slot", role: "status", "aria-live": "polite" });
  const body = h("div", { class: "bx-dials-body" });
  setChildren(el, notice, body);

  const clearInner = () => {
    inner?.();
    inner = null;
  };

  const go = async (next: Route, reload = true, focus = true) => {
    clearInner();
    route = next;
    if (reload || !data) {
      setChildren(body, h("p", { class: "bx-loading" }, h("span", { class: "spinner" }), " Loading your brain dials..."));
      try {
        data = await loadDialData(backend);
      } catch (e) {
        if (destroyed) return;
        setChildren(
          body,
          h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not load your brain dials: ${errText(e)}` })),
          h("button", { class: "btn", type: "button", onclick: () => void go(route) }, "Try again"),
        );
        return;
      }
    }
    if (destroyed || route !== next) return;
    if (next.at === "list") renderList(data);
    else if (next.at === "dial") {
      const dial = data.controls.dials.find((d) => d.id === next.id);
      if (dial) renderDial(data, dial, next.built);
      else void go({ at: "list" }, false);
    } else renderCreate(data, next.draft);
    // Move focus to the new page's heading for keyboard and screen reader users.
    if (focus) body.querySelector<HTMLElement>("h2")?.focus();
  };

  const showNotice = (...children: (Node | string | null)[]) => {
    setChildren(notice, children.length ? h("div", { class: "bx-notice" }, ...children) : null);
  };

  // ---- List ------------------------------------------------------------------

  const renderList = (d: DialData) => {
    const dials = d.controls.dials;
    const newBtn = h("button", { class: "btn primary", type: "button", onclick: () => void go({ at: "create", draft: null }, false) }, icon("plus", 16), "New brain dial");
    const cards = dials.map((dial) => {
      const users = assistantsUsing(d.controls, dial.id);
      const installed = isInstalled(d.models, dial.model_id);
      const open = h("button", { class: "btn small primary", type: "button", onclick: () => void go({ at: "dial", id: dial.id, built: false }, false) }, "Try and use");
      const del = h("button", { class: "btn small danger", type: "button", "aria-label": `Delete ${dial.name}`, onclick: () => void remove(dial) }, icon("trash", 14), "Delete");
      return h(
        "li",
        { class: "bx-dial card" },
        h("div", { class: "bx-dial-main" }, h("h3", { class: "bx-dial-name", text: dial.name }), dial.description ? h("p", { class: "bx-dial-desc", text: dial.description }) : null),
        h(
          "ul",
          { class: "bx-tags", "aria-label": "About this dial" },
          h("li", { class: "bx-tag", text: `For ${modelName(d.models, dial.model_id)}` }),
          h("li", { class: "bx-tag", text: `Suggested strength ${signed(dial.recommended_strength)}` }),
          h("li", { class: "bx-tag", text: `Acts on ${layersText(dial)}` }),
          h("li", { class: "bx-tag", text: `${dial.positive.length} + ${dial.negative.length} examples` }),
          users.length ? h("li", { class: "bx-tag ok", text: `Used by ${users.join(", ")}` }) : null,
          installed ? null : h("li", { class: "bx-tag warn", text: "Model not installed" }),
        ),
        h("div", { class: "bx-dial-actions" }, open, del),
      );
    });
    setChildren(
      body,
      h(
        "section",
        { class: "bx-intro card", "aria-labelledby": "bx-intro-t" },
        h("h2", { id: "bx-intro-t", class: "bx-h2", tabindex: "-1" }, "What a brain dial does ", helpButton("dial")),
        h("p", { text: "A brain dial nudges the model's internal state toward examples you choose: “more like these” and “less like these”. Turn it up to lean toward the first set, down to lean toward the second. Your instructions stay the same and the model is not retrained." }),
        h(
          "ul",
          { class: "bx-list" },
          h("li", { text: "A dial works only for the model it was built for." }),
          h("li", { text: "Strong settings can make the model ramble, repeat itself or break. Start at the suggested strength." }),
          h("li", { text: "Building a dial takes about a minute on this " + MACHINE + ". Nothing leaves your computer." }),
        ),
      ),
      h("div", { class: "bx-list-head" }, h("h2", { class: "bx-h2", text: dials.length ? `Your dials (${dials.length})` : "Your dials" }), newBtn),
      dials.length
        ? h("ul", { class: "bx-dial-list" }, cards)
        : h(
            "div",
            { class: "bx-empty card" },
            h("p", { text: "You have no brain dials yet. Start from a ready-made example set (cheerful or gloomy, formal or casual, and more) and change it to taste." }),
            h("button", { class: "btn primary", type: "button", onclick: () => void go({ at: "create", draft: null }, false) }, "Make your first dial"),
          ),
    );
  };

  // ---- Delete ------------------------------------------------------------------

  const remove = async (dial: Dial) => {
    const users = data ? assistantsUsing(data.controls, dial.id) : [];
    const ok = await confirmDialog({
      title: `Delete the brain dial “${dial.name}”?`,
      text: users.length
        ? `${users.join(" and ")} use${users.length === 1 ? "s" : ""} this dial and will stop using it. Chats that had it on will answer without it.`
        : "Chats that had it on will answer without it.",
      hint: "You can undo this in History for 30 days; after that the dial's file is removed from this " + MACHINE + ", and you can build it again from the same examples.",
      confirm: "Delete dial",
      danger: true,
    });
    if (!ok) return;
    try {
      await backend.deleteDial(dial.id);
    } catch (e) {
      showNotice(h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not delete “${dial.name}”: ${errText(e)}` })));
      return;
    }
    const again: WizardDraft = { name: dial.name, description: dial.description, positive: dial.positive.join("\n"), negative: dial.negative.join("\n"), model_id: dial.model_id, template: null };
    showNotice(
      icon("check", 16),
      h("span", { text: `Deleted “${dial.name}”.` }),
      h(
        "button",
        {
          class: "btn small",
          type: "button",
          onclick: () => {
            showNotice();
            void go({ at: "create", draft: again }, false);
          },
        },
        "Build it again",
      ),
    );
    announce(`Deleted ${dial.name}.`);
    void go({ at: "list" });
  };

  // ---- One dial ----------------------------------------------------------------

  const renderDial = (d: DialData, dial: Dial, built: boolean) => {
    const bench = h("div");
    const use = h("div");
    const name = modelName(d.models, dial.model_id);
    const back = h("button", { class: "link-btn bx-back", type: "button", onclick: () => void go({ at: "list" }) }, "‹ All dials");
    const copy: WizardDraft = { name: `${dial.name} (copy)`, description: dial.description, positive: dial.positive.join("\n"), negative: dial.negative.join("\n"), model_id: dial.model_id, template: null };
    setChildren(
      body,
      back,
      h(
        "header",
        { class: "bx-dial-head" },
        h("h2", { class: "bx-h2 bx-dial-title", tabindex: "-1", text: dial.name }),
        dial.description ? h("p", { class: "bx-dial-desc", text: dial.description }) : null,
        h("p", { class: "muted small", text: `Built for ${name}. Suggested strength ${signed(dial.recommended_strength)}. Made ${fmtWhenInSentence(dial.created)}.` }),
      ),
      built ? h("p", { class: "bx-notice ok", role: "status" }, icon("check", 16), h("span", { text: "Your dial is ready. Try it below: the same message answered at three strengths." })) : null,
      h("section", { class: "bx-section", "aria-labelledby": "bx-try-t" }, h("h3", { id: "bx-try-t", class: "bx-h" }, "1. Try it"), bench),
      h("section", { class: "bx-section", "aria-labelledby": "bx-use-t" }, h("h3", { id: "bx-use-t", class: "bx-h" }, "2. Use it"), use),
      h(
        "section",
        { class: "bx-section" },
        details(
          "Show details",
          h(
            "div",
            { class: "bx-examples" },
            h("div", null, h("h4", { class: "bx-h4", text: `More like these (${dial.positive.length})` }), h("ul", { class: "bx-ex-list" }, dial.positive.map((t) => h("li", { text: t })))),
            h("div", null, h("h4", { class: "bx-h4", text: `Less like these (${dial.negative.length})` }), h("ul", { class: "bx-ex-list" }, dial.negative.map((t) => h("li", { text: t })))),
          ),
          h("p", { class: "muted small" }, labelWithHelp(`Acts on ${layersText(dial)} of the model.`, "dialLayers")),
          h("p", { class: "muted small", text: `Technical: steering vector (control vector) file ${dial.file}, applied with strength times the vector on those layers.` }),
        ),
      ),
      h(
        "div",
        { class: "bx-actions bx-dial-foot" },
        h("button", { class: "btn", type: "button", onclick: () => void go({ at: "create", draft: copy }, false) }, "Copy and edit the examples"),
        h("button", { class: "btn danger", type: "button", onclick: () => void remove(dial) }, icon("trash", 14), "Delete dial"),
      ),
    );
    const offBench = mountTestBench(bench, backend, dial, d.models);
    const offUse = mountUseIt(use, backend, dial, d.controls, d.models, () => {
      // Keep the list's "Used by" tags fresh next time it shows.
    });
    inner = () => {
      offBench();
      offUse();
    };
  };

  // ---- Create --------------------------------------------------------------------

  const renderCreate = (d: DialData, draft: WizardDraft | null) => {
    showNotice();
    inner = mountWizard(body, backend, d.models, draft, d.controls.dials.map((x) => x.name), (dial) => {
      if (dial) {
        announce(`Brain dial ${dial.name} is ready.`);
        void go({ at: "dial", id: dial.id, built: true });
      } else void go({ at: "list" }, false);
    });
  };

  void go(route, true, false);
  return () => {
    destroyed = true;
    clearInner();
    el.replaceChildren();
  };
}
