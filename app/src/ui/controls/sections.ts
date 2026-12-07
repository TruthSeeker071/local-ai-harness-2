// The smaller Controls sections: "How it writes" (every generation knob plus
// the choice wheel), "Safety and tools", "Teams", "Word-by-word X-ray" and
// the way to version 1's app settings.

import type { Knob, SamplingParams, ThinkingMode, ToolPolicy } from "../../backend";
import { h } from "../dom";
import { vicon } from "../views/icons";
import { shell } from "../views/shell";
import { liveSection, type Ctx, type LiveSection } from "./ctx";
import { POLICIES, TOOLS, knobFor, withSectionDefaults } from "./model";
import { hub } from "./store";
import { ChoiceWheel } from "./wheel";
import { knobControl, segmented } from "./widgets";
import { MACHINE } from "../machine";

/** Generation knobs people change most, shown first. */
const MAIN = ["temperature", "top_p", "max_tokens", "thinking"];

type GenKey = Exclude<keyof SamplingParams, "thinking">;

/** A control for one generation knob writing into `target` (null = automatic). */
export function genKnob(k: Knob, target: SamplingParams, changed: () => void, autoText?: (k: Knob) => string): HTMLElement {
  const key = k.path.slice("generation.".length) as keyof SamplingParams;
  if (key === "thinking") {
    return knobControl(k, target.thinking, (v) => {
      target.thinking = (v as ThinkingMode) ?? "auto";
      changed();
    });
  }
  return knobControl(
    k,
    target[key as GenKey] ?? null,
    (v) => {
      if (v === null || v === undefined || (typeof v === "number" && !isFinite(v))) delete target[key as GenKey];
      else target[key as GenKey] = v as number;
      changed();
    },
    { nullable: true, autoText: autoText?.(k) },
  );
}

/** Generation knobs from the knob list, main ones first. */
export function genKnobs(): { main: Knob[]; more: Knob[] } {
  const all = hub.knobs.filter((k) => k.path.startsWith("generation."));
  const key = (k: Knob) => k.path.slice("generation.".length);
  return { main: all.filter((k) => MAIN.includes(key(k))), more: all.filter((k) => !MAIN.includes(key(k))) };
}

export function writingSection(ctx: Ctx): LiveSection {
  let sec: LiveSection | null = null;
  const knobsBox = h("div", { class: "writing-knobs" });
  const drawKnobs = () => {
    const { main, more } = genKnobs();
    const changed = () => ctx.changed();
    knobsBox.replaceChildren(
      h("div", { class: "knob-grid" }, main.map((k) => genKnob(k, ctx.draft.generation, changed))),
      h("h3", { class: "sub-title", text: "More dials" }),
      h("div", { class: "knob-grid" }, more.map((k) => genKnob(k, ctx.draft.generation, changed))),
    );
  };
  const wheel = new ChoiceWheel(ctx, () => drawKnobs());
  sec = liveSection(
    {
      id: "generation",
      title: "How it writes",
      lead: "Dials for how the model chooses its words. Automatic uses the model's usual setting. Assistants can override these with their own.",
      explain:
        "These dials go to the model with every message. They do not change what the model knows; they change how it picks each next word from the words it thinks are likely. The choice wheel below shows exactly that on a real example.",
      onReset: () => {
        ctx.draft.generation = withSectionDefaults(ctx.draft, "generation").generation;
        ctx.changed(["generation"]);
      },
    },
    () => {
      drawKnobs();
      return [knobsBox, wheel.el];
    },
  );
  return sec;
}

export function toolsSection(ctx: Ctx): LiveSection {
  return liveSection(
    {
      id: "tools",
      title: "Safety and tools",
      lead: "For big tasks, helpers can use tools: read your shared folders, fetch web pages or write files. Choose what each tool may do.",
      explain:
        "Tools let helpers act, not just write. Reading only looks at files in the folders you shared in App settings. Fetching web pages sends a request to the internet. Writing changes files. \"Usual\" keeps the safe defaults: risky tools ask you first and the others run.",
      onReset: () => {
        ctx.draft.tools = withSectionDefaults(ctx.draft, "tools").tools;
        ctx.changed(["tools"]);
      },
    },
    () => {
      const extra = Object.keys(ctx.draft.tools.per_tool).filter((t) => !TOOLS.some((x) => x.id === t));
      const rows = [...TOOLS, ...extra.map((id) => ({ id, label: id, does: "A tool from a tool server you added in App settings.", risk: "risky" as const }))];
      const webKnob = knobFor("tools.ask_before_web_after_reading", hub.knobs)!;
      const warn = h("p", {
        class: "warn-box",
        role: "note",
        hidden: ctx.draft.tools.ask_before_web_after_reading,
        text: "With this off, a helper that has read one of your files could send its contents to a website without asking you.",
      });
      return [
        h(
          "ul",
          { class: "tool-rows" },
          rows.map((t) =>
            h(
              "li",
              { class: "tool-row" },
              h(
                "div",
                { class: "tool-text" },
                h("strong", { text: t.label }),
                h("span", { class: `risk risk-${t.risk}`, text: t.risk === "read_only" ? "Only reads" : t.risk === "network" ? "Uses the internet" : "Makes changes" }),
                h("span", { class: "muted small tool-does", text: t.does }),
              ),
              segmented(`${t.label}: when to run`, POLICIES, (ctx.draft.tools.per_tool[t.id] ?? "default") as ToolPolicy, (v) => {
                if (v === "default") delete ctx.draft.tools.per_tool[t.id];
                else ctx.draft.tools.per_tool[t.id] = v;
                ctx.changed();
              }),
            ),
          ),
        ),
        h("p", { class: "muted small", text: "Usual: risky tools ask first, the others run. Always ask: ask every time. Allow: never ask. Never: the tool is switched off." }),
        knobControl(webKnob, ctx.draft.tools.ask_before_web_after_reading, (v) => {
          ctx.draft.tools.ask_before_web_after_reading = v === true;
          warn.hidden = v === true;
          ctx.changed();
        }),
        warn,
      ];
    },
  );
}

export function teamSection(ctx: Ctx): LiveSection {
  return liveSection(
    {
      id: "team",
      title: "Teams",
      lead: "For big research tasks, a lead model can split the work and hand the parts to helper models.",
      explain:
        "A team runs several copies of a smaller model side by side. That finishes big tasks sooner but uses more memory. The app only forms a team when the task splits into parts and this " + MACHINE + " has room.",
      onReset: () => {
        ctx.draft.team = withSectionDefaults(ctx.draft, "team").team;
        ctx.changed(["team"]);
      },
    },
    () => [
      h(
        "div",
        { class: "knob-grid" },
        knobControl(knobFor("team.mode", hub.knobs)!, ctx.draft.team.mode, (v) => {
          ctx.draft.team.mode = v === "never" ? "never" : "auto";
          ctx.changed();
        }),
        knobControl(
          knobFor("team.max_helpers", hub.knobs)!,
          ctx.draft.team.max_helpers,
          (v) => {
            ctx.draft.team.max_helpers = typeof v === "number" && isFinite(v) ? v : null;
            ctx.changed();
          },
          { nullable: true },
        ),
      ),
      // Version 1's master switch for teams lives in App settings; say so when it is off.
      shell.store?.settings?.agents_enabled === false
        ? h(
            "p",
            { class: "field-warn" },
            "Teams are switched off in App settings (\"Use helper teams\"), so these choices wait until you turn them on there. ",
            h("button", { class: "link-btn", type: "button", onclick: () => shell.openSettings() }, "Open app settings"),
          )
        : null,
    ],
  );
}

export function xraySection(ctx: Ctx): LiveSection {
  return liveSection(
    {
      id: "xray",
      title: "Word-by-word X-ray",
      lead: "Lets you open any answer and see how sure the model was of each word, and which words it almost chose.",
      explain:
        "When this is on, the model also reports, for every word it writes, its chance for that word and for the runner-up words. The X-ray of an answer shows them, and you can rewrite the answer from any word. It costs the model a little extra work.",
    },
    () => [
      knobControl(knobFor("xray_words", hub.knobs)!, ctx.draft.xray_words, (v) => {
        ctx.draft.xray_words = v === true;
        ctx.changed();
      }),
    ],
  );
}

export function appSettingsSection(): HTMLElement {
  return h(
    "section",
    { class: "ctl-section", id: "app-settings", "aria-labelledby": "app-settings-title" },
    h("div", { class: "sec-head" }, h("h2", { class: "sec-title", id: "app-settings-title", text: "App settings" })),
    h("p", { class: "sec-lead", text: "More settings live here: the folders helpers may read, how messages are sorted, tool servers, the models on this " + MACHINE + " and the speed test. They save on their own." }),
    h("button", { class: "btn", type: "button", onclick: () => shell.openSettings() }, vicon("gear", 15), "Open app settings"),
  );
}
