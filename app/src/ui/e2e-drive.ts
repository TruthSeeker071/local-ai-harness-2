// Click-through check of the real screens (LAH_E2E_DRIVE=1, scripts/live-app-check.sh).
//
// It drives the interface the way a person would: it finds buttons, fields and
// tabs in the page, types into them and clicks them. It never calls the backend
// to do the work itself; the backend is used only to save window pictures and
// the result file. Each check is recorded as pass or fail with details in
// <data_dir>/e2e-result.json, rewritten after every check so a run that stops
// half way still shows what passed.
//
// Loaded only when the check is switched on (app.ts imports it on demand), and
// the switch exists only in debug builds and builds with the e2e feature.

import type { Backend } from "../backend";

export interface DriveOptions {
  backend: Backend;
  /** Quit the app when the check is done. */
  quit: boolean;
}

interface CheckResult {
  name: string;
  ok: boolean;
  detail: string;
  seconds: number;
}

/** The model file the "add your own model" check adds (the script supplies it). */
const OWN_MODEL_NAME = "Test copy of the 2B";
/** How many layers the small test model has. */
const EXPECTED_LAYERS = 24;
/** In the real app the run uses the 2B; the browser mock (?drive=1) has its own made-up models. */
const REAL_APP = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** Polls `get` until it returns something truthy, or fails after `ms` with `what`. */
async function waitFor<T>(what: string, ms: number, get: () => T | null | undefined | false): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    let v: T | null | undefined | false = null;
    try {
      v = get();
    } catch {
      v = null;
    }
    if (v) return v;
    if (Date.now() > end) throw new Error(`waited ${Math.round(ms / 1000)} s for ${what}`);
    await sleep(250);
  }
}

function visible(el: Element): boolean {
  const e = el as HTMLElement;
  return !e.closest("[hidden]") && e.getClientRects().length > 0;
}

function label(b: Element): string {
  return `${b.getAttribute("aria-label") ?? ""} ${b.textContent ?? ""}`.replace(/\s+/g, " ").trim();
}

/** A visible button whose name or text contains `text` (or equals it with `exact`). */
function findButton(text: string, root: ParentNode = document, exact = false): HTMLButtonElement | null {
  const all = [...root.querySelectorAll<HTMLButtonElement>("button")].filter(visible);
  return (
    all.find((b) => (exact ? (b.textContent ?? "").trim() === text || b.getAttribute("aria-label") === text : label(b).includes(text))) ?? null
  );
}

async function click(text: string, root: ParentNode = document, opts: { exact?: boolean; ms?: number } = {}): Promise<HTMLButtonElement> {
  const b = await waitFor(`the "${text}" button`, opts.ms ?? 10_000, () => {
    const found = findButton(text, root, opts.exact);
    return found && !found.disabled ? found : null;
  });
  b.click();
  await sleep(300);
  return b;
}

/** Types into a field the way the browser reports typing. */
function type(el: HTMLInputElement | HTMLTextAreaElement, value: string): void {
  el.focus();
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

/** Moves a slider. */
function slide(el: HTMLInputElement, value: string): void {
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

function screen(): HTMLElement {
  const r = document.querySelector<HTMLElement>(".view-root");
  if (!r) throw new Error("no screen is open");
  return r;
}

async function go(title: string): Promise<HTMLElement> {
  const link = await waitFor(`the ${title} link in the sidebar`, 10_000, () =>
    [...document.querySelectorAll<HTMLButtonElement>("button.view-link")].find((b) => b.querySelector(".view-title")?.textContent === title),
  );
  link.click();
  await sleep(800);
  if (title === "Chat") return document.body;
  return waitFor(`the ${title} screen`, 10_000, () => document.querySelector<HTMLElement>(".view-root"));
}

function text(el: Element | null | undefined): string {
  return (el?.textContent ?? "").replace(/\s+/g, " ").trim();
}

function num(s: string): number {
  return Number(s.replace(/[^0-9.]/g, ""));
}

function short(s: string, n = 160): string {
  return s.length > n ? `${s.slice(0, n)}...` : s;
}

export async function runDrive({ backend, quit }: DriveOptions): Promise<void> {
  const checks: CheckResult[] = [];
  const started = new Date().toISOString();
  const write = async (finished: boolean) => {
    try {
      await backend.writeE2eResult({ ok: finished && checks.length > 0 && checks.every((c) => c.ok), finished, started, checks });
    } catch (e) {
      console.warn("could not write the check result", e);
    }
  };
  const shot = async (name: string) => {
    try {
      await backend.e2eSnapshot(name);
    } catch (e) {
      console.warn("snapshot failed", name, e);
    }
  };
  const check = async (name: string, run: () => Promise<string>) => {
    const t0 = Date.now();
    let ok = false;
    let detail: string;
    try {
      detail = await run();
      ok = true;
    } catch (e) {
      detail = e instanceof Error ? e.message : String(e);
      await shot(`failed-${String(checks.length + 1).padStart(2, "0")}`);
    }
    checks.push({ name, ok, detail, seconds: Math.round((Date.now() - t0) / 100) / 10 });
    console.info(`[check] ${ok ? "pass" : "FAIL"} ${name}: ${detail}`);
    await write(false);
  };
  const closeDialogs = async () => {
    const close = findButton("Close the X-ray");
    if (close) close.click();
    await sleep(300);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await sleep(300);
  };
  const drawer = () => document.querySelector<HTMLElement>(".xr-drawer");
  const tab = async (id: string) => {
    const t = await waitFor(`the X-ray tab ${id}`, 5_000, () => document.getElementById(`xr-tab-${id}`));
    t.click();
    await sleep(700);
    return waitFor("the X-ray tab panel", 5_000, () => document.getElementById("xr-tabpanel"));
  };

  // ---- 1. Chat ----
  await check("Send a message and get an answer", async () => {
    await go("Chat");
    const box = await waitFor("the message box", 10_000, () => document.querySelector<HTMLTextAreaElement>('textarea[placeholder="Message"]'));
    type(box, "In two short sentences, what is a rainbow?");
    const before = document.querySelectorAll("article.msg.assistant").length;
    await click("Send", document, { exact: true });
    const answer = await waitFor("an answer bubble", 30_000, () => {
      const all = document.querySelectorAll<HTMLElement>("article.msg.assistant");
      return all.length > before ? all[all.length - 1] : null;
    });
    await waitFor("the answer to finish", 240_000, () => {
      const send = document.querySelector<HTMLButtonElement>('button[aria-label="Send"]');
      return send && answer.querySelector(".xr-open") && text(answer.querySelector(".msg-body")).length > 0;
    });
    const body = text(answer.querySelector(".msg-body"));
    const chip = text(answer.querySelector(".model-chip"));
    if (answer.querySelector(".msg-error, [role=alert]")) throw new Error(`the answer shows an error: ${text(answer)}`);
    await shot("01-chat-answer");
    return `answer: "${short(body)}" (${chip})`;
  });

  // ---- 2. X-ray tabs ----
  await check("X-ray, How it decided: nine steps and the chosen model", async () => {
    const answers = document.querySelectorAll<HTMLElement>("article.msg.assistant");
    const last = answers[answers.length - 1];
    if (!last) throw new Error("no answer to X-ray");
    (await waitFor("the X-ray button", 5_000, () => last.querySelector<HTMLButtonElement>(".xr-open"))).click();
    await waitFor("the X-ray drawer", 10_000, () => drawer());
    const p = await tab("decided");
    const steps = await waitFor("the steps", 10_000, () => {
      const s = p.querySelectorAll(".xr-steps > li.xr-step");
      return s.length ? s : null;
    });
    const titles = [...steps].map((s) => text(s.querySelector(".xr-step-title")));
    if (steps.length !== 9) throw new Error(`expected 9 steps, saw ${steps.length}: ${titles.join(", ")}`);
    const chosen = p.querySelector(".xr-model.chosen");
    const chosenName = text(chosen?.querySelector(".xr-model-name"));
    if (!chosen || !chosenName) throw new Error("the scoreboard has no chosen model");
    if (REAL_APP && !/2B/i.test(chosenName)) throw new Error(`the chosen model is "${chosenName}", expected the 2B`);
    const rows = p.querySelectorAll(".xr-model").length;
    await shot("02-xray-decided");
    return `9 steps (${titles.join(", ")}); scoreboard of ${rows} models, chosen: ${chosenName} (${text(chosen.querySelector(".xr-model-total"))})`;
  });

  await check("X-ray, What it was told: prompt parts add up", async () => {
    const p = await tab("told");
    const parts = await waitFor("the prompt parts", 10_000, () => {
      const s = p.querySelectorAll(".xr-part");
      return s.length ? s : null;
    });
    const partSizes = [...parts].map((x) => ({ label: text(x.querySelector(".xr-part-label")), tokens: num(text(x.querySelector(".xr-part-tokens"))) }));
    const sum = partSizes.reduce((a, b) => a + b.tokens, 0);
    const gauge = text(p.querySelector(".xr-gauge-sum"));
    const m = /Used ([\d,]+) of ([\d,]+)/.exec(gauge);
    if (!m) throw new Error(`no "Used N of M" line, saw: ${short(gauge)}`);
    const used = num(m[1]!);
    const total = num(m[2]!);
    // The gauge's legend: every part of the working memory, the room left for the answer last.
    const legend = [...p.querySelectorAll(".xr-gauge ~ .xr-legend li, .xr-legend li")].map((li) => ({ label: text(li).replace(/[\d,]+$/, "").trim(), n: num(text(li.querySelector(".xr-legend-val"))) }));
    const room = legend.find((x) => /room/i.test(x.label));
    const shown = legend.filter((x) => x !== room).reduce((a, b) => a + b.n, 0);
    if (sum > used) throw new Error(`the parts add up to ${sum}, more than the ${used} used`);
    if (shown !== used) throw new Error(`the gauge's pieces add up to ${shown} but it says ${used} used (${legend.map((x) => `${x.label} ${x.n}`).join(", ")})`);
    if (room && used + room.n !== total) throw new Error(`${used} used plus ${room.n} room is not the ${total} total`);
    await shot("03-xray-told");
    return `${parts.length} parts (${partSizes.map((x) => `${x.label} ${x.tokens}`).join(", ")}) = ${sum}, plus ${used - sum} for chat layout markers = ${used} used; ${used} + ${room?.n ?? 0} room = ${total}`;
  });

  await check("X-ray, Its notes: shows what happened to thinking", async () => {
    const p = await tab("thinking");
    const t = await waitFor("the notes text", 5_000, () => text(p.querySelector(".xr-lead")) || null);
    if (/thoughts/i.test(text(p))) throw new Error("the tab claims to show thoughts");
    await shot("04-xray-notes");
    return short(t);
  });

  await check("X-ray, Word by word: words with confidences", async () => {
    const p = await tab("words");
    const words = await waitFor("the shaded words", 10_000, () => {
      const s = p.querySelectorAll(".xr-words-text .xr-w");
      return s.length ? s : null;
    });
    const sure = [...words].map((w) => /(\d+)% sure/.exec(w.getAttribute("aria-label") ?? "")).filter(Boolean).length;
    if (sure !== words.length) throw new Error(`${words.length - sure} of ${words.length} words have no confidence`);
    await shot("05-xray-words");
    return `${words.length} words, each with a confidence; ${short(text(p.querySelector(".xr-lead")), 200)}`;
  });

  await check("Pick a word, choose another, rewrite from there (both versions kept)", async () => {
    const p = await tab("words");
    const words = [...p.querySelectorAll<HTMLElement>(".xr-words-text .xr-w")];
    let picked = "";
    let alt = "";
    // A word near the start that has a real word among its alternatives.
    for (let i = 2; i < Math.min(words.length - 3, 40) && !alt; i++) {
      const w = words[i]!;
      if (!/[a-z]/i.test(w.textContent ?? "")) continue;
      w.click();
      await sleep(400);
      const radios = [...p.querySelectorAll<HTMLInputElement>(".xr-alts li.xr-alt:not(.written):not(.own) input[type=radio]")];
      const r = radios.find((x) => /^\s?[a-z]{2,}$/i.test(x.value));
      if (r) {
        picked = (w.textContent ?? "").trim();
        alt = r.value.trim();
        r.click();
      }
    }
    if (!alt) throw new Error("no word among the first 40 had another real word to choose");
    await sleep(300);
    await click("Rewrite from here", p);
    const bar = await waitFor("the versions bar with two versions", 240_000, () => {
      const b = drawer()?.querySelector<HTMLElement>(".xr-versions-bar");
      return b && !b.hidden && b.querySelectorAll(".xr-seg-btn").length >= 2 ? b : null;
    });
    const cols = await waitFor("the side-by-side texts", 240_000, () => {
      const c = [...(drawer()?.querySelectorAll(".xr-compare-col .xr-compare-text") ?? [])].map(text);
      const writing = [...(drawer()?.querySelectorAll(".xr-seg-btn") ?? [])].some((b) => /writing/i.test(b.textContent ?? ""));
      return c.length >= 2 && c.every((x) => x.length > 0) && !writing ? c : null;
    });
    if (cols[0] === cols[1]) throw new Error("the rewrite is the same as the original");
    const versions = [...bar.querySelectorAll(".xr-seg-btn")].map(text);
    await shot("06-xray-rewrite");
    return `"${picked}" changed to "${alt}"; versions kept: ${versions.join(", ")}; original: "${short(cols[0]!, 90)}"; rewrite: "${short(cols[1]!, 90)}"`;
  });

  await check("Brain scan from the X-ray: 24 layers with a guess for each", async () => {
    const p = await tab("brain");
    await click("Run the brain scan", p);
    const ladder = await waitFor("the layer-by-layer guesses", 300_000, () => {
      const l = p.querySelector(".bx-ladder");
      return l && l.children.length > 0 ? l : null;
    });
    const scanText = text(p.querySelector(".bx-scan"));
    const m = /(\d+) layers/.exec(scanText);
    const layers = m ? Number(m[1]) : NaN;
    const rows = ladder.children.length;
    const guessed = [...ladder.querySelectorAll(".bx-ladder-word")].filter((w) => text(w).length > 0).length;
    await shot("07-xray-brain-scan");
    if (REAL_APP && layers !== EXPECTED_LAYERS) throw new Error(`the scan says ${layers} layers, expected ${EXPECTED_LAYERS}`);
    if (rows !== layers || guessed !== layers) throw new Error(`${rows} ladder rows and ${guessed} guesses for ${layers} layers`);
    return `${layers} layers, a guess at each; ${short(text(p.querySelector(".bx-headline")), 200)}`;
  });
  await closeDialogs();

  // ---- 3. Brain dial ----
  await check("Build a brain dial from Cheerful vs Gloomy and run its test bench", async () => {
    const r = await go("Brain dials");
    await click("New brain dial", r);
    await click("Cheerful vs Gloomy", r);
    const name = await waitFor("the dial name field", 5_000, () => [...r.querySelectorAll<HTMLInputElement>('input[type="text"]')].find(visible));
    type(name, "Cheerful check");
    await click("Next", r);
    await click("Next", r);
    const model = short(text(r.querySelector('input[type="radio"]:checked')?.closest("label")), 40);
    await click("Next", r);
    await click("Build the dial", r);
    await waitFor("the dial to be built", 900_000, () => findButton("Run the test", r));
    await shot("08-dial-built");
    await click("Run the test", r, { ms: 10_000 });
    const answers = await waitFor("three test answers", 600_000, () => {
      const a = [...r.querySelectorAll(".bx-bench .bx-answer")].map(text);
      return a.length === 3 && a.every((x) => x.length > 0) && findButton("Run again", r) ? a : null;
    });
    await shot("09-dial-test-bench");
    if (new Set(answers).size !== 3) throw new Error(`the three answers are not all different: ${answers.map((a) => `"${short(a, 80)}"`).join(" | ")}`);
    return `built for ${model || "the selected model"}; less: "${short(answers[0]!, 90)}" | off: "${short(answers[1]!, 90)}" | more: "${short(answers[2]!, 90)}"`;
  });

  // ---- 4. Compare ----
  await check("Compare two setups", async () => {
    const r = await go("Compare");
    await click("Run A, then B", r);
    const answers = await waitFor("answers A and B", 600_000, () => {
      const a = [...r.querySelectorAll(".cx-answer")].map(text);
      const run = findButton("Run again", r);
      return a.length === 2 && a.every((x) => x.length > 0) && run && !run.disabled ? a : null;
    });
    const differ = [...r.querySelectorAll(".cx-differ-list li")].map(text);
    await shot("10-compare");
    if (differ.length === 0) throw new Error("no \"What differed\" list");
    return `A: "${short(answers[0]!, 80)}" | B: "${short(answers[1]!, 80)}" | differed: ${short(differ.join("; "), 200)}`;
  });

  // ---- 5. Controls, History ----
  const speedSlider = (r: HTMLElement): HTMLInputElement | undefined =>
    [...r.querySelectorAll<HTMLLabelElement>("label.knob-label")]
      .filter((l) => (l.firstChild?.textContent ?? "").trim() === "Speed" && l.htmlFor)
      .map((l) => document.getElementById(l.htmlFor))
      .find((x): x is HTMLInputElement => x instanceof HTMLInputElement && x.type === "range");
  await check("Change a priority, see the preview, save, find it in History and undo it", async () => {
    let r = await go("Controls");
    const slider = await waitFor("the Speed slider", 30_000, () => speedSlider(r));
    const was = slider.value;
    const to = was === "2" ? "0" : "2";
    slide(slider, to);
    await waitFor("the preview to show the change", 15_000, () => /with your changes/i.test(r.textContent ?? ""));
    await shot("11-controls-preview");
    await click("Save", document, { exact: true });
    await waitFor("the save to finish", 15_000, () => !findButton("Save", document, true));
    r = await go("History");
    const undo = await waitFor("the change in History", 10_000, () =>
      [...r.querySelectorAll<HTMLButtonElement>("button")].find((b) => /^Undo: Set Speed/.test(b.getAttribute("aria-label") ?? "")),
    );
    const entry = (undo.getAttribute("aria-label") ?? "").replace(/^Undo: /, "");
    undo.click();
    await waitFor("the undo to show", 15_000, () => /Undid: Set Speed/.test(r.textContent ?? ""));
    await shot("12-history-undo");
    r = await go("Controls");
    const after = await waitFor("the Speed slider", 30_000, () => speedSlider(r));
    if (after.value !== was) throw new Error(`after undo Speed is ${after.value}, expected ${was}`);
    return `Speed ${was} -> ${to}, preview showed it, saved as "${entry}", undone, Speed is ${after.value} again`;
  });

  // ---- 6. Assistant with a memory note ----
  await check("Create an assistant with a memory note and try it", async () => {
    const r = await go("Assistants");
    const note = await waitFor("the new memory note field", 10_000, () => r.querySelector<HTMLInputElement>('input[aria-label="New memory note"]'));
    type(note, "My cat is called Pepper.");
    await click("Add note", r);
    await waitFor("the note in the list", 10_000, () =>
      [...r.querySelectorAll<HTMLInputElement>('input[aria-label^="Memory note"]')].some((i) => i.value.includes("Pepper")),
    );
    await click("Start blank", r);
    const name = await waitFor("the assistant name field", 10_000, () =>
      [...r.querySelectorAll<HTMLInputElement>('input[type="text"]')].find((i) => visible(i) && i.value === "New assistant"),
    );
    type(name, "Cat helper");
    const instructions = await waitFor("the instructions box", 5_000, () =>
      [...r.querySelectorAll<HTMLTextAreaElement>("textarea")].find((t) => visible(t) && !t.classList.contains("try-input")),
    );
    type(instructions, "Answer in one short sentence.");
    const memLabel = [...r.querySelectorAll("label")].find((l) => (l.textContent ?? "").includes("Use my memory notes"));
    const mem = memLabel?.querySelector<HTMLInputElement>('input[type="checkbox"]') ?? (memLabel?.htmlFor ? document.getElementById(memLabel.htmlFor) as HTMLInputElement | null : null);
    if (!mem) throw new Error("no \"Use my memory notes\" switch");
    if (!mem.checked) mem.click();
    await sleep(300);
    await click("Save", document, { exact: true });
    await waitFor("the assistant to be saved", 15_000, () => !findButton("Save", document, true));
    const tryBox = await waitFor("the Try it box", 10_000, () => r.querySelector<HTMLElement>(".try"));
    const input = await waitFor("the test message box", 5_000, () => tryBox.querySelector<HTMLTextAreaElement>(".try-input"));
    type(input, "What is my cat called?");
    await click("Send", tryBox, { exact: true });
    const answer = await waitFor("the test answer", 240_000, () => {
      const a = tryBox.querySelector<HTMLElement>(".try-answer");
      const send = findButton("Send", tryBox, true);
      return a && !a.hidden && text(a) && send && !send.disabled ? text(a) : null;
    });
    await shot("13-assistant-try");
    if (REAL_APP && !/pepper/i.test(answer)) throw new Error(`the answer does not use the memory note: "${short(answer)}"`);
    return `"Cat helper" saved with the note; it answered: "${short(answer)}"`;
  });

  // ---- 7. Your own model ----
  await check("Add the 2B file as your own model, test it, remove it", async () => {
    let r = await go("Controls");
    await click("Add your own model", r);
    const dlg = await waitFor("the add dialog", 10_000, () =>
      [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].find((d) => visible(d) && (d.textContent ?? "").includes("Add your own model")),
    );
    await click("Choose a file", dlg);
    const add = await waitFor("the file's preview", 60_000, () => findButton("Add", dlg, true));
    const facts = short(text(dlg.querySelector(".am-facts")), 240);
    const nameIn = dlg.querySelector<HTMLInputElement>('input[type="text"], input:not([type])');
    if (nameIn) type(nameIn, OWN_MODEL_NAME);
    if (add.disabled) throw new Error(`the Add button is off: ${short(text(dlg), 300)}`);
    add.click();
    const done = await waitFor("the model to be added", 60_000, () => {
      const err = [...dlg.querySelectorAll(".msg-error")].find(visible);
      return dlg.querySelector(".am-done") ?? err;
    });
    if (!done.classList.contains("am-done")) throw new Error(`adding failed: ${text(done)}`);
    await click("Test it", dlg);
    const out = await waitFor("the test result", 300_000, () => {
      const o = dlg.querySelector(".mm-test-out.ok, .mm-test-out.bad");
      return o ? o : null;
    });
    await shot("14-own-model-tested");
    const tested = text(out);
    if (!out.classList.contains("ok")) throw new Error(`the test failed: ${tested}`);
    await click("Done", dlg, { exact: true });
    await sleep(800);
    r = screen();
    const manage = await waitFor("the Manage panel of the added model", 10_000, () =>
      [...r.querySelectorAll<HTMLDetailsElement>("details")].find((d) => (d.querySelector("summary")?.textContent ?? "").includes("Manage this model") && (d.parentElement?.textContent ?? "").includes(OWN_MODEL_NAME)),
    );
    manage.open = true;
    await sleep(400);
    await click("Remove from my models", manage);
    const confirm = await waitFor("the Remove confirmation", 5_000, () => findButton("Remove", manage, true));
    const said = text(confirm.parentElement?.parentElement);
    confirm.click();
    await waitFor("the model to leave the list", 15_000, () => !(screen().textContent ?? "").includes(OWN_MODEL_NAME));
    await shot("15-own-model-removed");
    return `preview: ${facts}; ${tested}; removed (the app said: "${short(said, 140)}")`;
  });

  // ---- 8. A model that is not downloaded ----
  await check("A model that is not downloaded shows a Download button", async () => {
    const r = await go("Controls");
    const downloads = await waitFor("a Download button", 10_000, () => {
      const b = [...r.querySelectorAll<HTMLButtonElement>("button")].filter((x) => visible(x) && /^Download /.test(label(x)));
      return b.length ? b : null;
    });
    downloads[0]!.scrollIntoView({ block: "center" });
    await shot("16-download-button");
    return `${downloads.length} not-downloaded models offer a download (not clicked): ${short(downloads.map(label).join("; "), 240)}`;
  });

  await write(true);
  if (quit) setTimeout(() => void backend.quitApp(), 3000);
}
