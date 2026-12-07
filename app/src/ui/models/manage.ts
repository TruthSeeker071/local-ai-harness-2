// What a person can do with a model they added: test it, rename it, set its quality
// estimates, and remove it. Shown inside the model lists as a "Manage" panel.

import type { Backend, CustomModel, Quality } from "../../backend";
import { h, setChildren } from "../dom";
import { fmtBytes, fmtTps } from "../format";
import { icon } from "../icons";
import { toast } from "../toast";
import { modelsManager } from "./manager";
import { QUALITY_FIELDS, precisionWords, sourceWords } from "./words";
import "../../styles/models.css";
import { MACHINE } from "../machine";

let seq = 0;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}

/** The "Test it" button and its plain result. Also used after adding. */
export function testBox(backend: Backend, cm: CustomModel, installed: boolean): HTMLElement {
  const out = h("p", { class: "mm-test-out", role: "status" });
  const btn = h("button", { class: "btn small", type: "button", disabled: !installed, onclick: () => void run() });
  const show = (t: CustomModel["tested"]) => {
    out.className = `mm-test-out${t ? (t.ok ? " ok" : " bad") : ""}`;
    if (!t) out.textContent = installed ? "Not tested yet. Testing loads the model and asks it for one short sentence." : "Not on this " + MACHINE + " yet, so it cannot be tested.";
    else if (t.ok) out.textContent = `It works. It writes about ${fmtTps(t.decode_tps)} on this ${MACHINE} (measured${t.at ? ` ${new Date(t.at).toLocaleDateString()}` : ""}).`;
    else out.textContent = `The test failed: ${t.error ?? "no reason was given"}`;
  };
  setChildren(btn, "Test it");
  show(cm.tested);
  async function run(): Promise<void> {
    btn.disabled = true;
    out.className = "mm-test-out";
    out.textContent = "Testing. Loading the model and asking it for one sentence...";
    const stream = modelsManager.openStream(() => undefined);
    try {
      const r = await backend.testModel(stream.id, cm.id);
      cm.tested = r;
      show(r);
    } catch (e) {
      out.className = "mm-test-out bad";
      out.textContent = `The test could not run: ${errText(e)}`;
    } finally {
      stream.close();
      btn.disabled = !installed;
    }
    void modelsManager.refreshModels();
  }
  return h("div", { class: "mm-test" }, btn, out);
}

/** The "Manage" panel for one added model. `installed` says whether the file is on this Mac. */
export function manageModel(backend: Backend, cm: CustomModel, installed: boolean): HTMLElement {
  const n = ++seq;
  const sourceIsDownload = cm.source.type === "hugging_face";
  const details = h("details", { class: "mini-details mm-manage" });
  details.open = modelsManager.openManage.has(cm.id);
  details.addEventListener("toggle", () => (details.open ? modelsManager.openManage.add(cm.id) : modelsManager.openManage.delete(cm.id)));

  // Name
  const nameId = `mm-name-${n}`;
  const nameIn = h("input", { type: "text", class: "text-input", id: nameId, value: cm.name, maxlength: "80", autocomplete: "off" });
  const nameMsg = h("span", { class: "field-warn small", role: "status" });
  const rename = h("button", { class: "btn small", type: "button" }, "Rename");
  const checkName = () => {
    const v = nameIn.value.trim();
    nameMsg.textContent = v.length === 0 ? "Give the model a name." : v.length > 80 ? "Use 80 characters or fewer." : "";
    rename.disabled = v.length === 0 || v.length > 80 || v === cm.name;
  };
  nameIn.addEventListener("input", checkName);
  rename.addEventListener("click", async () => {
    rename.disabled = true;
    try {
      await backend.updateCustomModel(cm.id, nameIn.value.trim(), null);
      toast("Renamed.");
      await modelsManager.refreshModels();
    } catch (e) {
      nameMsg.textContent = errText(e);
    }
  });
  checkName();

  // Quality estimates
  const q: Quality = { ...cm.quality };
  const saveQ = h("button", { class: "btn small", type: "button", disabled: true }, "Save these scores");
  const qMsg = h("span", { class: "field-warn small", role: "status" });
  const sliders = QUALITY_FIELDS.map((f) => {
    const id = `mm-q-${n}-${f.key}`;
    const val = h("span", { class: "knob-value", text: String(Math.round(q[f.key])) });
    const input = h("input", { type: "range", class: "knob-range", id, min: "0", max: "100", step: "1", value: String(Math.round(q[f.key])) });
    const fill = () => input.style.setProperty("--fill", `${input.value}%`);
    fill();
    input.addEventListener("input", () => {
      q[f.key] = Number(input.value);
      val.textContent = input.value;
      input.setAttribute("aria-valuetext", `${input.value} out of 100`);
      fill();
      saveQ.disabled = false;
    });
    return h("div", { class: "mm-q" }, h("div", { class: "knob-head" }, h("label", { class: "knob-label", for: id, text: f.label }), val), input);
  });
  saveQ.addEventListener("click", async () => {
    saveQ.disabled = true;
    try {
      await backend.updateCustomModel(cm.id, null, q);
      toast("Scores saved.");
      await modelsManager.refreshModels();
    } catch (e) {
      qMsg.textContent = errText(e);
      saveQ.disabled = false;
    }
  });

  // Remove
  const removeBox = h("div", { class: "mm-remove" });
  const drawRemove = (confirm: boolean) => {
    if (!confirm) {
      setChildren(removeBox, h("button", { class: "btn small danger", type: "button", onclick: () => drawRemove(true) }, icon("trash", 14), "Remove from my models"));
      return;
    }
    const delId = `mm-del-${n}`;
    const del = sourceIsDownload ? h("input", { type: "checkbox", id: delId, checked: true }) : null;
    setChildren(
      removeBox,
      h("p", { class: "small", text: sourceIsDownload ? `Remove ${cm.name}?` : `Remove ${cm.name} from the list? Your file stays where it is; nothing on disk is deleted.` }),
      del ? h("label", { class: "check-row small", for: delId }, del, h("span", { text: `Also delete the downloaded file (frees ${fmtBytes(cm.info.size_bytes)})` })) : null,
      h(
        "div",
        { class: "model-row-actions" },
        h(
          "button",
          {
            class: "btn small danger",
            type: "button",
            onclick: async () => {
              try {
                await backend.removeCustomModel(cm.id, del ? del.checked : false);
                modelsManager.openManage.delete(cm.id);
                toast(`Removed ${cm.name}.`);
                await modelsManager.refreshModels();
              } catch (e) {
                toast(`Could not remove ${cm.name}: ${errText(e)}`, "error");
              }
            },
          },
          "Remove",
        ),
        h("button", { class: "btn small", type: "button", onclick: () => drawRemove(false) }, "Cancel"),
      ),
    );
  };
  drawRemove(false);

  details.append(
    h("summary", null, "Manage this model"),
    h(
      "div",
      { class: "mm-body" },
      h("dl", { class: "facts" }, h("dt", { text: "Where it is from" }), h("dd", { text: sourceWords(cm.source) }), h("dt", { text: "Size" }), h("dd", { text: fmtBytes(cm.info.size_bytes) }), h("dt", { text: "Precision" }), h("dd", { text: precisionWords(cm.info.quant_label) })),
      h("h4", { class: "mm-h", text: "Test it" }),
      testBox(backend, cm, installed),
      h("h4", { class: "mm-h", text: "Name" }),
      h("div", { class: "mm-name-row" }, nameIn, rename),
      nameMsg,
      h("h4", { class: "mm-h" }, "How good is it? ", h("span", { class: `tag ${cm.quality_estimated ? "estimate" : "mine"}`, text: cm.quality_estimated ? "Estimate from its size" : "Set by you" })),
      h("p", { class: "muted small", text: "These scores are estimates, not test results. The app uses them to decide when to pick this model. Raise a score if you know the model is better at something, lower it if it disappoints you." }),
      h("div", { class: "mm-qs" }, sliders),
      h("div", { class: "model-row-actions" }, saveQ, qMsg),
      h("h4", { class: "mm-h", text: "Remove" }),
      removeBox,
    ),
  );
  return details;
}
