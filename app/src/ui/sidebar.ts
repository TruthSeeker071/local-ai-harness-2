// The left sidebar: the app name, the version 2 screens (Chat, Assistants,
// Controls, Brain dials, Compare, History) with one plain sentence each,
// New chat and the conversation list (with inline delete confirmation), the
// machine status card and the app settings button at the bottom.

import type { Status, ThermalState } from "../backend";
import type { ChatController } from "./chat/controller";
import { h, setChildren } from "./dom";
import { fmtBytes, fmtRam, fmtTps, fmtWhen, powerLabel, thermalLabel } from "./format";
import { icon } from "./icons";
import type { Store } from "./state";
import { vicon, type ViewIconName } from "./views/icons";
import type { ViewId } from "./views/registry";
import { MACHINE, MOD_KEY } from "./machine";

/** A navigation entry. */
export interface NavItem {
  id: ViewId;
  title: string;
  blurb: string;
}

/** What the sidebar can ask the app to do. */
export interface SidebarHost {
  /** Called after a chat was picked, so a narrow layout can close the sidebar. */
  picked(): void;
  /** Shows a screen. */
  go(id: ViewId): void;
  /** Opens version 1's app settings drawer. */
  openSettings(): void;
}

/** The sidebar view. */
export class Sidebar {
  readonly el: HTMLElement;
  private listEl = h("ul", { class: "conv-list" });
  private cardEl = h("div", { class: "machine-card", role: "group", "aria-label": "This " + MACHINE });
  private navEl = h("ul", { class: "view-list" });
  /** Conversation id whose delete is waiting for confirmation. */
  private confirming: string | null = null;
  private view: ViewId = "chat";
  private unsaved = new Set<ViewId>();

  constructor(
    private store: Store,
    private chat: ChatController,
    private host: SidebarHost,
    private items: NavItem[],
  ) {
    const newChat = h(
      "button",
      {
        class: "btn small new-chat",
        type: "button",
        title: "New chat (" + MOD_KEY + " N)",
        onclick: () => {
          this.chat.newChat();
          this.host.go("chat");
          this.host.picked();
        },
      },
      icon("plus", 16),
      "New chat",
    );
    const settingsBtn = h(
      "button",
      { class: "btn small app-settings-btn", type: "button", title: "App settings (" + MOD_KEY + " ,)", onclick: () => this.host.openSettings() },
      vicon("gear", 15),
      "App settings",
    );
    this.el = h(
      "aside",
      { class: "sidebar", "aria-label": "Navigation" },
      h("div", { class: "brand" }, h("span", { class: "brand-mark", "aria-hidden": "true" }, "2"), h("div", { class: "brand-text" }, h("span", { class: "brand-name", text: "Local AI Harness 2" }), h("span", { class: "brand-sub", text: "Private AI on this " + MACHINE + ", with an X-ray" }))),
      h("nav", { class: "view-nav", "aria-label": "Screens" }, this.navEl),
      h("div", { class: "sidebar-top" }, h("h2", { class: "chats-head", text: "Chats" }), newChat),
      h("nav", { class: "conv-nav", "aria-label": "Chat history" }, this.listEl),
      this.cardEl,
      h("div", { class: "sidebar-foot" }, settingsBtn),
    );
    store.on("conversations", () => this.renderList());
    store.on("current", () => this.renderList());
    store.on("busy", () => this.renderList());
    store.on("status", () => this.renderCard());
    store.on("models", () => this.renderCard());
    store.on("speed", () => this.renderCard());
    this.renderNav();
    this.renderList();
    this.renderCard();
  }

  /** Marks the screen on show. */
  setView(id: ViewId): void {
    this.view = id;
    this.renderNav();
    this.renderList();
  }

  /** Shows or hides the "unsaved changes" dot of a screen. */
  setUnsaved(id: ViewId, on: boolean): void {
    if (on === this.unsaved.has(id)) return;
    if (on) this.unsaved.add(id);
    else this.unsaved.delete(id);
    this.renderNav();
  }

  private renderNav(): void {
    setChildren(
      this.navEl,
      this.items.map((v) => {
        const current = v.id === this.view;
        const dirty = this.unsaved.has(v.id);
        return h(
          "li",
          null,
          h(
            "button",
            {
              class: `view-link${current ? " current" : ""}`,
              type: "button",
              "aria-current": current ? "page" : false,
              onclick: () => {
                this.host.go(v.id);
                this.host.picked();
              },
            },
            h("span", { class: "view-icon" }, vicon(v.id as ViewIconName, 17)),
            h(
              "span",
              { class: "view-text" },
              h("span", { class: "view-title" }, v.title, dirty ? h("span", { class: "unsaved-dot", title: "Unsaved changes" }, h("span", { class: "sr-only", text: " (unsaved changes)" })) : null),
              h("span", { class: "view-blurb", text: v.blurb }),
            ),
          ),
        );
      }),
    );
  }

  private renderList(): void {
    const items = this.store.conversations;
    if (items.length === 0) {
      setChildren(this.listEl, h("li", { class: "conv-empty muted small", text: "Your chats show up here." }));
      return;
    }
    const current = this.view === "chat" ? this.store.current?.id : undefined;
    setChildren(
      this.listEl,
      items.map((c) => {
        const title = c.title || "New chat";
        if (this.confirming === c.id) {
          return h(
            "li",
            { class: "conv-item confirming" },
            h("span", { class: "conv-confirm-text", text: `Delete "${title}"?` }),
            h(
              "div",
              { class: "conv-confirm-actions" },
              h(
                "button",
                {
                  class: "btn small danger",
                  type: "button",
                  onclick: () => {
                    this.confirming = null;
                    void this.chat.remove(c.id);
                  },
                },
                "Delete",
              ),
              h(
                "button",
                {
                  class: "btn small",
                  type: "button",
                  onclick: () => {
                    this.confirming = null;
                    this.renderList();
                  },
                },
                "Cancel",
              ),
            ),
          );
        }
        const busy = this.store.busyIn === c.id;
        return h(
          "li",
          { class: `conv-item${c.id === current ? " current" : ""}` },
          h(
            "button",
            {
              class: "conv-open",
              type: "button",
              "aria-current": c.id === current ? "page" : false,
              onclick: () => {
                void this.chat.open(c.id);
                this.host.go("chat");
                this.host.picked();
              },
            },
            h("span", { class: "conv-title", text: title }),
            h("span", { class: "conv-meta" }, busy ? h("span", { class: "spinner small", "aria-label": "Answering" }) : null, h("span", { text: fmtWhen(c.updated) })),
          ),
          h(
            "button",
            {
              class: "icon-btn conv-delete",
              type: "button",
              "aria-label": `Delete ${title}`,
              title: "Delete",
              onclick: () => {
                this.confirming = c.id;
                this.renderList();
                this.listEl.querySelector<HTMLButtonElement>(".conv-item.confirming .btn")?.focus();
              },
            },
            icon("trash", 15),
          ),
        );
      }),
    );
  }

  private renderCard(): void {
    const s = this.store.status;
    if (!s) {
      setChildren(this.cardEl, h("div", { class: "muted small", text: "Checking this " + MACHINE + "..." }));
      return;
    }
    const hw = s.hardware;
    const loaded = s.loaded_model ? this.store.modelName(s.loaded_model) : "None yet";
    const speed = this.speedFact(s);
    setChildren(
      this.cardEl,
      h("div", { class: "machine-name" }, icon("chip", 15), h("span", { text: `${hw.chip}, ${fmtRam(hw.total_memory_bytes)}` })),
      h(
        "dl",
        { class: "machine-facts" },
        fact("Memory for AI", fmtBytes(hw.ai_budget_bytes)),
        fact("Power", powerLabel(hw.power, hw.battery_percent)),
        fact("Heat", h("span", { class: "heat" }, h("span", { class: `heat-dot ${heatClass(hw.thermal)}`, "aria-hidden": "true" }), thermalLabel(hw.thermal))),
        fact("Loaded", loaded),
        speed ? fact("Measured speed", speed) : null,
      ),
    );
  }

  /** The first-launch speed test while it runs, then the measured speed of the loaded (or default) model. */
  private speedFact(s: Status): HTMLElement | null {
    if (this.store.speedTest === "running") return h("span", { class: "muted", text: "Measuring..." });
    const id = s.loaded_model ?? s.default_model?.model_id;
    const row = id ? this.store.models.find((m) => m.id === id) : undefined;
    if (!row || !row.speed_measured || row.est_tokens_per_sec === null) return null;
    return h("span", { title: `Writing speed of ${row.name}, measured on this ${MACHINE}`, text: fmtTps(row.est_tokens_per_sec) });
  }
}

function fact(label: string, value: string | Node): HTMLElement[] {
  return [h("dt", { text: label }), h("dd", null, value)];
}

function heatClass(t: ThermalState): string {
  return t === "nominal" ? "ok" : t === "fair" ? "warm" : "hot";
}
