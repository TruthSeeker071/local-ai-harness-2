// "Your rules": "When my message mentions ..., treat it as ..." with a tester
// that shows how a typed message would be sorted under the unsaved rules.

import type { TaskRule } from "../../backend";
import type { TaskKind } from "../../backend/types";
import { h, setChildren } from "../dom";
import { vicon } from "../views/icons";
import { debounce, liveSection, type Ctx, type LiveSection } from "./ctx";
import { TASKS, makeId, taskName } from "./model";
import { pickName } from "./preview";
import { errText, uid } from "./widgets";

function ruleRow(ctx: Ctx, r: TaskRule): HTMLElement {
  const id = uid("rule");
  const words = h("input", {
    type: "text",
    id: `${id}-w`,
    class: "text-input rule-words",
    value: r.when_contains.join(", "),
    placeholder: "for example: SQL, database, query",
  });
  words.addEventListener("input", () => {
    r.when_contains = words.value
      .split(",")
      .map((w) => w.trim())
      .filter(Boolean);
    ctx.changed();
  });
  const kind = h(
    "select",
    { class: "select", id: `${id}-k` },
    TASKS.map((t) => h("option", { value: t, text: taskName(t), selected: t === r.treat_as })),
  );
  kind.addEventListener("change", () => {
    r.treat_as = kind.value as TaskKind;
    r.splittable = r.treat_as === "research";
    ctx.changed();
  });
  const on = h("input", { type: "checkbox", role: "switch", class: "switch-input", id: `${id}-on`, checked: r.enabled });
  on.addEventListener("change", () => {
    r.enabled = on.checked;
    row.classList.toggle("off", !r.enabled);
    ctx.changed();
  });
  const del = h(
    "button",
    {
      class: "icon-btn",
      type: "button",
      "aria-label": `Remove the rule for ${r.when_contains.join(", ") || "new words"}`,
      title: "Remove this rule",
      onclick: () => {
        ctx.draft.rules = ctx.draft.rules.filter((x) => x.id !== r.id);
        ctx.changed(["rules"]);
      },
    },
    vicon("trash", 16),
  );
  const row = h(
    "li",
    { class: `rule-row${r.enabled ? "" : " off"}` },
    h("label", { class: "switch-row rule-switch", for: `${id}-on`, title: "Use this rule" }, h("span", { class: "sr-only", text: "Use this rule" }), on, h("span", { class: "switch", "aria-hidden": "true" })),
    h(
      "div",
      { class: "rule-sentence" },
      h("label", { for: `${id}-w`, class: "rule-word", text: "When my message mentions" }),
      words,
      h("label", { for: `${id}-k`, class: "rule-word", text: "treat it as" }),
      kind,
    ),
    del,
  );
  return row;
}

/** Shows how a typed message would be sorted with the unsaved rules. */
function tester(ctx: Ctx): HTMLElement {
  const id = uid("tester");
  const input = h("input", { type: "text", id, class: "text-input", placeholder: "Type a message, for example: Why is my SQL query slow?" });
  const out = h("p", { class: "rule-test-out", role: "status", "aria-live": "polite" });
  let seq = 0;
  const run = debounce(() => {
    const text = input.value.trim();
    const my = ++seq;
    if (!text) {
      out.textContent = "";
      return;
    }
    ctx.backend
      .whatIf({ text, attachments: [], history_tokens: 0 }, ctx.effective(), null)
      .then((w) => {
        if (my !== seq) return;
        const signs = w.classification.signals.join("; ");
        setChildren(
          out,
          h("strong", { text: `Counts as: ${taskName(w.classification.task)}. ` }),
          signs ? h("span", { text: `Signs: ${signs}. ` }) : null,
          h("span", { text: `Would use ${pickName(w)}.` }),
        );
      })
      .catch((e: unknown) => {
        if (my === seq) out.textContent = `Could not check: ${errText(e)}`;
      });
  }, 220);
  input.addEventListener("input", run);
  ctx.onDraft(run);
  ctx.dispose(() => run.cancel());
  return h("div", { class: "rule-test card-inset" }, h("label", { for: id, class: "sub-title", text: "Test your rules" }), input, out);
}

export function rulesSection(ctx: Ctx): LiveSection {
  const test = tester(ctx);
  return liveSection(
    {
      id: "rules",
      title: "Your rules",
      lead: "Tell the app how to sort your messages. A message that matches a rule is treated as that kind of message, so it gets a model that is good at it.",
      explain:
        "Before it picks a model, the app decides what kind of message you sent: everyday chat, coding, images, a long document, careful reasoning or research. It guesses from signs such as code or attached files. Your rules come first: if a message contains one of the words, the app trusts your rule. The first rule that matches wins. Capital letters do not matter.",
      onReset: () => {
        ctx.draft.rules = [];
        ctx.changed(["rules"]);
      },
    },
    () => [
      ctx.draft.rules.length
        ? h("ul", { class: "rule-list" }, ctx.draft.rules.map((r) => ruleRow(ctx, r)))
        : h("p", { class: "empty-note", text: "No rules yet. Example: when a message mentions \"SQL\", treat it as a coding question." }),
      ctx.draft.rules.length ? h("p", { class: "muted small", text: "Separate words with commas. A rule needs at least one word." }) : null,
      h(
        "button",
        {
          class: "btn",
          type: "button",
          onclick: () => {
            const r: TaskRule = { id: makeId("rule", ctx.draft.rules.map((x) => x.id)), enabled: true, when_contains: [], treat_as: "code", splittable: false, note: "" };
            ctx.draft.rules.push(r);
            ctx.changed(["rules"]);
            document.querySelector<HTMLInputElement>("#rules .rule-row:last-child .rule-words")?.focus();
          },
        },
        vicon("plus", 15),
        "Add a rule",
      ),
      test,
    ],
  );
}
