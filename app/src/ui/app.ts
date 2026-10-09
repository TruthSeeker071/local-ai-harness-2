// The app shell: boots the backend, shows the first-run screen or the chat
// (sidebar, chat column, settings drawer), wires keyboard shortcuts and file
// drops, and runs the E2E flow from get_e2e_config.

import type { Backend, E2eConfig } from "../backend";
import { ChatController, type Finished } from "./chat/controller";
import { ChatView } from "./chat/view";
import { h, setChildren } from "./dom";
import { icon } from "./icons";
import { PermissionDialog } from "./permission";
import { SettingsDrawer } from "./settings";
import { SetupView } from "./setup";
import { Sidebar } from "./sidebar";
import { Store, Streams } from "./state";
import { toast } from "./toast";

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
    setChildren(this.root, h("div", { class: "boot", role: "status" }, h("span", { class: "spinner" }), h("span", { text: "Checking this Mac..." })));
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
      if (this.e2e.autosend) await this.finishE2e({ ok: false, error: message });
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
        if (this.e2e.autosend) void this.finishE2e({ ok: false, error: `setup failed: ${message}` });
      },
    });
    setChildren(this.root, setup.el);
    // The E2E run (LAH_E2E_AUTOSEND) consents to the first-run download by itself.
    if (this.e2e.autosend) void setup.start();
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
    const menu = h("button", { class: "icon-btn menu-btn", type: "button", "aria-label": "Show chats", "aria-expanded": "false", onclick: () => this.toggleSidebar() }, icon("menu", 18));
    const settingsBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "Settings", title: "Settings (Command ,)", onclick: () => this.settings.open() }, icon("sliders", 18));
    const title = h("div", { class: "topbar-title" });
    const sidebar = new Sidebar(this.store, this.chat, {
      picked: () => this.toggleSidebar(false),
    });
    const scrim = h("div", { class: "sidebar-scrim", onclick: () => this.toggleSidebar(false) });
    this.shell = h(
      "div",
      { class: "shell" },
      sidebar.el,
      scrim,
      h("main", { class: "main" }, h("header", { class: "topbar" }, menu, title, settingsBtn), view.el),
    );
    setChildren(this.root, this.shell);
    const renderTitle = () => {
      title.textContent = this.store.current?.title || "New chat";
    };
    this.store.on("current", renderTitle);
    this.store.on("conversations", renderTitle);
    renderTitle();

    document.addEventListener("keydown", (e) => this.onKey(e));
    await this.backend.onFileDrop({
      hover: (active) => view.setDropHover(active),
      drop: (paths) => void view.composer.addPaths(paths),
    });
    setInterval(() => {
      if (this.store.busyIn === null && !document.hidden) void this.chat.refreshStatus();
    }, STATUS_EVERY_MS);

    await this.chat.loadList();
    this.chat.newChat();
    if (this.e2e.autosend) await this.runE2e(this.e2e.autosend, view);
    else view.composer.focus();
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
      this.view?.composer.focus();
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
    this.chat.newChat();
    view.composer.setText(text);
    await view.composer.submit();
    await this.finishE2e(await result);
  }

  private async finishE2e(f: Finished): Promise<void> {
    let payload: object;
    if (f.ok) {
      const status = await this.backend.getStatus().catch(() => this.store.status);
      payload = { ok: true, reply: f.reply, decision: f.decision, status };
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
