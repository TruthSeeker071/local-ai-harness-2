// The first-run screen: what this Mac can do, the model the app will set up and
// why, its license and size, then one "Get started" button (consent to the
// download, not a model choice) with progress, Pause/Resume and clear errors.

import type { AppEvent, Backend, DownloadProgress, InstalledModel, ModelRow, Status } from "../backend";
import { friendlyError } from "./chat/message";
import { h, setChildren } from "./dom";
import { fitLabel, fmtBytes, fmtDuration, fmtRate, machineSummary } from "./format";
import { icon } from "./icons";
import type { Streams } from "./state";
import { announce } from "./toast";
import { MACHINE } from "./machine";

type Phase = "ready" | "downloading" | "paused" | "failed" | "done";

/** What the setup screen reports back to the app. */
export interface SetupHost {
  /** The default model is installed. */
  done(installed: InstalledModel): void;
  /** The download failed (not paused). */
  failed(message: string): void;
}

/** The first-run card. Calls `host.done` once the default model is installed. */
export class SetupView {
  readonly el: HTMLElement;
  private card = h("div", { class: "card setup-card", role: "region", "aria-labelledby": "setup-title" });
  private progressEl = h("div", { class: "setup-progress" });
  private phase: Phase = "ready";
  private progress: DownloadProgress | null = null;
  private speed = 0;
  private error = "";
  private streamId: string | null = null;
  private row: ModelRow | undefined;

  constructor(
    private backend: Backend,
    private streams: Streams,
    private status: Status,
    models: ModelRow[],
    private host: SetupHost,
  ) {
    const id = status.default_model?.model_id;
    this.row = models.find((m) => m.id === id) ?? models.find((m) => m.is_default);
    this.el = h("main", { class: "setup" }, this.card);
    this.render();
  }

  /** Starts (or resumes) the download. Also used by the E2E flow. */
  async start(): Promise<void> {
    if (this.phase === "downloading" || this.phase === "done") return;
    this.phase = "downloading";
    this.error = "";
    this.speed = 0;
    const id = this.streams.open((e) => this.onEvent(e));
    this.streamId = id;
    this.render();
    try {
      await this.backend.startSetup(id);
    } catch (e) {
      this.streams.close(id);
      this.onEvent({ type: "error", message: e instanceof Error ? e.message : String(e) });
    }
  }

  /** Pauses the download; starting again resumes the partial file. */
  private async pause(): Promise<void> {
    if (this.phase !== "downloading" || !this.streamId) return;
    await this.backend.cancelStream(this.streamId).catch(() => undefined);
  }

  private onEvent(e: AppEvent): void {
    switch (e.type) {
      case "download":
        this.progress = e.progress;
        // Smooth the speed so the time left does not jump around.
        this.speed = this.speed === 0 ? e.progress.bytes_per_sec : this.speed * 0.8 + e.progress.bytes_per_sec * 0.2;
        this.renderProgress();
        return;
      case "setup_done":
        this.phase = "done";
        this.streamId = null;
        this.render();
        announce("Setup finished");
        this.host.done(e.installed);
        return;
      case "error":
        this.streamId = null;
        if (e.message === "cancelled") {
          this.phase = "paused";
        } else {
          this.phase = "failed";
          this.error = e.message;
        }
        this.render();
        if (this.phase === "failed") this.host.failed(e.message);
        return;
      default:
        return;
    }
  }

  private render(): void {
    const s = this.status;
    const hw = s.hardware;
    const pick = s.default_model;
    const row = this.row;
    const name = row?.name ?? pick?.model_id ?? "a model";
    const size = row?.size_bytes ?? 0;
    const lowDisk = size > 0 && hw.free_disk_bytes < size;

    const intro = [
      h("div", { class: "setup-badge", "aria-hidden": "true" }, icon("chip", 26)),
      h("h1", { id: "setup-title", class: "setup-title", text: "Set up AI on this " + MACHINE }),
      h("p", { class: "setup-machine", text: machineSummary(hw) }),
    ];

    if (!pick) {
      setChildren(
        this.card,
        intro,
        h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: "None of the models in the catalog fit this " + MACHINE + ". The app needs more free memory to run AI locally." })),
      );
      return;
    }

    const license = row?.license;
    const licenseLine = license
      ? h(
          "p",
          { class: `setup-license${license.commercial_use ? "" : " warn"}` },
          license.commercial_use ? null : icon("alert", 15),
          h("span", {
            text: license.commercial_use
              ? `License: ${license.name}. Free for personal and commercial use.`
              : `License: ${license.name}. It does not allow commercial use${license.notes ? ` (${license.notes.trim().replace(/[.\s]+$/, "")})` : ""}.`,
          }),
          " ",
          h("button", { class: "link-btn", type: "button", onclick: () => void this.backend.openExternal(license.url) }, "Read it"),
        )
      : null;

    const facts = h(
      "dl",
      { class: "setup-facts" },
      h("dt", { text: "Download" }),
      h("dd", { text: size ? fmtBytes(size) : "Size unknown" }),
      h("dt", { text: "Free disk" }),
      h("dd", { class: lowDisk ? "warn-text" : "", text: `${fmtBytes(hw.free_disk_bytes)}${lowDisk ? ", not enough" : ""}` }),
      h("dt", { text: "Memory" }),
      h("dd", { text: fitLabel(pick.fit) }),
    );

    const action = this.actionRow(lowDisk);
    setChildren(
      this.card,
      intro,
      h(
        "section",
        { class: "setup-model", "aria-label": "The model this " + MACHINE + " will use" },
        h("h2", { class: "setup-model-name" }, h("span", { class: "muted", text: "This " + MACHINE + " will use " }), h("span", { text: name })),
        pick.reasons.length ? h("ul", { class: "setup-reasons" }, pick.reasons.map((r) => h("li", { text: r }))) : null,
        licenseLine,
        facts,
      ),
      this.progressEl,
      this.phase === "failed" ? h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: friendlyError(this.error) })) : null,
      action,
      h("p", { class: "setup-note muted small", text: "The model downloads once from Hugging Face. After that, chats stay on this " + MACHINE + " and work offline. The app picks a model for each message; you can see why and change it any time in Controls." }),
    );
    this.renderProgress();
  }

  private actionRow(lowDisk: boolean): HTMLElement {
    const row = h("div", { class: "setup-actions" });
    switch (this.phase) {
      case "ready": {
        const btn = h("button", { class: "btn primary large", type: "button", onclick: () => void this.start() }, "Get started");
        if (lowDisk) row.append(h("p", { class: "warn-text small", text: "Free up some disk space first, or the download will stop." }));
        row.append(btn);
        queueMicrotask(() => btn.focus());
        break;
      }
      case "downloading": {
        const btn = h("button", { class: "btn", type: "button", onclick: () => void this.pause() }, icon("pause", 16), "Pause");
        row.append(btn);
        queueMicrotask(() => btn.focus());
        break;
      }
      case "paused":
      case "failed": {
        const btn = h("button", { class: "btn primary large", type: "button", onclick: () => void this.start() }, this.phase === "paused" ? "Resume" : "Try again");
        row.append(btn);
        queueMicrotask(() => btn.focus());
        break;
      }
      case "done":
        row.append(h("p", { class: "setup-done" }, icon("check", 18), h("span", { text: "Ready. Opening the chat..." })));
        break;
    }
    return row;
  }

  private renderProgress(): void {
    const p = this.progress;
    const show = p !== null && (this.phase === "downloading" || this.phase === "paused" || this.phase === "failed");
    this.progressEl.hidden = !show;
    if (!show || !p) return;
    const frac = p.total_bytes > 0 ? Math.min(1, p.downloaded_bytes / p.total_bytes) : 0;
    const left = this.speed > 0 ? (p.total_bytes - p.downloaded_bytes) / this.speed : NaN;
    const what = this.phase === "paused" ? "Paused" : this.phase === "failed" ? "Stopped" : /mmproj/i.test(p.file) ? "Downloading the vision add-on" : "Downloading";
    const detail =
      this.phase === "downloading"
        ? [`${fmtBytes(p.downloaded_bytes)} of ${fmtBytes(p.total_bytes)}`, this.speed > 0 ? fmtRate(this.speed) : "", isFinite(left) ? `${fmtDuration(left)} left` : ""]
        : [`${fmtBytes(p.downloaded_bytes)} of ${fmtBytes(p.total_bytes)}`, "resumes where it stopped"];
    setChildren(
      this.progressEl,
      h("div", { class: "setup-progress-label" }, h("span", { text: what }), h("span", { class: "muted", text: detail.filter(Boolean).join(" · ") })),
      h(
        "div",
        { class: "bar large", role: "progressbar", "aria-label": "Download progress", "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.round(frac * 100)) },
        h("div", { class: "bar-fill", style: `width: ${(frac * 100).toFixed(1)}%` }),
      ),
    );
  }
}
