// The settings drawer: helper teams, shared folders, router choice, MCP
// servers (JSON with validation), show reasoning, the models on this Mac and a
// speed test. Changes are a draft until "Save", because saving re-opens the harness.

import type { Backend, McpServerConfig, ModelRow, RouterChoice, RouterStatus, Settings } from "../backend";
import { h, setChildren, trapFocus } from "./dom";
import { fitLabel, fmtBytes, fmtTps } from "./format";
import { icon } from "./icons";
import { addModelButton } from "./models/add";
import { downloadBlock } from "./models/get";
import { manageModel } from "./models/manage";
import { modelsManager } from "./models/manager";
import type { Store } from "./state";
import { toast } from "./toast";
import { MACHINE } from "./machine";

const ROUTERS: { value: RouterChoice; label: string; help: string }[] = [
  { value: "off", label: "Simple rules", help: "Fastest. Reads the message for clear signs (code, images, long files) and nothing more." },
  { value: "loaded_model", label: "The loaded model", help: "When a message is unclear, the model already in memory decides. No extra download." },
  {
    value: "arch_router",
    label: "Arch-Router",
    help: "A small dedicated router model (about 1 GB). Commercial use needs a commercial license from DigitalOcean.",
  },
  { value: "apple_foundation", label: "Apple on-device model", help: "Uses Apple's built-in model. Needs Apple Intelligence turned on in System Settings." },
];

/** Validates the MCP servers JSON. Returns the parsed list or an error sentence. */
export function parseMcp(text: string): { ok: true; servers: McpServerConfig[] } | { ok: false; error: string } {
  const src = text.trim();
  if (src === "") return { ok: true, servers: [] };
  let raw: unknown;
  try {
    raw = JSON.parse(src);
  } catch (e) {
    return { ok: false, error: `Not valid JSON: ${e instanceof Error ? e.message : String(e)}` };
  }
  if (!Array.isArray(raw)) return { ok: false, error: "Use a list: [ { \"name\": ..., \"command\": ... } ]" };
  const servers: McpServerConfig[] = [];
  const names = new Set<string>();
  for (let i = 0; i < raw.length; i++) {
    const s = raw[i] as Record<string, unknown> | null;
    const at = `Server ${i + 1}`;
    if (!s || typeof s !== "object" || Array.isArray(s)) return { ok: false, error: `${at} must be an object.` };
    if (typeof s.name !== "string" || !s.name.trim()) return { ok: false, error: `${at} needs a "name".` };
    if (names.has(s.name)) return { ok: false, error: `Two servers are named "${s.name}".` };
    names.add(s.name);
    if (typeof s.command !== "string" || !s.command.trim()) return { ok: false, error: `${at} ("${s.name}") needs a "command".` };
    const args = s.args ?? [];
    if (!Array.isArray(args) || !args.every((a) => typeof a === "string")) return { ok: false, error: `"args" of "${s.name}" must be a list of strings.` };
    const env = s.env ?? {};
    if (typeof env !== "object" || env === null || Array.isArray(env) || !Object.values(env).every((v) => typeof v === "string")) {
      return { ok: false, error: `"env" of "${s.name}" must map names to strings.` };
    }
    const extra = Object.keys(s).filter((k) => !["name", "command", "args", "env"].includes(k));
    if (extra.length) return { ok: false, error: `Unknown field "${extra[0]}" in "${s.name}".` };
    servers.push({ name: s.name, command: s.command, args: args as string[], env: env as Record<string, string> });
  }
  return { ok: true, servers };
}

/** What the drawer reports back to the app. */
export interface SettingsHost {
  /** Called after settings were saved. */
  saved(settings: Settings): void;
  /** True while an answer or download runs (saving re-opens the harness, so it waits). */
  isBusy(): boolean;
}

/** The right-hand settings drawer. */
export class SettingsDrawer {
  private overlay: HTMLElement | null = null;
  private panel: HTMLElement | null = null;
  private untrap: (() => void) | null = null;
  private returnFocus: HTMLElement | null = null;
  private draft: Settings | null = null;
  private mcpText = "";
  private mcpError = "";
  private saving = false;
  private confirmRemove: string | null = null;
  private speed: { state: "idle" | "running" | "done" | "failed"; text: string } = { state: "idle", text: "" };
  private body = h("div", { class: "drawer-body" });
  private foot = h("div", { class: "drawer-foot" });
  private modelsEl = h("div", { class: "models" });
  private speedBox = h("div", { class: "speed-test" });
  /** get_router_status: null while checking, a string when the check failed. */
  private routerStatus: RouterStatus | string | null = null;
  private routerBox = h("div", { class: "radio-group", role: "radiogroup", "aria-label": "Sorting messages" });

  constructor(
    private backend: Backend,
    private store: Store,
    private host: SettingsHost,
  ) {
    store.on("models", () => this.renderModels());
  }

  /** True while the drawer is open. */
  isOpen(): boolean {
    return this.overlay !== null;
  }

  /** Opens the drawer with a fresh draft of the saved settings. */
  open(): void {
    if (this.overlay) return;
    this.returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.draft = structuredClone(this.store.settings);
    this.mcpText = this.draft.mcp_servers.length ? JSON.stringify(this.draft.mcp_servers, null, 2) : "";
    this.mcpError = "";
    this.confirmRemove = null;
    const closeBtn = h("button", { class: "icon-btn", type: "button", "aria-label": "Close settings", onclick: () => this.close() }, icon("close", 18));
    this.panel = h(
      "div",
      { class: "drawer", role: "dialog", "aria-modal": "true", "aria-labelledby": "settings-title" },
      h("div", { class: "drawer-head" }, h("h2", { id: "settings-title", class: "drawer-title", text: "Settings" }), closeBtn),
      this.body,
      this.foot,
    );
    this.panel.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        this.close();
      }
    });
    this.overlay = h("div", { class: "overlay drawer-overlay" }, this.panel);
    this.overlay.addEventListener("mousedown", (e) => {
      if (e.target === this.overlay) this.close();
    });
    document.body.appendChild(this.overlay);
    this.untrap = trapFocus(this.panel);
    this.render();
    closeBtn.focus();
    void this.loadModels();
    void this.loadRouterStatus();
  }

  /** Closes the drawer; unsaved changes are dropped. */
  close(): void {
    if (!this.overlay) return;
    this.untrap?.();
    this.untrap = null;
    this.overlay.remove();
    this.overlay = null;
    this.panel = null;
    this.draft = null;
    if (this.returnFocus && document.contains(this.returnFocus)) this.returnFocus.focus();
    this.returnFocus = null;
  }

  private async loadModels(): Promise<void> {
    try {
      await modelsManager.refreshModels();
    } catch (e) {
      toast(`Could not list the models: ${errText(e)}`, "error");
    }
  }

  private async loadRouterStatus(): Promise<void> {
    this.routerStatus = null;
    try {
      this.routerStatus = await this.backend.getRouterStatus();
    } catch (e) {
      this.routerStatus = errText(e);
    }
    if (this.draft) this.renderRouter();
  }

  private dirty(): boolean {
    if (!this.draft) return false;
    const parsed = parseMcp(this.mcpText);
    const draft = parsed.ok ? { ...this.draft, mcp_servers: parsed.servers } : this.draft;
    return JSON.stringify(draft) !== JSON.stringify(this.store.settings) || !parsed.ok;
  }

  private render(): void {
    const d = this.draft;
    if (!d) return;
    setChildren(
      this.body,
      this.section(
        "Helper teams",
        "For big tasks, a lead model can split the work and hand the parts to helper models.",
        toggle("agents", "Use helper teams when a task needs them", d.agents_enabled, (v) => {
          d.agents_enabled = v;
          this.renderFoot();
        }),
      ),
      this.section("Shared folders", "Helpers can read and write files only inside these folders. Risky actions always ask first.", this.foldersEl()),
      this.section("Sorting messages", "How the app decides what kind of message it is (everyday chat, coding, images and so on), so it can pick a model that is good at it.", this.routerEl()),
      this.section("Tool servers (advanced)", "Extra tools for helpers. If you already use MCP tool servers, paste their list here (JSON format). Leave it empty otherwise.", this.mcpEl()),
      this.section(
        "Think first",
        "Some models can write notes to themselves before they answer.",
        toggle("reasoning", "Show those notes under answers", d.show_reasoning, (v) => {
          d.show_reasoning = v;
          this.renderFoot();
        }),
      ),
      this.section("Models on this " + MACHINE, "The app picks among these for every message. Downloads happen only when you agree.", h("p", { class: "model-add-line" }, addModelButton(this.backend), h("span", { class: "muted small", text: "A model file you already have, or a Hugging Face link." })), this.modelsEl, this.speedEl()),
    );
    this.renderModels();
    this.renderFoot();
  }

  private section(title: string, help: string, ...body: Node[]): HTMLElement {
    return h("section", { class: "set-section" }, h("h3", { class: "set-title", text: title }), h("p", { class: "set-help", text: help }), ...body);
  }

  private foldersEl(): HTMLElement {
    const d = this.draft!;
    const list = h(
      "ul",
      { class: "folder-list" },
      d.workspace_roots.length === 0
        ? h("li", { class: "muted small", text: "No folders yet. Helpers can still fetch web pages and use tool servers." })
        : d.workspace_roots.map((root, i) =>
            h(
              "li",
              { class: "folder-row" },
              icon("folder", 16),
              h("span", { class: "folder-path", title: root, text: root }),
              h(
                "button",
                {
                  class: "icon-btn",
                  type: "button",
                  "aria-label": `Remove ${root}`,
                  title: "Remove",
                  onclick: () => {
                    d.workspace_roots.splice(i, 1);
                    this.render();
                  },
                },
                icon("close", 14),
              ),
            ),
          ),
    );
    const add = h(
      "button",
      {
        class: "btn small",
        type: "button",
        onclick: async () => {
          try {
            const path = await this.backend.pickFolder();
            if (path && !d.workspace_roots.includes(path)) {
              d.workspace_roots.push(path);
              this.render();
            }
          } catch (e) {
            toast(`Could not open the folder picker: ${errText(e)}`, "error");
          }
        },
      },
      icon("plus", 14),
      "Add folder",
    );
    return h("div", null, list, add);
  }

  private routerEl(): HTMLElement {
    this.renderRouter();
    return this.routerBox;
  }

  private renderRouter(): void {
    const d = this.draft!;
    setChildren(
      this.routerBox,
      ROUTERS.filter((r) => r.value !== "apple_foundation" || MACHINE === "Mac" || d.router === r.value).map((r) => {
        const id = `router-${r.value}`;
        const input = h("input", { type: "radio", name: "router", id, value: r.value, checked: d.router === r.value });
        input.addEventListener("change", () => {
          if (input.checked) {
            d.router = r.value;
            this.renderFoot();
          }
        });
        return h(
          "label",
          { class: "radio-row", for: id },
          input,
          h("span", { class: "radio-text" }, h("span", { class: "radio-label", text: r.label }), h("span", { class: "radio-help", text: r.help }), this.routerStatusEl(r.value)),
        );
      }),
    );
  }

  /** Availability line under the Apple and Arch-Router choices. */
  private routerStatusEl(choice: RouterChoice): HTMLElement | null {
    if (choice !== "apple_foundation" && choice !== "arch_router") return null;
    const st = this.routerStatus;
    if (st === null) return h("span", { class: "radio-status", text: "Checking..." });
    if (typeof st === "string") return h("span", { class: "radio-status warn", text: `Could not check: ${st}` });
    if (choice === "apple_foundation") {
      const a = st.apple;
      const text = a.available ? (a.reason ? `Available: ${a.reason}` : "Available") : `Not available: ${a.reason}`;
      return h("span", { class: `radio-status ${a.available ? "ok" : "warn"}`, text });
    }
    const r = st.arch_router;
    const lic = r.license;
    return h(
      "span",
      { class: `radio-status ${r.installed ? "ok" : "warn"}` },
      r.installed ? "Installed." : "Not installed.",
      lic ? [" License: ", h("button", { class: "link-btn", type: "button", onclick: () => void this.backend.openExternal(lic.url) }, lic.name)] : null,
    );
  }

  private mcpEl(): HTMLElement {
    const err = h("p", { class: "field-error", id: "mcp-error", role: "alert", text: this.mcpError, hidden: !this.mcpError });
    const ta = h("textarea", {
      class: "code-input",
      rows: "7",
      spellcheck: "false",
      "aria-label": "Tool servers as JSON",
      "aria-describedby": "mcp-error",
      placeholder: '[\n  {\n    "name": "files",\n    "command": "npx",\n    "args": ["-y", "@modelcontextprotocol/server-filesystem", "/Users/you/notes"],\n    "env": {}\n  }\n]',
      value: this.mcpText,
    });
    ta.addEventListener("input", () => {
      this.mcpText = ta.value;
      const parsed = parseMcp(ta.value);
      this.mcpError = parsed.ok ? "" : parsed.error;
      err.textContent = this.mcpError;
      err.hidden = !this.mcpError;
      ta.classList.toggle("invalid", !parsed.ok);
      ta.setAttribute("aria-invalid", parsed.ok ? "false" : "true");
      this.renderFoot();
    });
    return h("div", null, ta, err);
  }

  private speedEl(): HTMLElement {
    this.renderSpeed();
    return this.speedBox;
  }

  private renderSpeed(): void {
    const btn = h(
      "button",
      {
        class: "btn small",
        type: "button",
        disabled: this.speed.state === "running" || this.host.isBusy(),
        onclick: () => void this.runSpeedTest(),
      },
      "Run speed test",
    );
    setChildren(this.speedBox, btn, h("span", { class: `speed-result ${this.speed.state}`, role: "status", text: this.speed.text }));
  }

  private async runSpeedTest(): Promise<void> {
    this.speed = { state: "running", text: "Measuring. This takes a few seconds..." };
    this.renderSpeed();
    try {
      const s = await this.backend.runSpeedTest();
      this.speed = { state: "done", text: `Writes ${fmtTps(s.decode_tps)}, reads ${fmtTps(s.prompt_tps)} (${s.samples} run${s.samples === 1 ? "" : "s"}). The picker uses this from now on.` };
    } catch (e) {
      this.speed = { state: "failed", text: `The speed test failed: ${errText(e)}` };
    }
    this.renderSpeed();
    void this.loadModels();
  }

  private renderModels(): void {
    if (!this.panel) return;
    const rows = [...this.store.models].sort((a, b) => Number(b.installed) - Number(a.installed) || Number(b.is_default) - Number(a.is_default) || a.params_b - b.params_b);
    if (rows.length === 0) {
      setChildren(this.modelsEl, h("p", { class: "muted small", text: "Loading the model list..." }));
      return;
    }
    setChildren(this.modelsEl, h("ul", { class: "model-list" }, rows.map((m) => this.modelRow(m))));
  }

  private modelRow(m: ModelRow): HTMLElement {
    const tags = [
      m.installed ? h("span", { class: "tag installed", text: m.custom ? "On this " + MACHINE : "Installed" }) : null,
      m.custom ? h("span", { class: "tag mine", text: "Your model" }) : null,
      m.is_default ? h("span", { class: "tag default", text: "Default" }) : null,
      m.roles.includes("router") ? h("span", { class: "tag", text: "Router" }) : null,
    ];
    const facts = [fmtBytes(m.size_bytes), fitLabel(m.fit), m.est_tokens_per_sec ? `about ${fmtTps(m.est_tokens_per_sec)}` : ""].filter(Boolean).join(" · ");
    let action: HTMLElement | null = null;
    if (m.installed && m.installed_elsewhere) {
      action = h("span", { class: "small muted", text: `Shared from ${m.installed_elsewhere}. Remove it there if you no longer need it.` });
    } else if (m.installed && m.custom) {
      action = null;
    } else if (m.installed) {
      if (this.confirmRemove === m.id) {
        action = h(
          "div",
          { class: "model-confirm" },
          h("span", { class: "small", text: `Remove ${fmtBytes(m.size_bytes)}?` }),
          h("button", { class: "btn small danger", type: "button", onclick: () => void this.remove(m) }, "Remove"),
          h(
            "button",
            {
              class: "btn small",
              type: "button",
              onclick: () => {
                this.confirmRemove = null;
                this.renderModels();
                this.focusRow(m.id);
              },
            },
            "Cancel",
          ),
        );
      } else {
        action = h(
          "button",
          {
            class: "btn small",
            type: "button",
            "aria-label": `Remove ${m.name}`,
            disabled: this.host.isBusy(),
            onclick: () => {
              this.confirmRemove = m.id;
              this.renderModels();
              this.modelsEl.querySelector<HTMLButtonElement>(".model-confirm .danger")?.focus();
            },
          },
          icon("trash", 14),
          "Remove",
        );
      }
    }
    const cm = m.custom ? modelsManager.custom(m.id) : undefined;
    const extra = cm ? manageModel(this.backend, cm, m.installed) : !m.installed && m.can_download ? downloadBlock(m) : null;
    return h(
      "li",
      { class: `model-row${m.installed ? " is-installed" : ""}${extra ? " is-downloadable" : ""}`, "data-model-id": m.id },
      h(
        "div",
        { class: "model-main" },
        h("div", { class: "model-name" }, h("span", { text: m.name }), tags),
        h("div", { class: "model-facts muted small", text: `${[m.vendor, formatParams(m.params_b)].filter(Boolean).join(", ")} · ${facts}` }),
        m.unavailable_reason
          ? h("div", { class: "model-license small warn-text" }, icon("alert", 13), h("span", { text: m.unavailable_reason }))
          : null,
        !m.installed && m.can_download
          ? null
          : h(
              "div",
              { class: `model-license small${m.license.commercial_use ? "" : " warn-text"}` },
              m.license.commercial_use ? null : icon("alert", 13),
              h("span", { text: m.license.commercial_use ? m.license.name : `${m.license.name}, not for commercial use` }),
            ),
        extra,
      ),
      action,
    );
  }

  /** Focus the first button in a model's row (its Remove or Download), or the list. */
  private focusRow(id: string): void {
    const row = [...this.modelsEl.querySelectorAll<HTMLElement>("li.model-row")].find((li) => li.dataset.modelId === id);
    const target = row?.querySelector<HTMLElement>("button:not([disabled])") ?? this.modelsEl;
    if (target === this.modelsEl) this.modelsEl.tabIndex = -1;
    target.focus();
  }

  private async remove(m: ModelRow): Promise<void> {
    this.confirmRemove = null;
    try {
      await this.backend.removeModel(m.id);
      toast(`Removed ${m.name}.`);
    } catch (e) {
      toast(`Could not remove ${m.name}: ${errText(e)}`, "error");
    }
    await this.loadModels();
    // The pressed button is gone: keep keyboard focus on this model's row, inside the drawer.
    this.focusRow(m.id);
    try {
      this.store.status = await this.backend.getStatus();
      this.store.emit("status");
    } catch {
      // The sidebar keeps the last known status.
    }
  }

  private renderFoot(): void {
    const parsed = parseMcp(this.mcpText);
    const dirty = this.dirty();
    const busy = this.host.isBusy();
    const save = h(
      "button",
      { class: "btn primary", type: "button", disabled: !dirty || !parsed.ok || this.saving || busy, onclick: () => void this.save() },
      this.saving ? "Saving..." : "Save",
    );
    const cancel = h("button", { class: "btn", type: "button", onclick: () => this.close() }, dirty ? "Cancel" : "Close");
    const note = !parsed.ok ? "Fix the tool servers JSON to save." : busy && dirty ? "Saving waits until the answer finishes." : dirty ? "Saving restarts the AI engine with the new settings." : "";
    setChildren(this.foot, h("span", { class: "muted small drawer-note", text: note }), cancel, save);
  }

  private async save(): Promise<void> {
    const d = this.draft;
    const parsed = parseMcp(this.mcpText);
    if (!d || !parsed.ok || this.saving) return;
    const next: Settings = { ...d, mcp_servers: parsed.servers };
    this.saving = true;
    this.renderFoot();
    try {
      await this.backend.saveSettings(next);
      this.store.settings = structuredClone(next);
      this.store.emit("settings");
      this.host.saved(next);
      toast("Settings saved.");
      this.saving = false;
      this.close();
    } catch (e) {
      this.saving = false;
      toast(`Could not save the settings: ${errText(e)}`, "error");
      this.renderFoot();
    }
  }
}

function toggle(id: string, label: string, on: boolean, change: (v: boolean) => void): HTMLElement {
  const input = h("input", { type: "checkbox", role: "switch", id: `set-${id}`, class: "switch-input", checked: on });
  input.addEventListener("change", () => change(input.checked));
  return h("label", { class: "switch-row", for: `set-${id}` }, h("span", { class: "switch-label", text: label }), input, h("span", { class: "switch", "aria-hidden": "true" }));
}

/** "9B parameters", or empty when the model file does not say (some added models). */
export function formatParams(b: number): string {
  if (!(b > 0)) return "";
  return `${Number.isInteger(b) ? b : b.toFixed(1)}B parameters`;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
}
