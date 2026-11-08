// Test bench for a brain dial: one message answered three times with the same
// random seed, at strength -s, 0 and +s, side by side. Only the dial changes.

import type { Backend, ModelRow } from "../../backend";
import type { Dial } from "../../backend/v2types";
import { h, setChildren } from "../dom";
import { renderMarkdown } from "../markdown";
import { icon } from "../icons";
import { announce } from "../toast";
import { isInstalled, layersText, modelName } from "./data";
import { details, helpButton, labelWithHelp } from "./explain";
import { type Answer, CANCELLED, type Running, askOnce, errText, randomSeed, singleRequest } from "./run";
import { DEFAULT_TEST_PROMPT, templateFor } from "./templates";
import { signed } from "./words";

interface Column {
  strength: number;
  title: string;
  hint: string;
  body: HTMLElement;
  state: HTMLElement;
}

/** Mounts the test bench; returns a cleanup function. */
export function mountTestBench(el: HTMLElement, backend: Backend, dial: Dial, models: ModelRow[]): () => void {
  let running: Running<Answer> | null = null;
  let stopped = false;
  const rec = dial.recommended_strength || 1;
  const prompt = h("textarea", { class: "bx-input", rows: "2", "aria-label": "Test message" }) as HTMLTextAreaElement;
  prompt.value = templateFor(dial.name)?.testPrompt ?? DEFAULT_TEST_PROMPT;
  const slider = h("input", { type: "range", min: "0.2", max: String(Math.max(4, Math.ceil(rec * 3))), step: "0.1", value: rec.toFixed(1), class: "bx-slider", id: `bx-tb-s-${dial.id}`, "aria-label": "Test strength" }) as HTMLInputElement;
  const sval = h("output", { class: "bx-strength-val", for: slider.id });
  const warn = h("p", { class: "bx-warn", role: "status" });
  const runBtn = h("button", { class: "btn primary", type: "button" }, "Run the test");
  const stopBtn = h("button", { class: "btn", type: "button", hidden: true }, "Stop");
  const grid = h("div", { class: "bx-bench", role: "group", "aria-label": "Answers at three strengths" });
  const seedNote = h("p", { class: "muted small" });
  const verdict = h("div", { role: "status" });
  const installed = isInstalled(models, dial.model_id);
  const name = modelName(models, dial.model_id);

  const strength = () => Number(slider.value);
  const renderStrength = () => {
    const s = strength();
    sval.textContent = signed(s);
    warn.textContent = s > rec * 2 ? `That is well above the suggested strength (${signed(rec)}): answers may ramble, repeat or break. That is normal for strong settings.` : "";
  };
  slider.addEventListener("input", renderStrength);
  renderStrength();

  const columns = (): Column[] => {
    const s = strength();
    const mk = (strengthValue: number, title: string, hint: string): Column => ({
      strength: strengthValue,
      title,
      hint,
      body: h("div", { class: "bx-answer" }),
      state: h("span", { class: "bx-col-state muted small", text: "Waiting" }),
    });
    return [mk(-s, `Less like your examples (${signed(-s)})`, "Leans toward “less like these”"), mk(0, "Dial off (0)", "The model as it is"), mk(s, `More like your examples (${signed(s)})`, "Leans toward “more like these”")];
  };

  const run = async () => {
    const text = prompt.value.trim();
    if (!text) {
      prompt.focus();
      return;
    }
    stopped = false;
    runBtn.disabled = true;
    stopBtn.hidden = false;
    slider.disabled = true;
    const seed = randomSeed();
    const cols = columns();
    const texts: string[] = [];
    setChildren(verdict);
    setChildren(
      grid,
      cols.map((c) => h("section", { class: "bx-col card", "aria-label": c.title }, h("div", { class: "bx-col-head" }, h("h4", { class: "bx-col-title", text: c.title }), c.state), h("p", { class: "muted small bx-col-hint", text: c.hint }), c.body)),
    );
    seedNote.textContent = `All three used ${name} with the random seed ${seed} and creativity 0.7; only the dial strength differed (on ${layersText(dial)}).`;
    for (const c of cols) {
      if (stopped) {
        c.state.textContent = "Skipped";
        continue;
      }
      c.state.textContent = "Writing...";
      c.body.classList.add("streaming");
      const started = performance.now();
      const r = askOnce(
        backend,
        singleRequest(text, {
          overrides: { model: dial.model_id, sampling: { seed, temperature: 0.7, thinking: "off" }, dials: [{ dial_id: dial.id, strength: c.strength }] },
        }),
        (t) => setChildren(c.body, h("p", { text: t })),
      );
      running = r;
      try {
        const a = await r.result;
        texts.push(a.reply.text.trim());
        setChildren(c.body, renderMarkdown(a.reply.text, { openLink: (u) => void backend.openExternal(u) }));
        c.state.textContent = `${((performance.now() - started) / 1000).toFixed(1)} s`;
      } catch (e) {
        const m = errText(e);
        if (m === CANCELLED) {
          c.state.textContent = "Stopped";
          stopped = true;
        } else {
          c.state.textContent = "Failed";
          setChildren(c.body, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: m })));
        }
      } finally {
        c.body.classList.remove("streaming");
        running = null;
      }
    }
    runBtn.disabled = false;
    runBtn.textContent = "Run again";
    stopBtn.hidden = true;
    slider.disabled = false;
    if (texts.length === 3 && texts.every((t) => t === texts[0])) {
      setChildren(
        verdict,
        h(
          "p",
          { class: "bx-note" },
          icon("info", 16),
          h("span", { text: "All three answers came out the same, so at this strength the dial made no visible difference to this message. Try a stronger setting, another test message, or examples that differ more clearly." }),
        ),
      );
    }
    announce(stopped ? "Test stopped." : "Test finished: three answers are ready.");
  };

  runBtn.addEventListener("click", () => void run());
  stopBtn.addEventListener("click", () => {
    stopped = true;
    running?.cancel();
  });

  setChildren(
    el,
    h(
      "div",
      { class: "bx-testbench" },
      h("p", { class: "bx-sub" }, "One message, answered three times with the same random seed. Only the dial changes, so any difference comes from the dial. ", helpButton("seed")),
      installed
        ? null
        : h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `${name} is not installed, and this dial works only with ${name}. Download it in Settings to test the dial.` })),
      h("label", { class: "bx-field" }, h("span", { class: "bx-field-label", text: "Test message" }), prompt),
      h(
        "div",
        { class: "bx-field" },
        h("div", { class: "bx-strength-row" }, labelWithHelp("Strength", "strength", "label", { for: slider.id, class: "bx-field-label bx-label" }), sval, h("span", { class: "muted small", text: `suggested ${signed(rec)}` })),
        slider,
        warn,
      ),
      h("div", { class: "bx-actions" }, runBtn, stopBtn),
      grid,
      verdict,
      details("Show details", seedNote, h("p", { class: "muted small", text: `Dial file: ${dial.file}. Built for ${name}; acts on ${layersText(dial)}.` })),
    ),
  );
  runBtn.disabled = !installed;
  return () => {
    stopped = true;
    running?.cancel();
    el.replaceChildren();
  };
}
