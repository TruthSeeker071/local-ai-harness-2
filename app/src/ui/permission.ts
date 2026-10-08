// The modal that asks before an agent does something risky. Requests queue up;
// Escape denies. Cancelling the stream drops its pending requests.

import type { Backend, PermissionDecision, PermissionRequest } from "../backend";
import { h, trapFocus } from "./dom";
import { riskLabel } from "./format";
import { toast } from "./toast";

interface Pending {
  requestId: number;
  streamId: string;
  request: PermissionRequest;
}

/** Shows permission requests one at a time and sends the answers to the backend. */
export class PermissionDialog {
  private queue: Pending[] = [];
  private current: Pending | null = null;
  private overlay: HTMLElement | null = null;
  private untrap: (() => void) | null = null;
  private returnFocus: HTMLElement | null = null;

  constructor(private backend: Backend) {}

  /** Queues a request from stream `streamId`. */
  ask(streamId: string, requestId: number, request: PermissionRequest): void {
    this.queue.push({ requestId, streamId, request });
    if (!this.current) this.next();
  }

  /** Forgets requests of a stream that ended (the backend already denied them). */
  dropStream(streamId: string): void {
    this.queue = this.queue.filter((p) => p.streamId !== streamId);
    if (this.current?.streamId === streamId) {
      this.close();
      this.next();
    }
  }

  private next(): void {
    const p = this.queue.shift();
    if (!p) return;
    this.current = p;
    this.render(p);
  }

  private async answer(decision: PermissionDecision): Promise<void> {
    const p = this.current;
    if (!p) return;
    this.close();
    try {
      await this.backend.answerPermission(p.requestId, decision);
    } catch (e) {
      toast(`Could not send the answer: ${e instanceof Error ? e.message : String(e)}`, "error");
    }
    this.next();
  }

  private close(): void {
    this.untrap?.();
    this.untrap = null;
    this.overlay?.remove();
    this.overlay = null;
    this.current = null;
    if (this.returnFocus && document.contains(this.returnFocus)) this.returnFocus.focus();
    this.returnFocus = null;
  }

  private render(p: Pending): void {
    this.returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const r = p.request;
    const agentName = r.agent === "lead" ? "The lead agent" : r.agent.replace(/^helper-(\d+)$/, "Helper $1");
    const deny = h("button", { class: "btn", type: "button", onclick: () => void this.answer("deny") }, "Deny");
    const once = h("button", { class: "btn", type: "button", onclick: () => void this.answer("allow") }, "Allow once");
    const session = h("button", { class: "btn primary", type: "button", onclick: () => void this.answer("allow_session") }, "Allow for this session");
    let args = "";
    try {
      args = JSON.stringify(r.args, null, 2) ?? "";
    } catch {
      args = String(r.args);
    }
    const dialog = h(
      "div",
      { class: "modal", role: "alertdialog", "aria-modal": "true", "aria-labelledby": "perm-title", "aria-describedby": "perm-desc" },
      h("h2", { id: "perm-title", class: "modal-title" }, `${agentName} wants to ${r.summary}`),
      h(
        "p",
        { id: "perm-desc", class: "modal-text" },
        h("span", { class: `risk risk-${r.risk}`, text: riskLabel(r.risk) }),
        ` Tool: ${r.tool}.`,
      ),
      args && args !== "null" && args !== "{}"
        ? h("details", { class: "perm-details" }, h("summary", null, "Details"), h("pre", { text: args }))
        : null,
      h("p", { class: "modal-hint", text: "The answer waits for you. Escape denies." }),
      h("div", { class: "modal-actions" }, deny, once, session),
    );
    dialog.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void this.answer("deny");
      }
    });
    this.overlay = h("div", { class: "overlay modal-overlay" }, dialog);
    document.body.appendChild(this.overlay);
    this.untrap = trapFocus(dialog);
    deny.focus();
  }
}
