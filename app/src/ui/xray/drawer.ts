// The X-ray drawer: five tabs that show how one answer came about, from the
// app's decisions down to the model's insides. One drawer at a time.

import { h, setChildren, trapFocus } from "../dom";
import { icon } from "../icons";
import type { AssistantMessage } from "../state";
import { announce } from "../toast";
import { brainTab } from "./brain";
import { decidedTab } from "./decided";
import type { TabCtx, TabId, TabView, XrayHost } from "./host";
import { shownIndex, versionCount, versionName, versionOf } from "./model";
import { thinkingTab } from "./thinking";
import { toldTab } from "./told";
import { wordsTab } from "./words";
import "../../styles/xray.css";

const TABS: { id: TabId; label: string; render: (ctx: TabCtx) => TabView }[] = [
  { id: "decided", label: "How it decided", render: decidedTab },
  { id: "told", label: "What it was told", render: toldTab },
  { id: "thinking", label: "Its thinking", render: thinkingTab },
  { id: "words", label: "Word by word", render: wordsTab },
  { id: "brain", label: "Brain scan", render: brainTab },
];

/** Refresh delay when no animation frame comes (the window is hidden or covered). */
const HIDDEN_FLUSH_MS = 250;

/** The tab the drawer opens on: the last one used in this session. */
let lastTab: TabId = "decided";
let current: XrayDrawer | null = null;

/** The answer the drawer showed last: the same answer reopens on its last tab, a new one on "How it decided". */
let lastMsgId: string | null = null;

/** Opens the X-ray for `msg` (closing any other). */
export function openXray(msg: AssistantMessage, host: XrayHost, opts: { tab?: TabId; returnFocus?: HTMLElement | null } = {}): void {
  current?.close(false);
  const tab = opts.tab ?? (msg.id === lastMsgId ? lastTab : "decided");
  lastMsgId = msg.id;
  current = new XrayDrawer(msg, host, tab, opts.returnFocus ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null));
}

/** Closes the drawer, if open. */
export function closeXray(): void {
  current?.close(false);
}

/** True when the drawer is open (for `msg`, when given). */
export function xrayOpen(msg?: AssistantMessage): boolean {
  return !!current && (!msg || current.msg === msg);
}

/** The message changed (a rewrite streamed, a version finished): refreshes the open drawer. */
export function xrayChanged(msg: AssistantMessage): void {
  if (current?.msg === msg) current.changed();
}

class XrayDrawer {
  private overlay: HTMLElement;
  private panel: HTMLElement;
  private sub = h("p", { class: "xr-sub" });
  private versionsEl = h("div", { class: "xr-versions-bar" });
  private tabButtons = new Map<TabId, HTMLButtonElement>();
  private tabPanel = h("div", { class: "xr-tabpanel", role: "tabpanel", tabindex: "0", id: "xr-tabpanel" });
  private body: HTMLElement;
  private view: TabView | null = null;
  private versionIdx: number;
  private untrap: () => void;
  private frame = 0;
  private timer = 0;
  private versionsKey = "";
  private statusKey = "";

  constructor(
    readonly msg: AssistantMessage,
    private host: XrayHost,
    private tab: TabId,
    private returnFocus: HTMLElement | null,
  ) {
    this.versionIdx = shownIndex(msg);
    const closeBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "Close the X-ray", onclick: () => this.close() }, icon("close", 18));
    const tablist = h("div", { class: "xr-tabs", role: "tablist", "aria-label": "X-ray views" });
    for (const t of TABS) {
      const b = h("button", { class: "xr-tab", type: "button", role: "tab", id: `xr-tab-${t.id}`, "aria-controls": "xr-tabpanel", "aria-selected": "false", tabindex: "-1", text: t.label });
      b.addEventListener("click", () => this.select(t.id));
      this.tabButtons.set(t.id, b);
      tablist.append(b);
    }
    tablist.addEventListener("keydown", (e) => this.onTabKey(e));
    this.body = h("div", { class: "drawer-body xr-body" }, this.tabPanel);
    this.panel = h(
      "div",
      { class: "drawer xr-drawer", role: "dialog", "aria-modal": "true", "aria-labelledby": "xr-title", "aria-describedby": "xr-sub" },
      h("div", { class: "drawer-head xr-head-bar" }, h("div", { class: "xr-titles" }, h("h2", { id: "xr-title", class: "drawer-title", text: "X-ray of this answer" }), this.sub), closeBtn),
      this.versionsEl,
      tablist,
      this.body,
    );
    this.sub.id = "xr-sub";
    this.panel.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !e.defaultPrevented) {
        e.preventDefault();
        this.close();
      }
    });
    this.overlay = h("div", { class: "overlay drawer-overlay xr-overlay" }, this.panel);
    this.overlay.addEventListener("mousedown", (e) => {
      if (e.target === this.overlay) this.close();
    });
    document.body.appendChild(this.overlay);
    this.untrap = trapFocus(this.panel);
    this.renderHead();
    this.select(tab, null, false);
    this.tabButtons.get(tab)?.focus();
  }

  private ctx(word: number | null): TabCtx {
    return {
      msg: this.msg,
      version: versionOf(this.msg, this.versionIdx),
      host: this.host,
      word,
      goTo: (tab, w) => this.select(tab, w ?? null, true),
      selectVersion: (i) => {
        this.versionIdx = i;
        this.renderHead();
        this.select(this.tab, null, false);
        announce(`Looking at the ${versionName(i).toLowerCase()}`);
      },
    };
  }

  private renderHead(): void {
    const v = versionOf(this.msg, this.versionIdx);
    const name = v.reply?.model_name ?? v.trace?.engine.model_name ?? this.msg.reply?.model_name ?? (this.msg.decision ? this.host.modelName(this.msg.decision.pick.model_id) : "");
    const when = new Date(v.branch ? v.branch.time : this.msg.time).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
    this.sub.textContent = [name ? `Written by ${name}` : "", when, versionCount(this.msg) > 1 ? versionName(this.versionIdx) : ""].filter(Boolean).join(" · ");
    const n = versionCount(this.msg);
    const key = `${n}|${this.versionIdx}|${shownIndex(this.msg)}|${(this.msg.branches ?? []).map((b) => b.status).join(",")}`;
    if (key === this.versionsKey) return;
    this.versionsKey = key;
    this.versionsEl.hidden = n < 2;
    if (n < 2) {
      this.versionsEl.replaceChildren();
      return;
    }
    const buttons: HTMLElement[] = [];
    for (let i = 0; i < n; i++) {
      const vi = versionOf(this.msg, i);
      const extra = vi.status === "streaming" ? " (writing)" : vi.status === "cancelled" ? " (stopped)" : vi.status === "error" ? " (failed)" : "";
      buttons.push(
        h(
          "button",
          {
            class: "xr-seg-btn",
            type: "button",
            "aria-pressed": i === this.versionIdx ? "true" : "false",
            title: i === shownIndex(this.msg) ? "This version is shown in the chat" : null,
            onclick: () => this.ctx(null).selectVersion(i),
          },
          versionName(i) + extra,
          i === shownIndex(this.msg) ? h("span", { class: "xr-in-chat", "aria-label": ", shown in the chat", text: " (in chat)" }) : null,
        ),
      );
    }
    setChildren(this.versionsEl, h("span", { class: "xr-versions-label", text: "Looking at" }), h("div", { class: "xr-seg", role: "group", "aria-label": "Version of the answer to look at" }, buttons));
  }

  private select(tab: TabId, word: number | null = null, focusPanel = false): void {
    this.view?.cleanup?.();
    this.tab = tab;
    lastTab = tab;
    for (const [id, b] of this.tabButtons) {
      const on = id === tab;
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
      b.classList.toggle("active", on);
    }
    this.tabPanel.setAttribute("aria-labelledby", `xr-tab-${tab}`);
    const def = TABS.find((t) => t.id === tab)!;
    this.view = def.render(this.ctx(word));
    this.statusKey = this.versionStatus();
    setChildren(this.tabPanel, this.view.el);
    this.body.scrollTop = 0;
    if (focusPanel) this.tabButtons.get(tab)?.focus();
  }

  private onTabKey(e: KeyboardEvent): void {
    const ids = TABS.map((t) => t.id);
    let i = ids.indexOf(this.tab);
    if (e.key === "ArrowRight") i = (i + 1) % ids.length;
    else if (e.key === "ArrowLeft") i = (i - 1 + ids.length) % ids.length;
    else if (e.key === "Home") i = 0;
    else if (e.key === "End") i = ids.length - 1;
    else return;
    e.preventDefault();
    this.select(ids[i]!);
    this.tabButtons.get(ids[i]!)?.focus();
  }

  private versionStatus(): string {
    return `${this.versionIdx}|${versionOf(this.msg, this.versionIdx).status}`;
  }

  /** Batches refreshes to one per frame while a rewrite streams. */
  changed(): void {
    if (this.frame || this.timer) return;
    const flush = (): void => {
      cancelAnimationFrame(this.frame);
      clearTimeout(this.timer);
      this.frame = 0;
      this.timer = 0;
      this.refresh();
    };
    this.frame = requestAnimationFrame(flush);
    // A hidden or covered window gets no animation frames; the timer keeps the drawer current anyway.
    this.timer = window.setTimeout(flush, HIDDEN_FLUSH_MS);
  }

  private refresh(): void {
    if (!this.overlay.isConnected) return;
    if (this.versionIdx >= versionCount(this.msg)) this.versionIdx = 0;
    this.renderHead();
    if (this.view?.update) {
      this.view.update();
    } else if (this.versionStatus() !== this.statusKey) {
      // The version finished: redraw the tab, keeping focus where it was when that control survives.
      const keep = document.activeElement;
      this.select(this.tab);
      if (keep instanceof HTMLElement && document.contains(keep)) keep.focus();
    }
  }

  close(restore = true): void {
    if (current === this) current = null;
    cancelAnimationFrame(this.frame);
    clearTimeout(this.timer);
    this.view?.cleanup?.();
    this.view = null;
    this.untrap();
    this.overlay.remove();
    if (restore && this.returnFocus && document.contains(this.returnFocus)) this.returnFocus.focus();
  }
}
