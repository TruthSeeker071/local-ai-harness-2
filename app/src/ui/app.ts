// The app shell: boots the backend, shows the first-run screen or the
// version 2 shell (navigation sidebar, the chat and the other screens, version
// 1's settings drawer), wires keyboard shortcuts and file drops, and runs the
// E2E flow from get_e2e_config.

import type { Backend, E2eConfig } from "../backend";
import type { Trace } from "../backend/v2types";
import { assistantsView } from "./assistants";
import { brainView } from "./brain";
import { ChatController, type Finished } from "./chat/controller";
import { ChatView } from "./chat/view";
import { compareView } from "./compare";
import { controlsView } from "./controls";
import { hub } from "./controls/store";
import { h, setChildren } from "./dom";
import { e2eXray } from "./e2e";
import { historyView } from "./history";
import { icon } from "./icons";
import { PermissionDialog } from "./permission";
import { modelsManager } from "./models/manager";
import { SettingsDrawer } from "./settings";
import { SetupView } from "./setup";
import { Sidebar, type NavItem } from "./sidebar";
import { Store, Streams } from "./state";
import { toast } from "./toast";
import { vicon } from "./views/icons";
import type { View, ViewId } from "./views/registry";
import { shell } from "./views/shell";
import { MACHINE, MOD_KEY } from "./machine";

/** The chat is built by the app itself; the other screens mount from their modules. */
const CHAT_ITEM: NavItem = { id: "chat", title: "Chat", blurb: "Talk with the AI. Everything stays on this " + MACHINE + "." };
const SCREENS: View[] = [assistantsView, controlsView, brainView, compareView, historyView];
const NAV: NavItem[] = [CHAT_ITEM, ...SCREENS.map((v) => ({ id: v.id, title: v.title, blurb: v.blurb }))];

/** How often the machine card refreshes (power, heat) while idle. */
const STATUS_EVERY_MS = 60_000;
/** Wait after setup before the first speed test, so a message sent at once goes first. */
const SPEED_TEST_DELAY_MS = 1_500;

/** The whole application. */
export class App {
  private store = new Store();
  private streams = new Streams();
  private permissions: PermissionDialog;
  private chat: ChatController;
  private view: ChatView | null = null;
  private settings: SettingsDrawer;
  private shell: HTMLElement | null = null;
  private sidebar: Sidebar | null = null;
  private screenHost = h("div", { class: "screen-host", hidden: true });
  private unmount: (() => void) | null = null;
  private viewId: ViewId = "chat";
  private titleEl = h("div", { class: "topbar-title" });
  private e2e: E2eConfig = { autosend: null, exit_after: false };

  constructor(
    private root: HTMLElement,
    private backend: Backend,
  ) {
    this.permissions = new PermissionDialog(backend);
    this.chat = new ChatController(backend, this.store, this.streams, this.permissions);
    this.settings = new SettingsDrawer(backend, this.store, {
      saved: () => this.view?.settingsChanged(),
      isBusy: () => this.store.busyIn !== null,
    });
  }

  /** Loads the status and shows the right screen. */
  async start(): Promise<void> {
    hub.attach(this.backend);
    modelsManager.attach(this.backend);
    shell.store = this.store;
    shell.openSettings = () => this.settings.open();
    shell.go = (id) => this.go(id);
    shell.dirty = (id, on) => this.sidebar?.setUnsaved(id, on);
    if (this.backend.kind === "mock") {
      // Browser demo only: lets a tester drive the mock from the console.
      (window as unknown as Record<string, unknown>).__lah2 = { backend: this.backend, hub, go: (id: ViewId) => this.go(id) };
    }
    setChildren(this.root, h("div", { class: "boot", role: "status" }, h("span", { class: "spinner" }), h("span", { text: "Checking this " + MACHINE + "..." })));
    try {
      await this.streams.attach(this.backend);
      this.e2e = await this.backend.getE2eConfig().catch(() => ({ autosend: null, exit_after: false }));
      const [status, settings, models] = await Promise.all([
        this.backend.getStatus(),
        this.backend.getSettings(),
        this.backend.listModels().catch(() => []),
      ]);
      this.store.status = status;
      this.store.settings = settings;
      this.store.models = models;
    } catch (e) {
      const message = errText(e);
      this.showFatal(message);
      if (this.e2e.autosend || this.e2e.drive) await this.finishE2e({ ok: false, error: message });
      return;
    }
    if (this.store.status!.setup_needed) this.showSetup();
    else await this.showChat();
  }

  private showFatal(message: string): void {
    setChildren(
      this.root,
      h(
        "main",
        { class: "setup" },
        h(
          "div",
          { class: "card setup-card" },
          h("h1", { class: "setup-title", text: "The app could not start" }),
          h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: message })),
          h("div", { class: "setup-actions" }, h("button", { class: "btn primary", type: "button", onclick: () => void this.start() }, "Try again")),
        ),
      ),
    );
  }

  private showSetup(): void {
    const setup = new SetupView(this.backend, this.streams, this.store.status!, this.store.models, {
      done: () => {
        void (async () => {
          await this.chat.refreshStatus();
          await this.chat.refreshModels();
          this.measureSpeedOnce();
          await this.showChat();
        })();
      },
      failed: (message) => {
        if (this.e2e.autosend || this.e2e.drive) void this.finishE2e({ ok: false, error: `setup failed: ${message}` });
      },
    });
    setChildren(this.root, setup.el);
    // The E2E run (LAH_E2E_AUTOSEND) consents to the first-run download by itself.
    if (this.e2e.autosend || this.e2e.drive) void setup.start();
  }

  /**
   * First launch: one short speed test once nothing is running, so the picker
   * uses this Mac's measured speed from then on. It never blocks the chat; the
   * machine card shows it. Answers measure speed too, so a failure is only logged.
   */
  private measureSpeedOnce(): void {
    const start = (): void => {
      if (this.store.speedTest !== null) return;
      if (this.store.busyIn !== null) {
        const off = this.store.on("busy", () => {
          if (this.store.busyIn !== null) return;
          off();
          start();
        });
        return;
      }
      void this.runSpeedTest();
    };
    setTimeout(start, SPEED_TEST_DELAY_MS);
  }

  private async runSpeedTest(): Promise<void> {
    this.store.speedTest = "running";
    this.store.emit("speed");
    try {
      await this.backend.runSpeedTest();
      this.store.speedTest = "done";
    } catch (e) {
      console.warn(`First-launch speed test failed: ${errText(e)}`);
      this.store.speedTest = "failed";
    }
    await this.chat.refreshModels();
    await this.chat.refreshStatus();
    this.store.emit("speed");
  }

  private async showChat(): Promise<void> {
    const view = new ChatView(this.backend, this.store, this.chat);
    this.view = view;
    const menu = h("button", { class: "icon-btn menu-btn", type: "button", "aria-label": "Show navigation", "aria-expanded": "false", onclick: () => this.toggleSidebar() }, icon("menu", 18));
    const settingsBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "App settings", title: "App settings (" + MOD_KEY + " ,)", onclick: () => this.settings.open() }, vicon("gear", 18));
    const sidebar = new Sidebar(
      this.store,
      this.chat,
      {
        picked: () => this.toggleSidebar(false),
        go: (id) => this.go(id),
        openSettings: () => this.settings.open(),
      },
      NAV,
    );
    this.sidebar = sidebar;
    const scrim = h("div", { class: "sidebar-scrim", onclick: () => this.toggleSidebar(false) });
    this.shell = h(
      "div",
      { class: "shell" },
      sidebar.el,
      scrim,
      h("main", { class: "main", id: "main" }, h("header", { class: "topbar" }, menu, this.titleEl, settingsBtn), view.el, this.screenHost),
    );
    setChildren(this.root, this.shell);
    this.store.on("current", () => this.renderTitle());
    this.store.on("conversations", () => this.renderTitle());
    this.renderTitle();
    void hub.load().catch((e: unknown) => console.warn(`Could not load the controls: ${errText(e)}`));

    document.addEventListener("keydown", (e) => this.onKey(e));
    // A link or typed address like "#history" opens that screen.
    window.addEventListener("hashchange", () => {
      const id = (location.hash.slice(1) || "chat") as ViewId;
      if (NAV.some((v) => v.id === id)) this.go(id);
    });
    await this.backend.onFileDrop({
      hover: (active) => {
        if (this.viewId === "chat") view.setDropHover(active);
      },
      drop: (paths) => {
        this.go("chat");
        void view.composer.addPaths(paths);
      },
    });
    setInterval(() => {
      if (this.store.busyIn === null && !document.hidden) void this.chat.refreshStatus();
    }, STATUS_EVERY_MS);

    await this.chat.loadList();
    this.chat.newChat();
    if (this.e2e.drive) {
      // Loaded only for the click-through check, so normal runs never load the driver.
      const { runDrive } = await import("./e2e-drive");
      await runDrive({ backend: this.backend, quit: this.e2e.exit_after });
      return;
    }
    if (this.e2e.autosend) {
      await this.runE2e(this.e2e.autosend, view);
      return;
    }
    const wanted = location.hash.slice(1) as ViewId;
    if (NAV.some((v) => v.id === wanted) && wanted !== "chat") this.go(wanted, false);
    else view.composer.focus();
  }

  private renderTitle(): void {
    this.titleEl.textContent = this.viewId === "chat" ? this.store.current?.title || "New chat" : (NAV.find((v) => v.id === this.viewId)?.title ?? "");
  }

  /** Shows a screen. The chat stays alive underneath, so an answer keeps streaming. */
  private go(id: ViewId, focus = true): void {
    if (!this.view || !this.sidebar) return;
    if (id === this.viewId && (id === "chat" || this.unmount)) return;
    this.unmount?.();
    this.unmount = null;
    this.screenHost.replaceChildren();
    this.viewId = id;
    const chatEl = this.view.el;
    if (id === "chat") {
      this.screenHost.hidden = true;
      chatEl.hidden = false;
      if (focus) this.view.composer.focus();
    } else {
      chatEl.hidden = true;
      this.screenHost.hidden = false;
      const screen = SCREENS.find((v) => v.id === id)!;
      const root = h("div", { class: "view-root", "data-view": id });
      this.screenHost.append(root);
      this.screenHost.scrollTop = 0;
      try {
        this.unmount = screen.mount(root, this.backend);
      } catch (e) {
        setChildren(root, h("p", { class: "msg-error", role: "alert" }, icon("alert", 16), h("span", { text: `This screen could not open: ${errText(e)}` })));
        this.unmount = () => undefined;
      }
      if (focus) {
        // Screen readers hear the new screen's title; keyboard users start at the top.
        this.screenHost.setAttribute("tabindex", "-1");
        this.screenHost.focus({ preventScroll: true });
      }
    }
    this.sidebar.setView(id);
    this.renderTitle();
    try {
      history.replaceState(null, "", id === "chat" ? location.pathname + location.search : `#${id}`);
    } catch {
      // Not allowed here: the screen still changes.
    }
  }

  private toggleSidebar(force?: boolean): void {
    if (!this.shell) return;
    const open = force ?? !this.shell.classList.contains("sidebar-open");
    this.shell.classList.toggle("sidebar-open", open);
    this.shell.querySelector(".menu-btn")?.setAttribute("aria-expanded", String(open));
    if (open) this.shell.querySelector<HTMLElement>(".sidebar .new-chat")?.focus();
  }

  private onKey(e: KeyboardEvent): void {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "n") {
      e.preventDefault();
      this.chat.newChat();
      this.go("chat");
      this.view?.composer.focus();
    } else if (mod && !e.shiftKey && !e.altKey && /^[1-6]$/.test(e.key)) {
      e.preventDefault();
      this.go(NAV[Number(e.key) - 1]!.id);
    } else if (mod && e.key === ",") {
      e.preventDefault();
      this.settings.open();
    } else if (e.key === "Escape" && this.shell?.classList.contains("sidebar-open")) {
      this.toggleSidebar(false);
    }
  }

  /** E2E: new chat, send the text through the composer, write the result, maybe quit. */
  private async runE2e(text: string, view: ChatView): Promise<void> {
    const result = new Promise<Finished>((resolve) => {
      const off = this.chat.finished.on((f) => {
        off();
        resolve(f);
      });
    });
    // The X-ray as it arrives over the event bridge (not the stored copy), so the
    // result proves the trace and its steps reached the UI.
    let trace: Trace | null = null;
    let steps = 0;
    const stop = await this.backend
      .onEvent((env) => {
        const ev = env.event as { type: string; trace?: Trace };
        if (ev.type === "step") steps++;
        else if (ev.type === "trace" && ev.trace) trace = ev.trace;
      })
      .catch(() => () => undefined);
    this.chat.newChat();
    this.go("chat", false);
    view.composer.setText(text);
    await view.composer.submit();
    const finished = await result;
    stop();
    await this.finishE2e(finished, e2eXray(trace, steps));
  }

  private async finishE2e(f: Finished, xray: object | null = null): Promise<void> {
    let payload: object;
    if (f.ok) {
      const status = await this.backend.getStatus().catch(() => this.store.status);
      payload = { ok: true, reply: f.reply, decision: f.decision, status, xray };
    } else {
      payload = { ok: false, error: f.error };
    }
    try {
      await this.backend.writeE2eResult(payload);
    } catch (e) {
      toast(`Could not write the E2E result: ${errText(e)}`, "error");
    }
    if (this.e2e.exit_after) setTimeout(() => void this.backend.quitApp(), 3000);
  }
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}
