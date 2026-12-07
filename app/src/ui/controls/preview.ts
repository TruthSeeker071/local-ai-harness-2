// "What matters to you": the four priority sliders and the live preview.
// For four sample messages (and one of your own), the preview asks the
// backend which model the app would use with the saved settings and with the
// unsaved ones (backend.whatIf), optionally pretending this Mac is another one.

import type { Controls, UserRequestLite, WhatIf } from "../../backend";
import { h, setChildren } from "../dom";
import { fmtBytes, fmtRam } from "../format";
import { shell } from "../views/shell";
import { glyph } from "../assistants/glyphs";
import { getItButton } from "../models/get";
import { debounce, liveSection, type Ctx, type LiveSection } from "./ctx";
import { exportable, knobFor, taskName, withSectionDefaults } from "./model";
import { hub } from "./store";
import { errText, help, knobControl, priorityWords, uid } from "./widgets";
import { MACHINE } from "../machine";

interface Sample {
  id: string;
  label: string;
  icon: string;
  req: UserRequestLite;
}

/** The four sample messages of the preview. */
export const SAMPLES: Sample[] = [
  { id: "greeting", label: "A greeting", icon: "chat", req: { text: "Hi! How are you today?", attachments: [], history_tokens: 0 } },
  {
    id: "code",
    label: "A coding question",
    icon: "wrench",
    req: { text: "Can you fix my Python function? It should remove duplicate rows from a CSV file.", attachments: [], history_tokens: 0 },
  },
  {
    id: "document",
    label: "A long document",
    icon: "book",
    req: {
      text: "Summarize this report in five bullet points.",
      attachments: [{ name: "annual-report-2025.pdf", kind: "pdf", bytes: 1_840_000, text_chars: 160_000 }],
      history_tokens: 0,
    },
  },
  {
    id: "research",
    label: "A research task",
    icon: "magnifier",
    req: { text: "Research heat pumps versus gas boilers for an old house and compare the running costs.", attachments: [], history_tokens: 0 },
  },
];

const PRIORITY_KEYS = ["quality", "speed", "battery", "headroom"] as const;

/** "A Mac with 8 GB of memory" for "mac-8gb". */
export function profileName(id: string): string {
  const m = /^mac-(\d+)gb$/.exec(id);
  return m ? `A Mac with ${m[1]} GB of memory` : id;
}

function thisMac(): string {
  const hw = shell.store?.status?.hardware;
  return hw ? `This ${MACHINE} (${hw.chip}, ${fmtRam(hw.total_memory_bytes)})` : "This " + MACHINE;
}

/**
 * "Qwen 3.5 9B", "Qwen 3.5 9B (not downloaded yet)", "No model fits". Without
 * `hint`, the better model that is not downloaded is left out (a "Get it" line
 * below says it instead).
 */
export function pickName(w: WhatIf, hint = true): string {
  if (!w.pick) return "No model can answer";
  const name = hub.modelName(w.pick.model_id);
  const better = hint && w.if_downloaded ? ` (${w.if_downloaded.name} would be picked if you download it, ${fmtBytes(w.if_downloaded.bytes)})` : "";
  return `${name}${w.pick.needs_download ? " (not downloaded yet)" : ""}${w.team?.mode === "team" ? ", with helpers" : ""}${better}`;
}

function samePick(a: WhatIf, b: WhatIf): boolean {
  return (a.pick?.model_id ?? null) === (b.pick?.model_id ?? null) && (a.team?.mode ?? "solo") === (b.team?.mode ?? "solo");
}

/** The "Why" panel: kind of message, reasons, notes and the scoreboard. */
export function whyPanel(w: WhatIf): HTMLElement {
  const rows = w.scoreboard.rows.slice(0, 7);
  const max = Math.max(...rows.map((r) => r.total), 0.0001);
  const capId = uid("cap");
  return h(
    "div",
    { class: "wi-why" },
    h("p", null, h("strong", { text: "Kind of message: " }), taskName(w.classification.task), w.classification.signals.length ? h("span", { class: "muted", text: ` (signs: ${w.classification.signals.join("; ")})` }) : null),
    w.pick?.reasons.length ? h("ul", { class: "wi-reasons" }, w.pick.reasons.map((r) => h("li", { text: r }))) : null,
    w.scoreboard.notes.length ? h("ul", { class: "wi-notes" }, w.scoreboard.notes.map((n) => h("li", { text: n }))) : null,
    h(
      "div",
      { class: "table-scroll" },
      h(
        "table",
        { class: "score-table", "aria-describedby": capId },
        h("thead", null, h("tr", null, h("th", { scope: "col", text: "Model" }), h("th", { scope: "col", text: "Score" }), h("th", { scope: "col", text: "Note" }))),
        h(
          "tbody",
          null,
          rows.map((r) =>
            h(
              "tr",
              { class: r.chosen ? "chosen" : r.rejected ? "rejected" : "" },
              h("td", { text: r.name }),
              h(
                "td",
                { class: "score-cell" },
                h("span", { class: "score-bar", "aria-hidden": "true" }, h("span", { style: `width:${Math.max(2, (r.total / max) * 100)}%` })),
                h("span", { class: "score-num", text: r.rejected ? "0" : r.total.toFixed(2) }),
              ),
              h("td", { text: r.chosen ? "Picked" : (r.rejected ?? (r.installed ? "" : "Not downloaded yet")) }),
            ),
          ),
        ),
      ),
    ),
    h("p", { class: "muted small", id: capId, text: "Score: how well each model matches your priorities for this message. Higher is better; 0 means it cannot be used here." }),
  );
}

class WhatIfPreview {
  readonly el: HTMLElement;
  private list = h("ul", { class: "wi-list" });
  private headline = h("p", { class: "wi-headline", role: "status", "aria-live": "polite" });
  private profileSel = h("select", { class: "select" }, h("option", { value: "", text: thisMac() }));
  private customInput = h("input", { type: "text", class: "text-input", placeholder: "Type a message to see which model would answer it", "aria-label": "Your own sample message" });
  private profile: string | null = null;
  private seq = 0;
  private now = new Map<string, WhatIf>();
  private open = new Set<string>();
  private schedule = debounce(() => void this.run(), 180);

  constructor(private ctx: Ctx) {
    const selId = uid("profile");
    this.profileSel.id = selId;
    this.profileSel.addEventListener("change", () => {
      this.profile = this.profileSel.value || null;
      this.schedule();
    });
    this.customInput.addEventListener("input", () => this.schedule());
    const hp = help(
      "pretending to be another Mac",
      h("p", { text: "The app picks models by how much memory and speed this " + MACHINE + " has. Choose another Mac to see what the app would do there. Nothing is downloaded and nothing changes on this " + MACHINE + "." }),
    );
    this.el = h(
      "div",
      { class: "wi card-inset" },
      h(
        "div",
        { class: "wi-head" },
        h("h3", { class: "sub-title", text: "Live preview" }),
        h("span", { class: "sec-spacer" }),
        h("label", { class: "wi-profile", for: selId }, "Pretend this " + MACHINE + " is"),
        this.profileSel,
        hp.button,
      ),
      hp.panel,
      this.headline,
      this.list,
      h("div", { class: "wi-custom" }, this.customInput),
      h("p", { class: "muted small", text: "The preview includes every unsaved change on this screen (priorities, your rules and model choices)." }),
    );
    ctx.onDraft(() => this.schedule());
    ctx.dispose(
      hub.on(() => {
        this.now.clear();
        this.schedule();
      }),
    );
    ctx.dispose(() => this.schedule.cancel());
    ctx.backend
      .listProfiles()
      .then((ids) => {
        for (const id of ids) this.profileSel.append(h("option", { value: id, text: profileName(id) }));
      })
      .catch(() => undefined);
    setChildren(this.list, h("li", { class: "muted small", text: "Working out which models the app would use..." }));
    void this.run();
  }

  /** A better model that is not downloaded: say so and offer it. */
  private getIt(w: WhatIf | null): HTMLElement | null {
    const alt = w?.if_downloaded;
    const row = alt ? hub.models.find((m) => m.id === alt.model_id) : undefined;
    if (!alt || !row || row.installed) return null;
    return h("div", { class: "wi-getit" }, h("span", { class: "small", text: `${alt.name} suits these settings best, but it is not downloaded (${fmtBytes(alt.bytes)}).` }), getItButton(row));
  }

  private samples(): Sample[] {
    const text = this.customInput.value.trim();
    return text ? [...SAMPLES, { id: "custom", label: "Your message", icon: "pen", req: { text, attachments: [], history_tokens: 0 } }] : SAMPLES;
  }

  private async run(): Promise<void> {
    const saved = hub.saved;
    if (!saved) return;
    const my = ++this.seq;
    const eff: Controls = this.ctx.effective();
    const pending = JSON.stringify(exportable(eff)) !== JSON.stringify(exportable(saved));
    const samples = this.samples();
    this.el.classList.add("busy");
    const results = await Promise.all(
      samples.map(async (s) => {
        try {
          const key = `${this.profile ?? ""}|${s.req.text}`;
          let now = this.now.get(key);
          if (!now) {
            now = await this.ctx.backend.whatIf(s.req, saved, this.profile);
            this.now.set(key, now);
          }
          const next = pending ? await this.ctx.backend.whatIf(s.req, eff, this.profile) : now;
          return { s, now, next, error: null as string | null };
        } catch (e) {
          return { s, now: null, next: null, error: errText(e) };
        }
      }),
    );
    if (my !== this.seq) return;
    this.el.classList.remove("busy");
    const changed = results.filter((r) => r.now && r.next && !samePick(r.now, r.next)).length;
    const where = this.profile ? profileName(this.profile).replace(/^A /, "a ") : "this " + MACHINE;
    this.headline.textContent = !pending
      ? `These are the models the app would use on ${where} right now. Move a slider to see what would change.`
      : changed
        ? `With your changes, ${changed} of ${results.length} sample messages would use a different model on ${where}.`
        : `Your changes do not change which model answers these messages on ${where}.`;
    setChildren(
      this.list,
      results.map((r) => {
        const att = r.s.req.attachments[0];
        const diff = !!(r.now && r.next && !samePick(r.now, r.next));
        const details = r.next
          ? h(
              "details",
              { class: "wi-details", open: this.open.has(r.s.id) },
              h("summary", null, "Show details"),
              whyPanel(r.next),
            )
          : null;
        details?.addEventListener("toggle", () => (details.open ? this.open.add(r.s.id) : this.open.delete(r.s.id)));
        return h(
          "li",
          { class: `wi-row${diff ? " changed" : ""}` },
          h(
            "div",
            { class: "wi-sample" },
            h("span", { class: "wi-emoji", "aria-hidden": "true" }, glyph(r.s.icon, r.s.label, 20)),
            h(
              "div",
              { class: "wi-sample-text" },
              h("strong", { text: r.s.label }),
              h("span", { class: "wi-quote", text: `"${r.s.req.text}"` }),
              att ? h("span", { class: "muted small", text: `With ${att.name} attached (${fmtBytes(att.bytes)})` }) : null,
            ),
          ),
          r.error
            ? h("p", { class: "field-warn", text: `Could not check: ${r.error}` })
            : h(
                "div",
                { class: "wi-result" },
                pending
                  ? [
                      h("div", { class: "wi-col" }, h("span", { class: "wi-label", text: "Now" }), h("span", { class: "wi-model", text: pickName(r.now!) })),
                      h("span", { class: "wi-arrow", "aria-hidden": "true", text: "→" }),
                      h(
                        "div",
                        { class: "wi-col" },
                        h("span", { class: "wi-label", text: "With your changes" }),
                        h("span", { class: "wi-model" }, pickName(r.next!, false), diff ? h("span", { class: "badge changed", text: "Different" }) : h("span", { class: "badge", text: "Same" })),
                      ),
                    ]
                  : h("div", { class: "wi-col" }, h("span", { class: "wi-label", text: "Would use" }), h("span", { class: "wi-model", text: pickName(r.now!) })),
              ),
          this.getIt(r.next),
          details,
        );
      }),
    );
  }
}

export function prioritiesSection(ctx: Ctx): LiveSection {
  const preview = new WhatIfPreview(ctx);
  const sec: LiveSection = liveSection(
    {
      id: "priorities",
      title: "What matters to you",
      lead: "Tell the app what to favor when it picks a model for each message. The preview below shows the effect before you save.",
      explain:
        "For every message, the app scores each model that fits this " + MACHINE + ": how good it is at that kind of message, how fast it writes, how much memory it leaves free and how much power it uses. These sliders set how much each of those counts. 1 is normal, 0 means it does not count at all, 2 means it counts twice as much.",
      onReset: () => {
        ctx.draft.priorities = withSectionDefaults(ctx.draft, "priorities").priorities;
        ctx.changed(["priorities"]);
      },
    },
    () => [
      h(
        "div",
        { class: "knob-grid" },
        PRIORITY_KEYS.map((k) => {
          const knob = knobFor(`priorities.${k}`, hub.knobs)!;
          return knobControl(knob, ctx.draft.priorities[k], (v) => {
            ctx.draft.priorities[k] = Number(v ?? knob.default ?? 1);
            ctx.changed();
          }, { words: priorityWords });
        }),
      ),
      preview.el,
    ],
  );
  return sec;
}

