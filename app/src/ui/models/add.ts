// "Add your own model": choose a .gguf file on this Mac, or paste a Hugging Face
// link. A preview card says what the model is, whether it fits this Mac, how fast it
// may be and what to watch out for, before anything is added or downloaded.

import type { AppEvent, Backend, CustomModel, CustomPreview, DownloadProgress } from "../../backend";
import { h, setChildren, trapFocus } from "../dom";
import { fitLabel, fmtBytes, fmtDuration, fmtRate } from "../format";
import { icon } from "../icons";
import { announce } from "../toast";
import { shell } from "../views/shell";
import { modelsManager } from "./manager";
import { testBox } from "./manage";
import { kindWords, precisionWords } from "./words";
import "../../styles/models.css";
import { MACHINE } from "../machine";

type Tab = "file" | "link";

let seq = 0;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}

/** Opens the dialog. `opener` gets focus back when it closes. */
export function openAddModel(backend: Backend, opener?: HTMLElement | null): void {
  const back = opener ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const n = ++seq;
  const titleId = `am-title-${n}`;
  let tab: Tab = "file";
  let preview: CustomPreview | null = null;
  let pastedLink = "";
  let busy = false;
  let adding: { stream: { close(): void }; id: string } | null = null;
  let untrap = () => undefined as void;

  const body = h("div", { class: "am-body" });
  const dialog = h(
    "div",
    { class: "modal modal-wide", role: "dialog", "aria-modal": "true", "aria-labelledby": titleId },
    h("h2", { class: "modal-title", id: titleId, text: "Add your own model" }),
    body,
  );
  const overlay = h("div", { class: "overlay modal-overlay" }, dialog);

  const close = () => {
    if (adding) {
      void backend.cancelStream(adding.id).catch(() => undefined);
      adding.stream.close();
    }
    untrap();
    overlay.remove();
    if (back && document.contains(back)) back.focus();
  };
  dialog.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  overlay.addEventListener("mousedown", (e) => {
    if (e.target === overlay && !busy) close();
  });

  // ---- tabs ----
  const tabs = (): HTMLElement =>
    h(
      "div",
      { class: "am-tabs", role: "tablist", "aria-label": "Where the model is" },
      (["file", "link"] as Tab[]).map((t) =>
        h(
          "button",
          {
            class: `am-tab${tab === t ? " on" : ""}`,
            type: "button",
            role: "tab",
            id: `am-tab-${n}-${t}`,
            "aria-selected": String(tab === t),
            disabled: busy,
            onclick: () => {
              if (tab === t) return;
              tab = t;
              preview = null;
              draw();
              body.querySelector<HTMLElement>(`#am-tab-${n}-${t}`)?.focus();
            },
          },
          t === "file" ? "A file on this " + MACHINE : "A Hugging Face link",
        ),
      ),
    );

  const safety = () =>
    h("p", { class: "am-safety small" }, icon("info", 14), h("span", { text: "Only add model files from sources you trust. The app runs the model on this " + MACHINE + " and nothing is sent anywhere, but a model from a stranger can still write misleading or harmful text." }));

  // ---- file tab ----
  const fileTab = (): HTMLElement => {
    const msg = h("p", { class: "msg-error", role: "alert", hidden: true });
    const pick = h(
      "button",
      {
        class: "btn primary",
        type: "button",
        onclick: async () => {
          pick.disabled = true;
          msg.hidden = true;
          pick.textContent = "Waiting for the file window...";
          try {
            const p = await backend.pickModelFile();
            if (p) {
              preview = p;
              draw();
              return;
            }
          } catch (e) {
            msg.hidden = false;
            setChildren(msg, icon("alert", 16), h("span", { text: errText(e) }));
          }
          pick.disabled = false;
          pick.textContent = "Choose a file...";
        },
      },
      "Choose a file...",
    );
    return h(
      "div",
      { class: "am-pane", role: "tabpanel", "aria-labelledby": `am-tab-${n}-file` },
      h("p", { class: "modal-text", text: "Pick a model file that ends in .gguf. The app uses the file where it is; nothing is copied, so no extra disk space is used." }),
      h("div", { class: "am-row" }, pick),
      msg,
      safety(),
    );
  };

  // ---- link tab ----
  const linkTab = (): HTMLElement => {
    const id = `am-link-${n}`;
    const input = h("input", { type: "text", class: "text-input", id, placeholder: "https://huggingface.co/org/model/resolve/main/model.Q4_K_M.gguf", autocomplete: "off", spellcheck: "false", "aria-describedby": `${id}-h` });
    const msg = h("p", { class: "msg-error", role: "alert", hidden: true });
    const look = h("button", { class: "btn primary", type: "button" }, "Look it up");
    const go = async () => {
      const v = input.value.trim();
      msg.hidden = true;
      if (!v) {
        msg.hidden = false;
        setChildren(msg, icon("alert", 16), h("span", { text: "Paste a link first." }));
        return;
      }
      look.disabled = true;
      look.textContent = "Looking it up...";
      try {
        preview = await backend.previewModelLink(v);
        pastedLink = v;
        draw();
        return;
      } catch (e) {
        msg.hidden = false;
        setChildren(msg, icon("alert", 16), h("span", { text: errText(e) }));
      }
      look.disabled = false;
      look.textContent = "Look it up";
    };
    look.addEventListener("click", () => void go());
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        void go();
      }
    });
    return h(
      "div",
      { class: "am-pane", role: "tabpanel", "aria-labelledby": `am-tab-${n}-link` },
      h("label", { class: "field-label", for: id, text: "Link to the model file" }),
      h("p", { class: "muted small", id: `${id}-h`, text: "Copy the link of a .gguf file from huggingface.co (or write it as org/repo/file.gguf). Nothing is downloaded until you say so on the next step." }),
      h("div", { class: "am-row" }, input, look),
      msg,
      safety(),
    );
  };

  // ---- preview card ----
  const previewCard = (p: CustomPreview): HTMLElement => {
    const isLink = p.source.type === "hugging_face";
    const nameId = `am-name-${n}`;
    const nameIn = h("input", { type: "text", class: "text-input", id: nameId, value: p.suggested_name, maxlength: "80", autocomplete: "off" });
    const nameMsg = h("span", { class: "field-warn small", role: "status" });
    const consentId = `am-consent-${n}`;
    const consent = isLink ? h("input", { type: "checkbox", id: consentId }) : null;
    const add = h("button", { class: "btn primary", type: "button" }, isLink ? `Add and download (${fmtBytes(p.size_bytes)})` : "Add");
    const msg = h("p", { class: "msg-error", role: "alert", hidden: true });
    const hw = shell.store?.status?.hardware;
    const lowDisk = isLink && hw ? hw.free_disk_bytes < p.size_bytes + 2e9 : false;
    const refresh = () => {
      const v = nameIn.value.trim();
      nameMsg.textContent = v.length === 0 ? "Give the model a name." : v.length > 80 ? "Use 80 characters or fewer." : "";
      add.disabled = p.already_added || v.length === 0 || v.length > 80 || (isLink && !consent!.checked) || lowDisk;
    };
    nameIn.addEventListener("input", refresh);
    consent?.addEventListener("change", refresh);
    refresh();
    add.addEventListener("click", () => void doAdd(p, nameIn.value.trim(), msg));

    const fitOk = p.fit === "comfortable";
    const speed = p.est_tokens_per_sec ? `About ${Math.round(p.est_tokens_per_sec)} word pieces a second (an estimate; "Test it" after adding measures it).` : "It could not run here, so there is no speed.";
    const rows: [string, string | HTMLElement][] = [
      ["Kind", kindWords(p.info)],
      ["Size", fmtBytes(p.size_bytes)],
      ["Precision", precisionWords(p.info.quant_label)],
      ["Fits this " + MACHINE + "?", h("span", null, h("span", { class: `badge ${fitOk ? "ok" : p.fit === "no_fit" ? "warn" : "changed"}`, text: fitLabel(p.fit) }), " ", p.fit_explain)],
      ["Speed", speed],
      ["License", p.license ?? "Not stated in the file"],
    ];
    const techRows: [string, string][] = [
      ["Design family", p.info.architecture],
      ["Precision code", p.info.quant_label],
      ["Parameters", p.info.params ? String(p.info.params) : "unknown"],
      ["Layers", p.info.block_count !== null ? String(p.info.block_count) : "unknown"],
      ["Longest conversation it was trained for", p.info.context_length !== null ? `${p.info.context_length} word pieces` : "unknown"],
      [p.source.type === "file" ? "File" : "Source", p.source.type === "file" ? p.source.path : `${p.source.repo}/${p.source.file}`],
    ];
    return h(
      "div",
      { class: "am-preview" },
      h("h3", { class: "sub-title", text: "Here is what you picked" }),
      p.already_added ? h("p", { class: "msg-error", role: "status" }, icon("info", 16), h("span", { text: "You already added this model, so there is nothing more to do." })) : null,
      h("div", { class: "field" }, h("label", { class: "field-label", for: nameId, text: "Name it will have in your lists" }), nameIn, nameMsg),
      h("dl", { class: "facts am-facts" }, rows.map(([k, v]) => [h("dt", { text: k }), h("dd", null, v)])),
      p.warnings.length ? h("ul", { class: "am-warnings", "aria-label": "Things to know" }, p.warnings.map((w) => h("li", null, icon("alert", 14), h("span", { text: w })))) : null,
      h("details", { class: "mini-details" }, h("summary", null, "Technical details"), h("dl", { class: "facts" }, techRows.map(([k, v]) => [h("dt", { text: k }), h("dd", { class: "mono-break", text: v })]))),
      isLink
        ? h(
            "label",
            { class: "check-row small am-consent", for: consentId },
            consent,
            h("span", { text: `I trust this source and agree to download ${fmtBytes(p.size_bytes)} from huggingface.co to this ${MACHINE}.` }),
          )
        : null,
      isLink && lowDisk ? h("p", { class: "warn-text small" }, icon("alert", 13), ` Not enough free disk space for this download: ${fmtBytes(p.size_bytes)} needed (plus about 2 GB kept spare), ${fmtBytes(hw!.free_disk_bytes)} free.`) : null,
      msg,
      h(
        "div",
        { class: "modal-actions" },
        h(
          "button",
          {
            class: "btn",
            type: "button",
            onclick: () => {
              preview = null;
              draw();
            },
          },
          "Back",
        ),
        add,
      ),
    );
  };

  // ---- adding ----
  async function doAdd(p: CustomPreview, name: string, msg: HTMLElement): Promise<void> {
    msg.hidden = true;
    busy = true;
    if (p.source.type === "file") {
      try {
        const m = await backend.addModelFile(p.source.path, name);
        busy = false;
        await modelsManager.refreshModels();
        announce(`${m.name} added`);
        showDone(m, true);
      } catch (e) {
        busy = false;
        msg.hidden = false;
        setChildren(msg, icon("alert", 16), h("span", { text: errText(e) }));
      }
      return;
    }
    // A link: download with progress, then the model is added.
    const link = pastedLink || `https://huggingface.co/${p.source.repo}/resolve/main/${p.source.file}`;
    let progress: DownloadProgress | null = null;
    let speed = 0;
    let error = "";
    let paused = false;
    const card = h("div", { class: "am-progress" });
    const drawProgress = () => {
      const total = progress?.total_bytes ?? p.size_bytes;
      const done = progress?.downloaded_bytes ?? 0;
      const frac = total > 0 ? Math.min(1, done / total) : 0;
      const left = speed > 0 ? (total - done) / speed : NaN;
      setChildren(
        card,
        h("h3", { class: "sub-title", text: error ? "The download stopped" : paused ? "Paused" : `Downloading ${name}` }),
        h("p", { class: "muted small", text: error ? "" : `${fmtBytes(done)} of ${fmtBytes(total)}${speed > 0 && !paused ? ` · ${fmtRate(speed)}` : ""}${isFinite(left) && !paused ? ` · ${fmtDuration(left)} left` : ""}${paused ? " · resumes where it stopped" : ""}` }),
        h("div", { class: "bar large", role: "progressbar", "aria-label": "Download progress", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.round(frac * 100)) }, h("div", { class: "bar-fill", style: `width: ${(frac * 100).toFixed(1)}%` })),
        error ? h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: error })) : null,
        h(
          "div",
          { class: "modal-actions" },
          error || paused
            ? [
                h("button", { class: "btn", type: "button", onclick: () => close() }, "Close"),
                h("button", { class: "btn primary", type: "button", onclick: () => begin() }, paused ? "Resume" : "Try again"),
              ]
            : h("button", { class: "btn", type: "button", onclick: () => void pause() }, icon("pause", 14), "Pause"),
        ),
      );
    };
    const pause = async () => {
      if (adding) await backend.cancelStream(adding.id).catch(() => undefined);
    };
    const begin = () => {
      error = "";
      paused = false;
      speed = 0;
      const stream = modelsManager.openStream((e: AppEvent) => {
        if (e.type === "download") {
          progress = e.progress;
          speed = speed === 0 ? e.progress.bytes_per_sec : speed * 0.8 + e.progress.bytes_per_sec * 0.2;
          drawProgress();
        } else if (e.type === "model_added") {
          stream.close();
          adding = null;
          busy = false;
          void modelsManager.refreshModels();
          announce(`${e.model.name} added`);
          showDone(e.model, true);
        } else if (e.type === "error") {
          stream.close();
          adding = null;
          if (e.message === "cancelled") paused = true;
          else error = errText(e.message);
          drawProgress();
        }
      });
      adding = { stream, id: stream.id };
      drawProgress();
      backend.addModelLink(stream.id, link, name).catch((e: unknown) => {
        stream.close();
        adding = null;
        error = errText(e);
        drawProgress();
      });
    };
    setChildren(body, card);
    begin();
  }

  const showDone = (m: CustomModel, installed: boolean) => {
    setChildren(
      body,
      h("p", { class: "am-done" }, icon("check", 18), h("span", { text: `${m.name} is added. You can pick it for a kind of message in Controls, under Models.` })),
      h("p", { class: "muted small", text: "Test it now to see that it loads and how fast it writes on this " + MACHINE + "." }),
      testBox(backend, m, installed),
      h("div", { class: "modal-actions" }, h("button", { class: "btn primary", type: "button", onclick: () => close() }, "Done")),
    );
    body.querySelector<HTMLElement>(".mm-test .btn")?.focus();
  };

  function draw(): void {
    if (preview) {
      setChildren(body, previewCard(preview));
      body.querySelector<HTMLElement>("input")?.focus();
      return;
    }
    setChildren(body, tabs(), tab === "file" ? fileTab() : linkTab(), h("div", { class: "modal-actions" }, h("button", { class: "btn", type: "button", onclick: () => close() }, "Cancel")));
    body.querySelector<HTMLElement>(tab === "file" ? ".am-pane .btn" : ".am-pane input")?.focus();
  }

  document.body.appendChild(overlay);
  untrap = trapFocus(dialog);
  draw();
}

/** The "Add your own model" button used by Settings and Controls. */
export function addModelButton(backend: Backend, label = "Add your own model"): HTMLButtonElement {
  const btn = h("button", { class: "btn small", type: "button" }, icon("plus", 14), label);
  btn.addEventListener("click", () => openAddModel(backend, btn));
  return btn;
}
