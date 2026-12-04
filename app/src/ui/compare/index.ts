// Compare screen: the same message with two setups (model, assistant,
// creativity, brain dials), answered one after the other (two models at once
// may not fit in memory), side by side, with a plain "what differed" list.
// Owned by the Brain UI engineer.

import "../../styles/brain.css";
import type { Backend, ModelRow } from "../../backend";
import type { Assistant, Dial, DialSetting, Overrides } from "../../backend/v2types";
import { PLAIN_ASSISTANT } from "../../backend/v2types";
import { chatModels, getControls, modelName } from "../brain/data";
import { closeExplainer, details, helpButton, labelWithHelp } from "../brain/explain";
import { type Answer, CANCELLED, type Running, askOnce, averageConfidence, errText, randomSeed, singleRequest } from "../brain/run";
import { pct, signed } from "../brain/words";
import { h, newId, setChildren } from "../dom";
import type { AssistantMessage } from "../state";
import { openXray } from "../xray/drawer";
import { compactTrace, replyWithoutTrace } from "../xray/model";
import { icon } from "../icons";
import { renderMarkdown } from "../markdown";
import { announce, toast } from "../toast";
import type { View } from "../views/registry";

type Side = "a" | "b";

interface Setup {
  /** "" = automatic. */
  model: string;
  /** "" = the default assistant. */
  assistant: string;
  /** null = the model's default. */
  temperature: number | null;
  dials: DialSetting[];
}

interface Outcome {
  setup: Setup;
  /** The model the setup asked for after dials (null = automatic). */
  model: string | null;
  answer: Answer | null;
  error: string | null;
}

/** Kept while the app runs, so coming back shows the same setups. */
const saved: { a: Setup; b: Setup; message: string; sameSeed: boolean; seeded: boolean } = {
  a: { model: "", assistant: "", temperature: null, dials: [] },
  b: { model: "", assistant: "", temperature: 1.1, dials: [] },
  message: "Write a two-sentence welcome message for a new neighbor.",
  sameSeed: true,
  seeded: false,
};

function creativityWord(t: number): string {
  if (t <= 0.3) return "steady";
  if (t <= 0.8) return "balanced";
  if (t <= 1.2) return "lively";
  return "wild";
}

function clone(s: Setup): Setup {
  return { ...s, dials: s.dials.map((d) => ({ ...d })) };
}

/** The model a setup will use: its own choice, or its brain dials' model, or automatic (null). */
function modelFor(s: Setup, dials: Dial[]): string | null {
  if (s.model) return s.model;
  const first = s.dials[0];
  return first ? (dials.find((d) => d.id === first.dial_id)?.model_id ?? null) : null;
}

function overridesFor(s: Setup, dials: Dial[], seed: number | null): Overrides | null {
  const o: Overrides = {};
  const model = modelFor(s, dials);
  if (model) o.model = model;
  if (s.temperature !== null || seed !== null) o.sampling = { thinking: "auto", temperature: s.temperature, seed };
  if (s.dials.length) o.dials = s.dials.map((d) => ({ ...d }));
  return Object.keys(o).length ? o : null;
}

function mountCompare(el: HTMLElement, backend: Backend): () => void {
  let destroyed = false;
  let running: Running<Answer> | null = null;
  let stopped = false;
  let models: ModelRow[] = [];
  let assistants: Assistant[] = [];
  let dials: Dial[] = [];

  const root = h("div", { class: "bx-screen cx" });
  setChildren(el, root);
  setChildren(root, h("p", { class: "bx-loading" }, h("span", { class: "spinner" }), " Loading..."));

  const assistantName = (id: string) =>
    id === PLAIN_ASSISTANT ? "Plain (no assistant)" : id ? (assistants.find((a) => a.id === id)?.name ?? "an assistant that no longer exists") : "your default assistant";
  const dialName = (id: string) => dials.find((d) => d.id === id)?.name ?? "a deleted dial";

  const describe = (s: Setup): string => {
    const model = modelFor(s, dials);
    const parts = [model ? modelName(models, model) : "the model the app picks", assistantName(s.assistant), s.temperature === null ? "the model's default creativity" : `creativity ${s.temperature.toFixed(1)} (${creativityWord(s.temperature)})`];
    if (s.dials.length) parts.push(s.dials.map((d) => `“${dialName(d.dial_id)}” at ${signed(d.strength)}`).join(" and "));
    return `Uses ${parts.join(", ")}.`;
  };

  // ---- Setup columns --------------------------------------------------------------

  const setupColumn = (side: Side): HTMLElement => {
    const s = saved[side];
    const P = `cx-${side}`;
    const label = side.toUpperCase();
    const summary = h("p", { class: "cx-summary muted small", "aria-live": "polite" });
    const refreshSummary = () => (summary.textContent = describe(s));

    const model = h("select", { class: "bx-select", id: `${P}-model` }, h("option", { value: "", text: "Automatic (the app picks)" }), chatModels(models).map((m) => h("option", { value: m.id, text: m.name }))) as HTMLSelectElement;
    if (s.model && !chatModels(models).some((m) => m.id === s.model)) s.model = "";
    model.value = s.model;

    const assistant = h("select", { class: "bx-select", id: `${P}-asst` }, h("option", { value: "", text: "Your default assistant" }), h("option", { value: PLAIN_ASSISTANT, text: "Plain (no assistant)" }), assistants.map((a) => h("option", { value: a.id, text: a.name }))) as HTMLSelectElement;
    if (s.assistant && !assistants.some((a) => a.id === s.assistant)) s.assistant = "";
    assistant.value = s.assistant;

    const useDefault = h("input", { type: "checkbox", id: `${P}-tdef`, checked: s.temperature === null }) as HTMLInputElement;
    const temp = h("input", { type: "range", min: "0", max: "1.5", step: "0.1", value: String(s.temperature ?? 0.7), class: "bx-slider", id: `${P}-temp`, "aria-label": `Creativity for setup ${label}` }) as HTMLInputElement;
    const tval = h("output", { class: "bx-strength-val cx-temp-val", for: `${P}-temp` });
    const renderTemp = () => {
      temp.disabled = useDefault.checked;
      const v = Number(temp.value);
      tval.textContent = useDefault.checked ? "default" : `${v.toFixed(1)} (${creativityWord(v)})`;
      temp.setAttribute("aria-valuetext", tval.textContent);
    };
    useDefault.addEventListener("change", () => {
      s.temperature = useDefault.checked ? null : Number(temp.value);
      renderTemp();
      refreshSummary();
    });
    temp.addEventListener("input", () => {
      s.temperature = Number(temp.value);
      renderTemp();
      refreshSummary();
    });
    renderTemp();

    const dialBox = h("div", { class: "cx-dials" });
    const renderDials = () => {
      const target = s.model;
      const usable = dials.filter((d) => !target || d.model_id === target);
      s.dials = s.dials.filter((x) => usable.some((d) => d.id === x.dial_id));
      const lockedModel = s.dials.length ? dials.find((d) => d.id === s.dials[0]!.dial_id)?.model_id : undefined;
      if (usable.length === 0) {
        setChildren(dialBox, h("p", { class: "muted small", text: dials.length ? `No brain dials are built for ${modelName(models, target)}.` : "You have no brain dials yet. Make one on the Brain dials screen." }));
        return;
      }
      const rows = usable.map((d) => {
        const on = s.dials.find((x) => x.dial_id === d.id);
        const other = !!lockedModel && lockedModel !== d.model_id;
        const id = `${P}-dial-${d.id}`;
        const box = h("input", { type: "checkbox", id, checked: !!on, disabled: other, "aria-label": `${d.name} in setup ${label}` }) as HTMLInputElement;
        const slider = h("input", { type: "range", min: "-4", max: "4", step: "0.1", value: String(on?.strength ?? d.recommended_strength), class: "bx-slider", "aria-label": `Strength of ${d.name} in setup ${label}`, hidden: !on }) as HTMLInputElement;
        const val = h("output", { class: "bx-strength-val", hidden: !on, text: signed(Number(slider.value)) });
        box.addEventListener("change", () => {
          s.dials = s.dials.filter((x) => x.dial_id !== d.id);
          if (box.checked) s.dials.push({ dial_id: d.id, strength: Number(slider.value) });
          renderDials();
          refreshSummary();
          dialBox.querySelector<HTMLInputElement>(`#${CSS.escape(id)}`)?.focus();
        });
        slider.addEventListener("input", () => {
          const v = Math.round(Number(slider.value) * 10) / 10;
          val.textContent = signed(v);
          const x = s.dials.find((y) => y.dial_id === d.id);
          if (x) x.strength = v;
          refreshSummary();
        });
        return h(
          "li",
          { class: "bx-cd-row" },
          h("label", { class: "bx-cd-label", for: id }, box, h("span", { class: "bx-cd-name", text: d.name })),
          h("div", { class: "bx-cd-strength" }, slider, val),
          h("p", { class: "bx-cd-note small", text: other ? `Built for ${modelName(models, d.model_id)}: one setup uses one model.` : `For ${modelName(models, d.model_id)}. Suggested ${signed(d.recommended_strength)}.` }),
        );
      });
      setChildren(
        dialBox,
        h("ul", { class: "bx-cd-list" }, rows),
        !target && lockedModel ? h("p", { class: "bx-cd-note small", text: `A brain dial works only for its own model, so this setup will use ${modelName(models, lockedModel)}.` }) : null,
      );
    };
    model.addEventListener("change", () => {
      s.model = model.value;
      renderDials();
      refreshSummary();
    });
    assistant.addEventListener("change", () => {
      s.assistant = assistant.value;
      refreshSummary();
    });
    renderDials();
    refreshSummary();

    return h(
      "section",
      { class: `cx-setup card cx-${side}`, "aria-labelledby": `${P}-t` },
      h("h3", { class: "cx-setup-title", id: `${P}-t` }, h("span", { class: "cx-badge", "aria-hidden": "true", text: label }), `Setup ${label}`),
      h("label", { class: "bx-field", for: `${P}-model` }, h("span", { class: "bx-field-label", text: "Model" }), model),
      h("label", { class: "bx-field", for: `${P}-asst` }, h("span", { class: "bx-field-label", text: "Assistant" }), assistant),
      h(
        "div",
        { class: "bx-field" },
        h("div", { class: "bx-strength-row" }, labelWithHelp("Creativity (temperature)", "creativity", "label", { for: `${P}-temp`, class: "bx-field-label bx-label" }), tval),
        temp,
        h("label", { class: "cx-check small", for: `${P}-tdef` }, useDefault, " Use the model's default"),
      ),
      h("div", { class: "bx-field" }, h("span", { class: "bx-field-label bx-label" }, h("span", { text: "Brain dials" }), helpButton("dial")), dialBox),
      summary,
    );
  };

  // ---- Results ------------------------------------------------------------------------

  /** Opens the X-ray drawer for a Compare answer (rewriting from a word stays a chat feature). */
  const xrayAnswer = (question: string, a: Answer, from: HTMLElement) => {
    const trace = compactTrace(a.trace!);
    const msg: AssistantMessage = {
      id: newId(),
      role: "assistant",
      replyTo: "",
      text: a.reply.text,
      reasoning: trace.thinking ?? "",
      status: "done",
      reply: replyWithoutTrace(a.reply),
      trace,
      tokens: trace.tokens?.tokens,
      time: Date.now(),
    };
    openXray(
      msg,
      {
        backend,
        modelName: (id) => modelName(models, id),
        question: () => question,
        isBusy: () => false,
        rewrite: () => toast("Rewriting from a word works on answers in the chat. Send this message there to try it."),
        showVersion: () => {},
      },
      { tab: "decided", returnFocus: from },
    );
  };

  const resultCard = (side: Side) => {
    const body = h("div", { class: "bx-answer cx-answer" });
    const state = h("span", { class: "bx-col-state muted small", text: "Waiting" });
    const who = h("span", { class: "cx-who muted small" });
    const foot = h("div", { class: "cx-foot" });
    const card = h("section", { class: `cx-result card cx-${side}`, "aria-label": `Answer ${side.toUpperCase()}` }, h("div", { class: "bx-col-head" }, h("h3", { class: "cx-setup-title" }, h("span", { class: "cx-badge", "aria-hidden": "true", text: side.toUpperCase() }), `Answer ${side.toUpperCase()}`), state), who, body, foot);
    return { card, body, state, who, foot };
  };

  const differences = (a: Outcome, b: Outcome): { differ: HTMLElement[]; same: string[]; missing: string[] } => {
    const differ: HTMLElement[] = [];
    const same: string[] = [];
    const missing: string[] = [];
    const row = (name: string, text: string, help?: Parameters<typeof helpButton>[0]) => h("li", null, h("strong", { text: `${name}: ` }), text, help ? [" ", helpButton(help)] : null);
    const ra = a.answer?.reply;
    const rb = b.answer?.reply;
    const ta = a.answer?.trace ?? null;
    const tb = b.answer?.trace ?? null;
    if (ra && rb) {
      if (ra.model_id !== rb.model_id) differ.push(row("Model", `A used ${ra.model_name}, B used ${rb.model_name}.`));
      else same.push(`model (${ra.model_name})`);
    }
    if (a.setup.assistant !== b.setup.assistant) differ.push(row("Assistant", `A answered as ${assistantName(a.setup.assistant)}, B as ${assistantName(b.setup.assistant)}.`));
    else same.push("assistant");
    if (a.setup.temperature !== b.setup.temperature) {
      const t = (s: Setup) => (s.temperature === null ? "the model's default" : s.temperature.toFixed(1));
      differ.push(row("Creativity", `A used ${t(a.setup)}, B used ${t(b.setup)}.`, "creativity"));
    } else same.push("creativity");
    const dialText = (s: Setup) => (s.dials.length ? s.dials.map((d) => `“${dialName(d.dial_id)}” at ${signed(d.strength)}`).join(" and ") : "none");
    if (dialText(a.setup) !== dialText(b.setup)) differ.push(row("Brain dials", `A: ${dialText(a.setup)}. B: ${dialText(b.setup)}.`, "dial"));
    else same.push("brain dials");
    const pa = ta ? ta.engine.prompt_tokens || ta.prompt.used_tokens : null;
    const pb = tb ? tb.engine.prompt_tokens || tb.prompt.used_tokens : null;
    if (pa && pb) {
      if (Math.abs(pa - pb) / Math.max(pa, pb) > 0.05) differ.push(row("Prompt size", `A read ${pa.toLocaleString()} word pieces before answering, B read ${pb.toLocaleString()}. Assistant instructions, memory notes and examples add text.`, "promptSize"));
      else same.push("prompt size");
    } else missing.push("prompt size");
    if (ra?.decode_tps && rb?.decode_tps) {
      const fa = ra.decode_tps;
      const fb = rb.decode_tps;
      const ratio = Math.max(fa, fb) / Math.min(fa, fb);
      if (ratio > 1.15) differ.push(row("Speed", `A wrote about ${Math.round(fa)} word pieces a second, B about ${Math.round(fb)} (${fa > fb ? "A" : "B"} was ${ratio.toFixed(1)} times as fast).`, "speed"));
      // Close enough to call the same, but say the numbers when they show as different.
      else same.push(Math.round(fa) === Math.round(fb) ? `speed (about ${Math.round(fa)} word pieces a second)` : `speed (about ${Math.round(fa)} and ${Math.round(fb)} word pieces a second, a small difference)`);
    }
    const ca = averageConfidence(ta);
    const cb = averageConfidence(tb);
    if (ca !== null && cb !== null) {
      if (Math.abs(ca - cb) >= 0.03) differ.push(row("Confidence on average", `A ${pct(ca)}, B ${pct(cb)}. Higher means the model found its own words more likely; it does not mean more correct.`, "confidence"));
      else same.push(`confidence (about ${pct(ca)})`);
    } else missing.push("confidence");
    if (ra && rb) {
      const la = ra.completion_tokens;
      const lb = rb.completion_tokens;
      if (Math.abs(la - lb) / Math.max(1, la, lb) > 0.2) differ.push(row("Length", `A wrote ${la} word pieces, B wrote ${lb}.`));
      else same.push(la === lb ? `length (${la} word pieces)` : `length (${la} and ${lb} word pieces, a small difference)`);
    }
    return { differ, same, missing };
  };

  // ---- Page ------------------------------------------------------------------------------

  const render = () => {
    const columns = h("div", { class: "cx-setups" }, setupColumn("a"), setupColumn("b"));
    const rerenderColumns = () => setChildren(columns, setupColumn("a"), setupColumn("b"));
    const copyBtn = h("button", { class: "btn small", type: "button" }, "Copy A to B");
    copyBtn.addEventListener("click", () => {
      saved.b = clone(saved.a);
      rerenderColumns();
      announce("Setup B is now the same as setup A.");
    });
    const swapBtn = h("button", { class: "btn small", type: "button" }, "Swap A and B");
    swapBtn.addEventListener("click", () => {
      [saved.a, saved.b] = [saved.b, saved.a];
      rerenderColumns();
      announce("Swapped the setups.");
    });
    const message = h("textarea", { class: "bx-input", id: "cx-msg", rows: "3" }) as HTMLTextAreaElement;
    message.value = saved.message;
    message.addEventListener("input", () => (saved.message = message.value));
    const seed = h("input", { type: "checkbox", id: "cx-seed", checked: saved.sameSeed }) as HTMLInputElement;
    seed.addEventListener("change", () => (saved.sameSeed = seed.checked));
    const runBtn = h("button", { class: "btn primary", type: "button" }, "Run A, then B");
    const stopBtn = h("button", { class: "btn", type: "button", hidden: true }, "Stop");
    const results = h("div", { class: "cx-results-wrap" });

    const run = async () => {
      const text = message.value.trim();
      if (!text) {
        message.focus();
        return;
      }
      closeExplainer();
      stopped = false;
      runBtn.disabled = true;
      stopBtn.hidden = false;
      const seedValue = saved.sameSeed ? randomSeed() : null;
      const cards = { a: resultCard("a"), b: resultCard("b") };
      const outcomes: Partial<Record<Side, Outcome>> = {};
      const differ = h("section", { class: "cx-differ card", "aria-labelledby": "cx-differ-t" });
      setChildren(
        results,
        h("p", { class: "muted small cx-run-note", text: `${seedValue !== null ? `Both use the random seed ${seedValue}. ` : ""}A runs first, then B: one at a time, so both fit in memory.` }),
        h("div", { class: "cx-results" }, cards.a.card, cards.b.card),
        differ,
      );
      // The answers appear below the setups: bring them into view.
      results.scrollIntoView({ block: "start", behavior: "smooth" });
      for (const side of ["a", "b"] as Side[]) {
        const setup = clone(saved[side]);
        const c = cards[side];
        const model = modelFor(setup, dials);
        c.who.textContent = describe(setup);
        if (stopped) {
          c.state.textContent = "Skipped";
          outcomes[side] = { setup, model, answer: null, error: CANCELLED };
          continue;
        }
        c.state.textContent = "Writing...";
        c.body.classList.add("streaming");
        const r = askOnce(backend, singleRequest(text, { assistant_id: setup.assistant || null, overrides: overridesFor(setup, dials, seedValue) }), (t) => setChildren(c.body, h("p", { text: t })));
        running = r;
        try {
          const a = await r.result;
          if (destroyed) return;
          setChildren(c.body, renderMarkdown(a.reply.text, { openLink: (u) => void backend.openExternal(u) }));
          c.state.textContent = `${a.reply.secs.toFixed(1)} s`;
          const tps = a.reply.decode_tps ? `${Math.round(a.reply.decode_tps)} word pieces a second` : null;
          const asked = model && model !== a.reply.model_id ? modelName(models, model) : null;
          setChildren(
            c.foot,
            asked ? h("p", { class: "bx-warn", text: `This setup asked for ${asked}, but ${a.reply.model_name} answered${setup.dials.length ? ", so its brain dials did not apply" : ""}.` }) : null,
            h("p", { class: "muted small", text: [a.reply.model_name, tps, `${a.reply.completion_tokens} word pieces`].filter(Boolean).join(", ") }),
            a.trace ? h("button", { class: "btn small", type: "button", onclick: (ev: Event) => xrayAnswer(text, a, ev.currentTarget as HTMLElement) }, "X-ray this answer") : null,
          );
          outcomes[side] = { setup, model, answer: a, error: null };
        } catch (e) {
          if (destroyed) return;
          const m = errText(e);
          if (m === CANCELLED) {
            stopped = true;
            c.state.textContent = "Stopped";
          } else {
            c.state.textContent = "Failed";
            setChildren(c.body, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: m })));
          }
          outcomes[side] = { setup, model, answer: null, error: m };
        } finally {
          c.body.classList.remove("streaming");
          running = null;
        }
      }
      if (destroyed) return;
      runBtn.disabled = false;
      runBtn.textContent = "Run again";
      stopBtn.hidden = true;
      const a = outcomes.a!;
      const b = outcomes.b!;
      if (a.answer && b.answer) {
        const d = differences(a, b);
        setChildren(
          differ,
          h("h3", { class: "bx-h", id: "cx-differ-t", text: "What differed" }),
          d.differ.length ? h("ul", { class: "bx-list cx-differ-list" }, d.differ) : h("p", { text: "Nothing measurable: the two setups behaved the same way." }),
          d.same.length ? h("p", { class: "muted small", text: `The same for both: ${d.same.join(", ")}.` }) : null,
          d.missing.length ? h("p", { class: "muted small", text: `Not reported for these answers: ${d.missing.join(", ")}.` }) : null,
        );
        announce(`Both answers are ready. ${d.differ.length} difference${d.differ.length === 1 ? "" : "s"} found.`);
      } else {
        setChildren(differ, h("h3", { class: "bx-h", id: "cx-differ-t", text: "What differed" }), h("p", { class: "muted", text: stopped ? "Stopped before both answers were ready." : "One of the answers failed, so there is nothing to compare yet." }));
        announce(stopped ? "Comparison stopped." : "Comparison finished with an error.");
      }
    };
    runBtn.addEventListener("click", () => void run());
    stopBtn.addEventListener("click", () => {
      stopped = true;
      running?.cancel();
    });

    setChildren(
      root,
      h("header", { class: "bx-screen-head" }, h("h1", { class: "bx-title", text: "Compare" }), h("p", { class: "bx-lead", text: "Send the same message with two different setups and see the answers side by side, with a short list of what differed." })),
      h("div", { class: "cx-setup-tools" }, copyBtn, swapBtn),
      columns,
      h(
        "section",
        { class: "cx-message card", "aria-label": "Message" },
        h("label", { class: "bx-field", for: "cx-msg" }, h("span", { class: "bx-field-label", text: "Message for both" }), message),
        h("label", { class: "cx-check", for: "cx-seed" }, seed, " Use the same random seed for both ", helpButton("seed")),
        h("div", { class: "bx-actions" }, runBtn, stopBtn),
        details("Show details", h("p", { class: "muted small", text: "Each answer is a fresh one-message chat with no tools. Setups that name a model, a creativity or a brain dial send them as settings for that message only; nothing is saved." })),
      ),
      results,
    );
  };

  void Promise.all([backend.listModels(), getControls(backend).catch(() => null)]).then(
    ([m, controls]) => {
      if (destroyed) return;
      models = m;
      assistants = controls?.assistants ?? [];
      dials = controls?.dials ?? [];
      if (!saved.seeded) {
        // First visit: compare the smallest and the largest installed model.
        saved.seeded = true;
        const list = chatModels(models);
        if (list.length >= 2) {
          saved.a.model = list[0]!.id;
          saved.b.model = list[list.length - 1]!.id;
          saved.b.temperature = null;
        }
      }
      render();
    },
    (e: unknown) => {
      if (!destroyed) setChildren(root, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `Could not load the models: ${errText(e)}` })));
    },
  );

  return () => {
    destroyed = true;
    stopped = true;
    running?.cancel();
    closeExplainer();
    el.replaceChildren();
  };
}

export const compareView: View = {
  id: "compare",
  title: "Compare",
  blurb: "The same message with two setups, side by side.",
  mount: mountCompare,
};
