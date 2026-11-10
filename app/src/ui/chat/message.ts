// One message in the chat. Assistant messages update in parts (status line, team
// progress, thinking, body, download card, footer) batched to one render per frame.

import type { DownloadProgress } from "../../backend";
import { copyText } from "../clipboard";
import { h, setChildren } from "../dom";
import { fmtBytes, fmtDuration, fmtRate, fmtTps, taskLabel } from "../format";
import { icon } from "../icons";
import { renderMarkdown } from "../markdown";
import type { AssistantMessage, ChatMessage, TeamState, UserMessage } from "../state";
import { liveSteps, shownIndex, versionCount, versionName, versionOf } from "../xray/model";
import { type LiveActivity, renderStrip, xrayIcon } from "../xray/strip";
import { openWhy } from "./why";

/** What a message view can ask the chat to do. */
export interface MessageActions {
  feedback(msg: AssistantMessage, signal: "thumbs_up" | "thumbs_down"): void;
  retry(msg: AssistantMessage): void;
  download(msg: AssistantMessage): void;
  dismissDownload(msg: AssistantMessage): void;
  stop(): void;
  openLink(url: string): void;
  modelName(id: string): string;
  showReasoning(): boolean;
  /** True while any answer or download runs. */
  isBusy(): boolean;
  /** Opens the X-ray drawer for this answer. */
  xray(msg: AssistantMessage, anchor: HTMLElement): void;
  /** Shows version `index` of the answer (0 = the original). */
  showVersion(msg: AssistantMessage, index: number): void;
  /** Called after the view changed size, so the list can stay scrolled to the bottom. */
  rendered(): void;
}

/** Parts of an assistant message that can be re-rendered on their own. */
export type Part = "status" | "team" | "thinking" | "body" | "strip" | "needs" | "foot";

const ALL_PARTS: Part[] = ["status", "team", "thinking", "body", "strip", "needs", "foot"];

/** Render delay when no animation frame comes (the window is hidden or covered). */
const HIDDEN_FLUSH_MS = 250;

/** Builds the view for any message. */
export function messageView(msg: ChatMessage, actions: MessageActions): UserMessageView | AssistantMessageView {
  return msg.role === "user" ? new UserMessageView(msg) : new AssistantMessageView(msg, actions);
}

/** A user's message: plain text plus attachment chips. */
export class UserMessageView {
  readonly el: HTMLElement;

  constructor(readonly msg: UserMessage) {
    this.el = h(
      "article",
      { class: "msg user", "aria-label": "You said" },
      msg.attachments.length
        ? h(
            "div",
            { class: "msg-attachments" },
            msg.attachments.map((a) =>
              h("span", { class: "att-chip static" }, icon(a.kind === "image" ? "image" : "file", 14), h("span", { class: "att-name", text: a.name }), h("span", { class: "att-size", text: fmtBytes(a.bytes) })),
            ),
          )
        : null,
      msg.text ? h("div", { class: "bubble", text: msg.text }) : null,
    );
  }

  /** User messages never change. */
  update(): void {}
}

function downloadLine(p: DownloadProgress, name: string): HTMLElement {
  const frac = p.total_bytes > 0 ? p.downloaded_bytes / p.total_bytes : 0;
  const left = p.bytes_per_sec > 0 ? (p.total_bytes - p.downloaded_bytes) / p.bytes_per_sec : NaN;
  const what = /mmproj/i.test(p.file) ? `the vision add-on for ${name}` : name;
  const detail = [
    `${fmtBytes(p.downloaded_bytes)} of ${fmtBytes(p.total_bytes)}`,
    p.bytes_per_sec > 0 ? fmtRate(p.bytes_per_sec) : "",
    isFinite(left) ? `${fmtDuration(left)} left` : "",
  ].filter(Boolean);
  return h(
    "div",
    { class: "inline-progress" },
    h("div", { class: "inline-progress-label" }, h("span", { text: `Downloading ${what}` }), h("span", { class: "muted", text: detail.join(" · ") })),
    h(
      "div",
      { class: "bar", role: "progressbar", "aria-label": `Downloading ${what}`, "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": String(Math.round(frac * 100)) },
      h("div", { class: "bar-fill", style: `width: ${(frac * 100).toFixed(1)}%` }),
    ),
  );
}

const STATUS_WORD: Record<string, string> = { waiting: "waiting", working: "working", done: "done", failed: "failed" };

/** An assistant answer with live progress, the model chip and feedback buttons. */
export class AssistantMessageView {
  readonly el: HTMLElement;
  private statusEl = h("div", { class: "msg-status" });
  private teamEl = h("div", { class: "team", role: "group", "aria-label": "Agent team" });
  private teamHead = h("div", { class: "team-head" });
  private teamRows = h("ol", { class: "team-rows" });
  private teamPhase = h("div", { class: "team-phase" });
  private toolsSummary = h("summary");
  private toolsList = h("ul", { class: "tool-list" });
  private toolsEl = h("details", { class: "team-tools" }, this.toolsSummary, this.toolsList);
  private thinkingEl = h("details", { class: "thinking" });
  private thinkingText = h("div", { class: "thinking-text" });
  private bodyEl = h("div", { class: "msg-body markdown" });
  private stripEl = h("div", { class: "xr-strip", role: "group", "aria-label": "Under the hood", hidden: true });
  private stripKey = "";
  private noticeEl = h("div", { class: "msg-notice" });
  private needsEl = h("div", { class: "msg-needs" });
  private footEl = h("div", { class: "msg-foot" });
  private dirty = new Set<Part>();
  private frame = 0;
  private timer = 0;

  constructor(
    readonly msg: AssistantMessage,
    private actions: MessageActions,
  ) {
    this.teamEl.append(this.teamHead, this.teamRows, this.teamPhase, this.toolsEl);
    this.thinkingEl.append(h("summary", null, "Thinking"), this.thinkingText);
    this.el = h("article", { class: "msg assistant", "aria-label": "Answer" }, this.statusEl, this.teamEl, this.thinkingEl, this.bodyEl, this.stripEl, this.noticeEl, this.needsEl, this.footEl);
    this.renderParts(ALL_PARTS);
  }

  /** Marks parts as changed; they render together on the next frame. */
  update(...parts: Part[]): void {
    for (const p of parts.length ? parts : ALL_PARTS) this.dirty.add(p);
    if (this.frame) return;
    const flush = (): void => {
      cancelAnimationFrame(this.frame);
      clearTimeout(this.timer);
      this.frame = 0;
      const todo = [...this.dirty];
      this.dirty.clear();
      this.renderParts(todo);
    };
    this.frame = requestAnimationFrame(flush);
    // A hidden or covered window gets no animation frames, so the timer keeps the
    // page current anyway (screen readers, the E2E window snapshot).
    this.timer = window.setTimeout(flush, HIDDEN_FLUSH_MS);
  }

  private renderParts(parts: Part[]): void {
    for (const p of parts) {
      switch (p) {
        case "status":
          this.renderStatus();
          break;
        case "team":
          this.renderTeam();
          break;
        case "thinking":
          this.renderThinking();
          this.renderStripPart();
          break;
        case "body":
          this.renderBody();
          this.renderStripPart();
          break;
        case "strip":
          this.renderStripPart();
          break;
        case "needs":
          this.renderNeeds();
          break;
        case "foot":
          this.renderFoot();
          break;
      }
    }
    this.actions.rendered();
  }

  private renderStatus(): void {
    const m = this.msg;
    const live = m.live;
    const nodes: Node[] = [];
    const showDownloadHere = live?.download && !(m.needsDownload && m.needsDownload.state === "downloading");
    if (live?.download && showDownloadHere) {
      nodes.push(downloadLine(live.download, this.actions.modelName(live.download.model_id)));
    } else if (live?.waiting) {
      nodes.push(h("div", { class: "status-line" }, h("span", { class: "spinner", "aria-hidden": "true" }), `${live.waiting}...`));
    } else if (live?.loading) {
      nodes.push(h("div", { class: "status-line" }, h("span", { class: "spinner", "aria-hidden": "true" }), `Loading ${live.loading}...`));
    } else if (m.status === "streaming" && !m.text && !m.team && !m.needsDownload) {
      const label = m.decision ? "Writing" : "Choosing a model";
      nodes.push(h("div", { class: "status-line" }, h("span", { class: "dots", "aria-hidden": "true" }, h("i"), h("i"), h("i")), h("span", { class: "sr-only", text: `${label}...` }), h("span", { class: "muted", text: label })));
    }
    setChildren(this.statusEl, nodes);
    this.statusEl.hidden = nodes.length === 0;
    const notice =
      m.status === "error" && m.error
        ? h("div", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: friendlyError(m.error) }))
        : m.status === "cancelled"
          ? h("div", { class: "muted small", text: "Stopped." })
          : null;
    setChildren(this.noticeEl, notice);
    this.noticeEl.hidden = notice === null;
  }

  private renderTeam(): void {
    const t: TeamState | undefined = this.msg.team;
    this.teamEl.hidden = !t;
    if (!t) return;
    const n = t.subtasks.length;
    if (n === 0) {
      this.teamHead.textContent = "Team: the lead is planning the work";
    } else {
      const helpers = `${n} helper${n === 1 ? "" : "s"}`;
      this.teamHead.textContent = t.parallel > 1 ? `Team: lead plus ${helpers}, ${Math.min(t.parallel, n)} at once` : `Team: lead plus ${helpers}, helpers take turns`;
    }
    setChildren(
      this.teamRows,
      t.subtasks.map((s) =>
        h(
          "li",
          { class: `team-row ${s.status}` },
          h("span", { class: "team-dot", "aria-hidden": "true" }),
          h("span", { class: "team-title", text: s.title }),
          h("span", { class: `pill pill-${s.status}`, text: s.status === "done" && s.secs ? `done in ${s.secs.toFixed(1)} s` : STATUS_WORD[s.status] ?? s.status }),
          s.error ? h("span", { class: "team-err", text: s.error }) : null,
        ),
      ),
    );
    const phase =
      t.phase === "planning" ? "Planning the work..." : t.phase === "merging" ? "The lead is putting the answers together..." : "";
    this.teamPhase.textContent = phase;
    this.teamPhase.hidden = !phase;
    this.toolsEl.hidden = t.tools.length === 0;
    this.toolsSummary.textContent = `Tool calls (${t.tools.length})`;
    setChildren(
      this.toolsList,
      t.tools.map((c) =>
        h(
          "li",
          null,
          h("span", { class: "tool-agent", text: c.agent }),
          h("span", { class: "tool-name", text: c.tool }),
          h("span", { class: "tool-summary", text: c.summary }),
          h("span", { class: `tool-state ${c.ok === null ? "running" : c.ok ? "ok" : "failed"}`, text: c.ok === null ? "running" : c.ok ? "ok" : "failed" }),
        ),
      ),
    );
  }

  private renderThinking(): void {
    const show = this.actions.showReasoning() && this.msg.reasoning.length > 0;
    this.thinkingEl.hidden = !show;
    if (show) this.thinkingText.textContent = this.msg.reasoning;
  }

  /** The live strip, redrawn only when a step arrives or the words start. */
  private renderStripPart(): void {
    const steps = liveSteps(this.msg);
    const now: LiveActivity = !steps.length ? null : versionOf(this.msg, shownIndex(this.msg)).text ? "writing" : shownIndex(this.msg) === 0 && this.msg.reasoning ? "thinking" : null;
    const key = `${steps.length}|${steps[steps.length - 1]?.kind ?? ""}|${now}`;
    if (key === this.stripKey) return;
    this.stripKey = key;
    renderStrip(this.stripEl, steps, now);
  }

  private renderBody(): void {
    // The version shown in the chat: the original or a rewrite from a chosen word.
    const v = versionOf(this.msg, shownIndex(this.msg));
    this.bodyEl.hidden = !v.text;
    setChildren(this.bodyEl, v.text ? renderMarkdown(v.text, { openLink: (u) => this.actions.openLink(u) }) : null);
    this.bodyEl.classList.toggle("streaming", v.status === "streaming" && !!v.text);
  }

  private renderNeeds(): void {
    const nd = this.msg.needsDownload;
    this.needsEl.hidden = !nd;
    if (!nd) {
      this.needsEl.replaceChildren();
      return;
    }
    if (nd.state === "dismissed") {
      setChildren(
        this.needsEl,
        h(
          "div",
          { class: "needs-dismissed" },
          h("span", { class: "muted", text: `Not downloaded. This answer needs ${nd.name}.` }),
          h("button", { class: "link-btn", type: "button", onclick: () => this.actions.download(this.msg), disabled: this.actions.isBusy() }, "Download it"),
        ),
      );
      return;
    }
    const lic = nd.license;
    const licenseLine = h(
      "div",
      { class: `needs-license${lic.commercial_use ? "" : " warn"}` },
      lic.commercial_use ? null : icon("alert", 14),
      h("span", { text: `License: ${lic.name}${lic.commercial_use ? "" : ". Restricts commercial use"}${lic.notes ? `. ${lic.notes}` : ""}` }),
      " ",
      h("button", { class: "link-btn", type: "button", onclick: () => this.actions.openLink(lic.url) }, "Read it"),
    );
    const progress = nd.state === "downloading" && this.msg.live?.download ? downloadLine(this.msg.live.download, nd.name) : null;
    const busy = this.actions.isBusy();
    const buttons =
      nd.state === "downloading"
        ? [h("button", { class: "btn", type: "button", onclick: () => this.actions.stop() }, icon("pause", 16), "Pause")]
        : [
            h(
              "button",
              { class: "btn primary", type: "button", onclick: () => this.actions.download(this.msg), disabled: busy },
              icon("download", 16),
              nd.state === "failed" ? "Try again" : nd.state === "paused" ? "Resume" : "Download",
            ),
            h("button", { class: "btn", type: "button", onclick: () => this.actions.dismissDownload(this.msg) }, "Not now"),
          ];
    setChildren(
      this.needsEl,
      h(
        "div",
        { class: "card needs-card", role: "group", "aria-label": `Download ${nd.name}` },
        h("div", { class: "needs-head" }, icon("download", 18), h("strong", { text: `This needs ${nd.name}` }), h("span", { class: "muted", text: fmtBytes(nd.bytes) })),
        h("p", { class: "needs-reason", text: nd.reason }),
        licenseLine,
        progress,
        nd.state === "paused" ? h("p", { class: "muted small", text: "Paused. The download picks up where it stopped." }) : null,
        nd.state === "failed" && nd.error ? h("p", { class: "msg-error", role: "alert", text: friendlyError(nd.error) }) : null,
        h("div", { class: "needs-actions" }, buttons),
      ),
    );
  }

  private renderFoot(): void {
    const m = this.msg;
    const nodes: Node[] = [];
    const d = m.decision;
    if (d || m.reply) {
      const name = m.reply?.model_name ?? (d ? this.actions.modelName(d.pick.model_id) : "");
      const task = taskLabel(m.reply?.task ?? d!.pick.task);
      const speed = m.reply ? fmtTps(m.reply.decode_tps) : "";
      // Which assistant wrote it (none: the plain answer).
      const as = m.trace?.assistant ? `as ${m.trace.assistant}` : "";
      const label = [name, as, task, speed, m.reply?.team || d?.team.mode === "team" ? "team" : ""].filter(Boolean).join(" · ");
      if (d) {
        const chip: HTMLButtonElement = h(
          "button",
          { class: "model-chip", type: "button", "aria-haspopup": "dialog", "aria-expanded": "false", title: "Why this model", "aria-label": `${label}. Why this model` },
          icon("chip", 14),
          h("span", { text: label }),
        );
        chip.addEventListener("click", () => openWhy(chip, d, m.reply, (id) => this.actions.modelName(id)));
        nodes.push(chip);
      } else {
        nodes.push(h("span", { class: "model-chip static" }, icon("chip", 14), h("span", { text: label })));
      }
    }
    const done = m.status !== "streaming";
    if (m.reply && m.status === "done") {
      nodes.push(this.feedbackButton("thumbs_up"), this.feedbackButton("thumbs_down"));
    }
    if (done && m.status !== "needs_download") {
      nodes.push(
        h("button", { class: "icon-btn", type: "button", "aria-label": "Retry", title: "Retry", disabled: this.actions.isBusy(), onclick: () => this.actions.retry(m) }, icon("retry", 16)),
      );
    }
    if (done && m.text) {
      const copy = h("button", { class: "icon-btn", type: "button", "aria-label": "Copy answer", title: "Copy" }, icon("copy", 16));
      copy.addEventListener("click", async () => {
        const ok = await copyText(versionOf(m, shownIndex(m)).text);
        copy.replaceChildren(icon(ok ? "check" : "alert", 16));
        copy.setAttribute("aria-label", ok ? "Copied" : "Copy failed");
        setTimeout(() => {
          copy.replaceChildren(icon("copy", 16));
          copy.setAttribute("aria-label", "Copy answer");
        }, 1500);
      });
      nodes.push(copy);
    }
    if (done && m.status !== "needs_download" && (m.trace || m.decision || m.steps?.length)) {
      const xray: HTMLButtonElement = h(
        "button",
        { class: "xr-open", type: "button", "aria-haspopup": "dialog", title: "See how this answer was made", "aria-label": "X-ray: see how this answer was made" },
        xrayIcon(15),
        h("span", { text: "X-ray" }),
      );
      xray.addEventListener("click", () => this.actions.xray(m, xray));
      nodes.push(xray);
    }
    const n = versionCount(m);
    if (n > 1) {
      const shown = shownIndex(m);
      nodes.push(
        h(
          "div",
          { class: "xr-seg xr-msg-versions", role: "group", "aria-label": "Versions of this answer" },
          Array.from({ length: n }, (_, i) => {
            const v = versionOf(m, i);
            const extra = v.status === "streaming" ? " (writing)" : v.status === "error" ? " (failed)" : v.status === "cancelled" ? " (stopped)" : "";
            return h(
              "button",
              {
                class: "xr-seg-btn",
                type: "button",
                "aria-pressed": i === shown ? "true" : "false",
                title: v.branch ? `Rewritten from "${v.branch.word.trim()}"` : "The first answer",
                onclick: () => this.actions.showVersion(m, i),
              },
              versionName(i) + extra,
            );
          }),
        ),
      );
    }
    setChildren(this.footEl, nodes);
    this.footEl.hidden = nodes.length === 0;
  }

  private feedbackButton(signal: "thumbs_up" | "thumbs_down"): HTMLElement {
    const on = this.msg.feedback === signal;
    const label = signal === "thumbs_up" ? "Good answer" : "Bad answer";
    return h(
      "button",
      {
        class: `icon-btn${on ? " pressed" : ""}`,
        type: "button",
        "aria-label": label,
        title: label,
        "aria-pressed": on ? "true" : "false",
        onclick: () => this.actions.feedback(this.msg, signal),
      },
      icon(signal === "thumbs_up" ? "thumbUp" : "thumbDown", 16),
    );
  }
}

/** Turns backend error text into a plain sentence, keeping the detail. */
export function friendlyError(message: string): string {
  const m = message.toLowerCase();
  if (m.includes("disk space") || m.includes("disk full") || m.includes("no space")) {
    return `There is not enough free disk space. Free up some space and try again. (${message})`;
  }
  if (m.includes("download failed") || m.includes("network") || m.includes("connection") || m.includes("timed out") || m.includes("dns")) {
    return `The download stopped because of a network problem. Check the connection and try again; it resumes where it stopped. (${message})`;
  }
  if (m.includes("llama-server") && m.includes("not found")) {
    return `The AI engine is missing from this app. Reinstall the app. (${message})`;
  }
  return message.charAt(0).toUpperCase() + message.slice(1);
}
