// "Use it": add a brain dial to an assistant (saved in the controls, with undo),
// or turn it on for a single chat from the chat screen.

import type { Backend, ModelRow } from "../../backend";
import type { Change, Controls, Dial } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { icon } from "../icons";
import { announce } from "../toast";
import { getControls, modelName, saveControls, undoChange } from "./data";
import { labelWithHelp } from "./explain";
import { errText } from "./run";
import { signed } from "./words";

/** Mounts the "use it" cards; `changed` is called after the controls were saved or undone. */
export function mountUseIt(el: HTMLElement, backend: Backend, dial: Dial, controls: Controls, models: ModelRow[], changed: () => void): () => void {
  const name = modelName(models, dial.model_id);
  const result = h("div", { class: "bx-result", role: "status", "aria-live": "polite" });
  // Read through `controls` each time: saves and undos replace its arrays.
  const assistants = () => controls.assistants;
  let refreshCard = () => {};

  const assistantCard = (): HTMLElement => {
    if (assistants().length === 0) {
      return h(
        "section",
        { class: "bx-use card" },
        h("h4", { class: "bx-h4", text: "Add it to an assistant" }),
        h("p", { class: "bx-sub", text: "You have no assistants yet. Make one on the Assistants screen (a named helper with its own instructions), then come back here to give it this dial." }),
      );
    }
    const select = h("select", { class: "bx-select", id: `bx-use-a-${dial.id}` }, assistants().map((a) => h("option", { value: a.id, text: `${a.icon ? `${a.icon} ` : ""}${a.name}` }))) as HTMLSelectElement;
    const strength = h("input", { type: "range", min: "-4", max: "4", step: "0.1", value: dial.recommended_strength.toFixed(1), class: "bx-slider", id: `bx-use-s-${dial.id}`, "aria-label": "Strength for this assistant" }) as HTMLInputElement;
    const sval = h("output", { class: "bx-strength-val", for: strength.id });
    const note = h("p", { class: "bx-sub" });
    const add = h("button", { class: "btn primary", type: "button" }, "Add to assistant");
    const remove = h("button", { class: "btn", type: "button", hidden: true }, "Remove from assistant");
    const refresh = () => {
      sval.textContent = signed(Number(strength.value));
      const a = assistants().find((x) => x.id === select.value);
      const has = a?.dials.find((d) => d.dial_id === dial.id);
      add.textContent = has ? "Update strength" : "Add to assistant";
      remove.hidden = !has;
      const parts: string[] = [];
      if (has) parts.push(`${a!.name} already uses this dial at ${signed(has.strength)}.`);
      if (a?.model && a.model !== dial.model_id) parts.push(`${a.name} is set to use ${modelName(models, a.model)}. This dial works only with ${name}, so it will be skipped for that assistant unless you change its model.`);
      else parts.push(`It takes effect whenever ${a?.name ?? "the assistant"} answers with ${name}.`);
      note.textContent = parts.join(" ");
    };
    select.addEventListener("change", refresh);
    strength.addEventListener("input", refresh);
    refresh();
    refreshCard = refresh;

    const save = async (mode: "set" | "remove") => {
      const id = select.value;
      add.disabled = remove.disabled = true;
      try {
        const next = structuredClone(await getControls(backend));
        const a = next.assistants.find((x) => x.id === id);
        if (!a) throw new Error("That assistant no longer exists.");
        a.dials = a.dials.filter((d) => d.dial_id !== dial.id);
        const s = Math.round(Number(strength.value) * 10) / 10;
        if (mode === "set") a.dials.push({ dial_id: dial.id, strength: s });
        const changes = await saveControls(backend, next);
        Object.assign(controls, next);
        const msg = mode === "set" ? `${a.name} now uses “${dial.name}” at ${signed(s)}.` : `Removed “${dial.name}” from ${a.name}.`;
        showDone(msg, changes);
        changed();
      } catch (e) {
        setChildren(result, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not save: ${errText(e)}` })));
      } finally {
        add.disabled = remove.disabled = false;
        refresh();
      }
    };
    add.addEventListener("click", () => void save("set"));
    remove.addEventListener("click", () => void save("remove"));

    return h(
      "section",
      { class: "bx-use card" },
      h("h4", { class: "bx-h4", text: "Add it to an assistant" }),
      h("p", { class: "bx-sub", text: "The assistant uses the dial for every answer, until you remove it. This is saved in your settings and can be undone from the change history." }),
      h("label", { class: "bx-field" }, h("span", { class: "bx-field-label", text: "Assistant" }), select),
      h("div", { class: "bx-field" }, h("div", { class: "bx-strength-row" }, labelWithHelp("Strength", "strength", "label", { for: strength.id, class: "bx-field-label bx-label" }), sval, h("span", { class: "muted small", text: `suggested ${signed(dial.recommended_strength)}` })), strength),
      note,
      h("div", { class: "bx-actions" }, add, remove),
    );
  };

  const showDone = (msg: string, changes: Change[]) => {
    const undo = h("button", { class: "btn small", type: "button" }, "Undo");
    undo.addEventListener("click", async () => {
      undo.disabled = true;
      try {
        for (const c of [...changes].reverse()) await undoChange(backend, c.id);
        const fresh = await getControls(backend);
        Object.assign(controls, fresh);
        refreshCard();
        setChildren(result, h("p", { class: "bx-ok", text: "Undone." }));
        announce("Undone.");
        changed();
      } catch (e) {
        undo.disabled = false;
        setChildren(result, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not undo: ${errText(e)}` })));
      }
    });
    setChildren(result, h("p", { class: "bx-ok" }, icon("check", 16), h("span", { text: msg }), changes.length ? undo : null));
    announce(msg);
  };

  setChildren(
    el,
    h(
      "div",
      { class: "bx-use-grid" },
      assistantCard(),
      h(
        "section",
        { class: "bx-use card" },
        h("h4", { class: "bx-h4", text: "Turn it on for one chat" }),
        h("p", { class: "bx-sub", text: `In a chat, click “Brain dials” above the message box and switch “${dial.name}” on. It applies to that chat only and is saved with it. While it is on, that chat uses ${name}, because the dial works only with that model.` }),
      ),
    ),
    result,
  );
  return () => el.replaceChildren();
}
