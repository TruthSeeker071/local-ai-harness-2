// Downloads started from the model lists (Settings, Controls > Models, "Get it"
// buttons), shared by every screen so progress is the same wherever it shows.
// Also routes the events of streams other model screens open (adding by link, testing).

import type { AppEvent, Backend, CustomModel, DownloadProgress } from "../../backend";
import { friendlyError } from "../chat/message";
import { newId } from "../dom";
import { announce } from "../toast";
import { hub } from "../controls/store";
import { shell } from "../views/shell";

export interface DlState {
  phase: "downloading" | "paused" | "failed";
  progress: DownloadProgress | null;
  /** Smoothed bytes per second, so the time left does not jump around. */
  speed: number;
  error: string;
  streamId: string | null;
}

class ModelsManager {
  private backend: Backend | null = null;
  private states = new Map<string, DlState>();
  private listeners = new Map<string, (e: AppEvent) => void>();
  private fns = new Set<() => void>();
  private attached = false;
  /** The models the person added (with test results and quality scores), refreshed with the model list. */
  customs: CustomModel[] = [];
  /** Model ids whose "Manage" panel is open, so a refresh does not close it. */
  openManage = new Set<string>();

  attach(backend: Backend): void {
    this.backend = backend;
    if (this.attached) return;
    this.attached = true;
    void backend
      .onEvent((env) => this.listeners.get(env.stream_id)?.(env.event))
      .catch(() => {
        this.attached = false;
      });
  }

  private get b(): Backend {
    if (!this.backend) throw new Error("The app is not ready yet.");
    return this.backend;
  }

  /** Calls `fn` whenever any download changes. */
  on(fn: () => void): () => void {
    this.fns.add(fn);
    return () => this.fns.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.fns]) fn();
  }

  state(modelId: string): DlState | undefined {
    return this.states.get(modelId);
  }

  /** True while any download of this manager is running. */
  busy(): boolean {
    return [...this.states.values()].some((s) => s.phase === "downloading");
  }

  /** Opens a stream id whose events go to `handler` until `close` is called. */
  openStream(handler: (e: AppEvent) => void): { id: string; close: () => void } {
    const id = newId();
    this.listeners.set(id, handler);
    return { id, close: () => this.listeners.delete(id) };
  }

  /** Starts, or resumes from the partial file, a catalog model download. */
  async start(modelId: string, name: string): Promise<void> {
    const prev = this.states.get(modelId);
    if (prev?.phase === "downloading") return;
    const st: DlState = { phase: "downloading", progress: prev?.progress ?? null, speed: 0, error: "", streamId: null };
    this.states.set(modelId, st);
    const stream = this.openStream((e) => {
      if (e.type === "download") {
        st.progress = e.progress;
        st.speed = st.speed === 0 ? e.progress.bytes_per_sec : st.speed * 0.8 + e.progress.bytes_per_sec * 0.2;
        this.emit();
      } else if (e.type === "download_done") {
        stream.close();
        this.states.delete(modelId);
        announce(`${name} downloaded`);
        void this.refreshModels().then(() => this.emit());
      } else if (e.type === "error") {
        stream.close();
        st.streamId = null;
        if (e.message === "cancelled") st.phase = "paused";
        else {
          st.phase = "failed";
          st.error = friendlyError(e.message);
        }
        this.emit();
      }
    });
    st.streamId = stream.id;
    this.emit();
    try {
      await this.b.downloadModel(stream.id, modelId);
    } catch (e) {
      stream.close();
      st.phase = "failed";
      st.streamId = null;
      st.error = friendlyError(e instanceof Error ? e.message : String(e));
      this.emit();
    }
  }

  /** Pauses; "Resume" starts again and carries on from the partial file. */
  async pause(modelId: string): Promise<void> {
    const st = this.states.get(modelId);
    if (!st?.streamId || st.phase !== "downloading") return;
    await this.b.cancelStream(st.streamId).catch(() => undefined);
  }

  custom(id: string): CustomModel | undefined {
    return this.customs.find((c) => c.id === id);
  }

  /** Reloads the model list everywhere it is shown. */
  async refreshModels(): Promise<void> {
    const [models, customs] = await Promise.all([this.b.listModels(), this.b.listCustomModels().catch(() => this.customs)]);
    this.customs = customs;
    hub.models = models;
    const store = shell.store;
    if (store) {
      store.models = models;
      store.emit("models");
    }
    try {
      if (store) {
        store.status = await this.b.getStatus();
        store.emit("status");
      }
    } catch {
      // The sidebar keeps the last known status.
    }
  }
}

export const modelsManager = new ModelsManager();
