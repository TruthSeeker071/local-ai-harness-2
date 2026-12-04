// The assistant editor: name and icon, instructions (with starter
// templates), teach-by-example pairs, answer shape, memory notes, its own
// writing dials, brain dials with strength, an optional model, and "Try it".
// Edits go into the Assistants draft; nothing applies until Save.

import type { Assistant, Controls, Dial, DialSetting, Knob, SamplingParams } from "../../backend";
import { h, type Child } from "../dom";
import { FORMATS, fmtKnobValue, fmtNum } from "../controls/model";
import { answerModels, modelOption, pinWarning } from "../controls/models";
import { genKnob, genKnobs } from "../controls/sections";
import { hub } from "../controls/store";
import { confirmDialog, help, segmented, switchControl, uid } from "../controls/widgets";
import { vicon } from "../views/icons";
import { shell } from "../views/shell";
import { glyph, glyphLabel } from "./glyphs";
import { ICONS, TEMPLATES } from "./templates";
import type { TryIt } from "./tryit";

export interface EditorHost {
  draft(): Controls;
  /** After a change; `redraw` re-draws the editor (for added or removed parts) and puts focus where `focus` says. */
  changed(redraw: boolean, focus?: EditorFocus): void;
  back(): void;
  /** Deletes the assistant after asking. */
  remove(a: Assistant): void;
  /** Shows the memory notes section. */
  editMemory(): void;
  /** The Try it box of this assistant (kept across re-draws). */
  tryIt(a: Assistant): TryIt;
}

const MAX_INSTRUCTIONS = 8000;
const MAX_EXAMPLES = 8;

/** Where focus goes after a re-draw. */
export type EditorFocus = { kind: "example"; index: number } | { kind: "add-example" } | null;

function words(text: string): number {
  return text.trim() ? text.trim().split(/\s+/).length : 0;
}

/** A small titled block inside the editor. */
function block(id: string, title: string, lead: string, explain: string | null, ...body: Child[]): HTMLElement {
  const hp = explain ? help(title.toLowerCase(), h("p", { text: explain })) : null;
  return h(
    "section",
    { class: "ctl-section ed-block", id, "aria-labelledby": `${id}-t` },
    h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: `${id}-t`, text: title }), hp?.button),
    lead ? h("p", { class: "sec-lead", text: lead }) : null,
    hp?.panel,
    ...body,
  );
}

function strengthWords(v: number, name: string): string {
  const a = Math.abs(v);
  if (a < 0.05) return "Off (no push)";
  const how = a < 0.75 ? "A little" : a < 1.75 ? "Clearly" : a < 2.75 ? "Strongly" : "Very strongly (answers may stop making sense)";
  return v > 0 ? `${how} toward ${name}` : `${how} away from ${name} (the opposite)`;
}

function nameAndLook(a: Assistant, host: EditorHost): HTMLElement {
  const nameId = uid("an");
  const name = h("input", { type: "text", class: "text-input ed-name", id: nameId, value: a.name, maxlength: "60", autocomplete: "off" });
  const warn = h("span", { class: "field-warn", role: "status" });
  name.addEventListener("input", () => {
    a.name = name.value;
    warn.textContent = name.value.trim() ? "" : "Give the assistant a name.";
    const title = document.getElementById("ed-title");
    if (title) title.textContent = name.value.trim() || "Unnamed assistant";
    host.changed(false);
  });
  const group = uid("icon");
  const icons = ICONS;
  const picker = h(
    "div",
    { class: "icon-picker", role: "radiogroup", "aria-label": "Icon" },
    icons.map((ic) => {
      const input = h("input", { type: "radio", name: group, value: ic, checked: ic === a.icon, class: "seg-input", "aria-label": `Icon: ${glyphLabel(ic)}` });
      input.addEventListener("change", () => {
        if (!input.checked) return;
        a.icon = ic;
        const big = document.getElementById("ed-icon");
        if (big) big.replaceChildren(glyph(ic, a.name, 28));
        host.changed(false);
      });
      return h("label", { class: "icon-choice" }, input, h("span", { "aria-hidden": "true" }, glyph(ic, a.name, 20)));
    }),
  );
  return block(
    "ed-look",
    "Name and look",
    "",
    null,
    h("div", { class: "field" }, h("label", { class: "field-label", for: nameId, text: "Name" }), name, warn),
    h("div", { class: "field" }, h("span", { class: "field-label", text: "Icon" }), picker),
  );
}

function instructions(a: Assistant, host: EditorHost): HTMLElement {
  const id = uid("ins");
  const area = h("textarea", { class: "text-input ed-instructions", id, rows: "7", maxlength: String(MAX_INSTRUCTIONS), "aria-describedby": `${id}-c` });
  area.value = a.instructions;
  const count = h("p", { class: "field-hint", id: `${id}-c` });
  const showCount = () => {
    const n = words(area.value);
    count.textContent = `${n} ${n === 1 ? "word" : "words"} (${area.value.length} of ${MAX_INSTRUCTIONS} characters). Every word is sent with each message and uses a little of the model's working memory.`;
  };
  showCount();
  area.addEventListener("input", () => {
    a.instructions = area.value;
    showCount();
    host.changed(false);
  });
  const starters = h(
    "div",
    { class: "starter-row" },
    h("span", { class: "muted small", text: "Start from:" }),
    TEMPLATES.map((t) =>
      h(
        "button",
        {
          class: "chip-btn",
          type: "button",
          title: t.pitch,
          onclick: async () => {
            const fresh = t.make().instructions;
            if (area.value.trim() && area.value.trim() !== fresh) {
              const ok = await confirmDialog({
                title: `Use the ${t.name} instructions?`,
                text: "This replaces the instructions you wrote. You can still discard the change before saving.",
                confirm: "Replace",
              });
              if (!ok) return;
            }
            area.value = fresh;
            a.instructions = fresh;
            showCount();
            host.changed(false);
            area.focus();
          },
        },
        t.name,
      ),
    ),
  );
  return block(
    "ed-instructions",
    "Instructions",
    "Tell it who to be, how to talk and what to avoid, in your own words.",
    "Instructions are a short text the model reads before every message in a chat with this assistant. They do not change the model itself; they change what it is told. You can see them, labeled, in the X-ray of any answer (\"What it was told\").",
    starters,
    h("label", { class: "sr-only", for: id, text: "Instructions" }),
    area,
    count,
  );
}

function examples(a: Assistant, host: EditorHost, focus: EditorFocus): HTMLElement {
  const list = a.examples.map((ex, i) => {
    const uId = uid("exu");
    const aId = uid("exa");
    const user = h("textarea", { class: "text-input", id: uId, rows: "2", placeholder: "For example: What is a mortgage?" });
    user.value = ex.user;
    const answer = h("textarea", { class: "text-input", id: aId, rows: "3", placeholder: "Write the answer you would like to get, in the style you want." });
    answer.value = ex.assistant;
    user.addEventListener("input", () => {
      ex.user = user.value;
      host.changed(false);
    });
    answer.addEventListener("input", () => {
      ex.assistant = answer.value;
      host.changed(false);
    });
    if (focus?.kind === "example" && focus.index === i) queueMicrotask(() => user.focus());
    return h(
      "li",
      { class: "example-row" },
      h(
        "div",
        { class: "example-head" },
        h("strong", { text: `Example ${i + 1}` }),
        h("span", { class: "sec-spacer" }),
        h(
          "button",
          {
            class: "link-btn small",
            type: "button",
            "aria-label": `Remove example ${i + 1}`,
            onclick: () => {
              a.examples.splice(i, 1);
              host.changed(true, { kind: "add-example" });
            },
          },
          "Remove",
        ),
      ),
      h("label", { class: "field-label", for: uId, text: "When someone writes" }),
      user,
      h("label", { class: "field-label", for: aId, text: "It answers like this" }),
      answer,
    );
  });
  const addBtn = h(
    "button",
    {
      class: "btn",
      type: "button",
      disabled: a.examples.length >= MAX_EXAMPLES,
      onclick: () => {
        a.examples.push({ user: "", assistant: "" });
        host.changed(true, { kind: "example", index: a.examples.length - 1 });
      },
    },
    vicon("plus", 15),
    "Add an example",
  );
  if (focus?.kind === "add-example") queueMicrotask(() => addBtn.focus());
  const empties = a.examples.filter((x) => !x.user.trim() || !x.assistant.trim()).length;
  return block(
    "ed-examples",
    "Teach by example",
    "Show one or two pairs of a message and the answer you would like. Examples often work better than long instructions.",
    "Each pair is shown to the model as an earlier exchange, so it copies the style, length and tone. Two or three good examples are usually enough. They use working memory too, so keep them short.",
    a.examples.length ? h("ol", { class: "example-list" }, list) : h("p", { class: "empty-note", text: "No examples yet." }),
    empties ? h("p", { class: "field-warn", text: "Examples with an empty half are skipped." }) : null,
    h("div", { class: "sec-foot" }, addBtn, a.examples.length >= MAX_EXAMPLES ? h("span", { class: "muted small", text: `At most ${MAX_EXAMPLES} examples.` }) : null),
  );
}

function answerShape(a: Assistant, host: EditorHost): HTMLElement {
  const helpText = h("p", { class: "field-hint", role: "status" });
  const show = () => {
    helpText.textContent = FORMATS.find((f) => f.value === a.format)?.help ?? "";
  };
  show();
  return block(
    "ed-format",
    "Answer shape",
    "How answers are laid out.",
    null,
    segmented(
      "Answer shape",
      FORMATS.map((f) => ({ value: f.value, label: f.label, help: f.help })),
      a.format,
      (v) => {
        a.format = v;
        show();
        host.changed(false);
      },
    ),
    helpText,
  );
}

function memory(a: Assistant, host: EditorHost): HTMLElement {
  const notes = host.draft().memory;
  const on = notes.filter((n) => n.enabled).length;
  return block(
    "ed-memory",
    "Memory notes",
    "",
    null,
    switchControl(
      "Use my memory notes",
      a.use_memory,
      (v) => {
        a.use_memory = v;
        host.changed(false);
      },
      notes.length
        ? `When on, your ${on} memory ${on === 1 ? "note that is" : "notes that are"} on ${on === 1 ? "is" : "are"} added to what this assistant is told.`
        : "You have no memory notes yet.",
    ),
    h("button", { class: "link-btn small", type: "button", onclick: () => host.editMemory() }, "Edit memory notes"),
  );
}

function ownDials(a: Assistant, host: EditorHost): HTMLElement {
  const main = hub.saved?.generation;
  const auto = (k: Knob) => {
    const key = k.path.slice("generation.".length) as keyof SamplingParams;
    const v = main?.[key] ?? null;
    return `Same as How it writes (${fmtKnobValue(k, v)})`;
  };
  const { main: first, more } = genKnobs();
  const changed = () => host.changed(false);
  const overridden = Object.keys(a.sampling).filter((k) => k !== "thinking" || a.sampling.thinking !== "auto").length;
  return block(
    "ed-dials",
    "Its own writing dials",
    "Automatic means this assistant uses the dials from Controls, How it writes. Change one here to give this assistant its own.",
    "For example, a creative writer can use more Creativity than your usual setting, and a fact-checker less. The dials only change how the model picks its words, not what it knows.",
    h("div", { class: "knob-grid" }, first.map((k) => genKnob(k, a.sampling, changed, auto))),
    h(
      "details",
      { class: "mini-details ed-more", open: overridden > first.length ? true : null },
      h("summary", null, "More dials"),
      h("div", { class: "knob-grid" }, more.map((k) => genKnob(k, a.sampling, changed, auto))),
    ),
  );
}

function dialRow(a: Assistant, d: Dial, host: EditorHost): HTMLElement {
  const id = uid("bd");
  const setting = (): DialSetting | undefined => a.dials.find((x) => x.dial_id === d.id);
  const value = h("span", { class: "knob-value" });
  const range = h("input", { type: "range", class: "knob-range", id, min: "-4", max: "4", step: "0.1", value: String(setting()?.strength ?? d.recommended_strength) });
  const show = () => {
    const on = !!setting();
    const v = Number(range.value);
    const text = on ? strengthWords(v, d.name) : "Not used by this assistant";
    value.textContent = on ? `${text} (${fmtNum(v)})` : text;
    range.disabled = !on;
    range.setAttribute("aria-valuetext", text);
    range.style.setProperty("--fill", `${((v + 4) / 8) * 100}%`);
    row.classList.toggle("off", !on);
  };
  range.addEventListener("input", () => {
    const s = setting();
    if (s) s.strength = Math.round(Number(range.value) * 10) / 10;
    show();
    host.changed(false);
  });
  const use = switchControl(
    `Use ${d.name}`,
    !!setting(),
    (v) => {
      if (v && !setting()) a.dials.push({ dial_id: d.id, strength: Math.round(Number(range.value) * 10) / 10 });
      else if (!v) a.dials = a.dials.filter((x) => x.dial_id !== d.id);
      show();
      host.changed(false);
    },
    d.description || undefined,
  );
  const row = h(
    "li",
    { class: "dial-row" },
    use,
    h(
      "div",
      { class: "knob" },
      h("div", { class: "knob-head" }, h("label", { class: "knob-label", for: id, text: "Strength" }), value),
      h("div", { class: "knob-track" }, range, h("div", { class: "knob-ends", "aria-hidden": "true" }, h("span", { text: "Opposite" }), h("span", { text: "Off" }), h("span", { text: "Stronger" }))),
      h("p", { class: "knob-effect", text: `Suggested: ${fmtNum(d.recommended_strength)}. Made for ${hub.modelName(d.model_id)}; it only works with that model.` }),
    ),
  );
  show();
  return row;
}

function brainDials(a: Assistant, host: EditorHost): HTMLElement {
  const dials = host.draft().dials;
  return block(
    "ed-brain",
    "Brain dials",
    "Push the model's inner state toward a quality you defined from examples, like cheerful or formal. Experimental.",
    "A brain dial is a direction inside the model, worked out from examples you gave (\"more like these, less like those\"). Turning it up adds that direction to the middle layers of the model while it writes (a negative strength pushes the opposite way). It changes the tone of answers without changing the instructions. Too much strength can make answers stop making sense.",
    dials.length
      ? h("ul", { class: "dial-list" }, dials.map((d) => dialRow(a, d, host)))
      : h("p", { class: "empty-note", text: "You have no brain dials yet. Make one on the Brain dials screen, then come back to use it here." }),
    h("div", { class: "sec-foot" }, h("button", { class: "btn small", type: "button", onclick: () => shell.go("brain") }, vicon("brain", 14), dials.length ? "Make or test brain dials" : "Make a brain dial")),
  );
}

function modelChoice(a: Assistant, host: EditorHost): HTMLElement {
  const id = uid("am");
  const models = answerModels();
  const sel = h(
    "select",
    { class: "select", id },
    h("option", { value: "", text: "Automatic (the app picks, following your priorities)", selected: a.model === null }),
    models.map((m) => modelOption(m, a.model)),
  );
  if (a.model && !models.some((m) => m.id === a.model)) sel.append(h("option", { value: a.model, text: a.model, selected: true }));
  const warn = h("p", { class: "field-warn small", role: "status" });
  const showWarn = () => {
    warn.textContent = pinWarning(sel.value) ?? "";
    warn.hidden = !warn.textContent;
  };
  showWarn();
  sel.addEventListener("change", () => {
    a.model = sel.value || null;
    showWarn();
    host.changed(false);
  });
  return block(
    "ed-model",
    "Model",
    "Usually best on Automatic. Choose a model only if this assistant should always use it.",
    null,
    h("div", { class: "field" }, h("label", { class: "field-label", for: id, text: "Model for this assistant" }), sel, warn),
  );
}

/** The whole editor for one assistant. */
export function editor(a: Assistant, host: EditorHost, focus: EditorFocus): HTMLElement {
  const isDefault = host.draft().default_assistant === a.id;
  const tryIt = host.tryIt(a);
  tryIt.refresh();
  return h(
    "div",
    { class: "asst-editor" },
    h(
      "div",
      { class: "ed-top" },
      h("button", { class: "btn small", type: "button", onclick: () => host.back() }, vicon("back", 14), "All assistants"),
      h("span", { class: "sec-spacer" }),
      h(
        "button",
        {
          class: "btn small",
          type: "button",
          disabled: isDefault,
          onclick: () => {
            host.draft().default_assistant = a.id;
            host.changed(true);
          },
        },
        vicon("star", 14),
        isDefault ? "Default for new chats" : "Make default",
      ),
      h("button", { class: "btn small danger", type: "button", onclick: () => host.remove(a) }, vicon("trash", 14), "Delete"),
    ),
    h(
      "header",
      { class: "ed-head" },
      h("span", { class: "asst-icon big", id: "ed-icon", "aria-hidden": "true" }, glyph(a.icon, a.name, 28)),
      h("h1", { class: "screen-title", id: "ed-title", tabindex: "-1", text: a.name.trim() || "Unnamed assistant" }),
      isDefault ? h("span", { class: "badge ok", text: "Default" }) : null,
    ),
    h(
      "div",
      { class: "ed-cols" },
      h(
        "div",
        { class: "ed-main" },
        nameAndLook(a, host),
        instructions(a, host),
        examples(a, host, focus),
        answerShape(a, host),
        memory(a, host),
        ownDials(a, host),
        brainDials(a, host),
        modelChoice(a, host),
      ),
      h("aside", { class: "ed-side", "aria-label": "Try this assistant" }, tryIt.el),
    ),
  );
}
