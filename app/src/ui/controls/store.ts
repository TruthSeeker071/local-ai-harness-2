// The saved controls, shared by the Controls, Assistants and History screens
// and the chat's assistant chooser. Each screen edits its own draft and saves
// only the sections it owns on top of the latest saved controls, so two
// screens never overwrite each other's work.

import type { Backend, Change, Controls, Knob, ModelRow } from "../../backend";
import { KNOBS, clone, diffControls, validateControls, type ChangeDraft, type Namer } from "./model";

/** Top-level controls fields a screen can own. */
export type OwnedKey = Exclude<keyof Controls, "changes" | "schema_version">;

export const CONTROLS_KEYS: OwnedKey[] = ["priorities", "rules", "models", "generation", "tools", "team", "xray_words"];
export const ASSISTANT_KEYS: OwnedKey[] = ["assistants", "default_assistant", "memory"];
/** What an import replaces (brain dials stay: their files live on the Mac that made them). */
export const IMPORT_KEYS: OwnedKey[] = [...CONTROLS_KEYS, ...ASSISTANT_KEYS];

/** `base` with the `keys` sections taken from `draft`. */
export function merged(base: Controls, draft: Controls, keys: OwnedKey[]): Controls {
  const next = clone(base);
  for (const k of keys) (next as unknown as Record<string, unknown>)[k] = clone((draft as unknown as Record<string, unknown>)[k]);
  return next;
}

class ControlsHub {
  private backend: Backend | null = null;
  private fns = new Set<() => void>();
  private loading: Promise<Controls> | null = null;
  saved: Controls | null = null;
  knobs: Knob[] = KNOBS;
  models: ModelRow[] = [];

  attach(backend: Backend): void {
    this.backend = backend;
  }

  private get b(): Backend {
    if (!this.backend) throw new Error("controls are not ready yet");
    return this.backend;
  }

  /** Loads the saved controls (and once, the knobs and models). */
  async load(): Promise<Controls> {
    if (this.loading) return this.loading;
    this.loading = (async () => {
      try {
        const [controls, knobs, models] = await Promise.all([
          this.b.getControls(),
          this.knobs === KNOBS ? this.b.listKnobs().catch(() => KNOBS) : Promise.resolve(this.knobs),
          this.b.listModels().catch(() => this.models),
        ]);
        this.saved = controls;
        if (knobs.length) this.knobs = knobs;
        this.models = models;
        this.emit();
        return clone(controls);
      } finally {
        this.loading = null;
      }
    })();
    return this.loading;
  }

  /**
   * Saves `keys` of `draft` on top of the latest saved controls. Returns the
   * plain-language changes the backend logged.
   */
  async save(draft: Controls, keys: OwnedKey[]): Promise<Change[]> {
    const latest = await this.b.getControls();
    const next = clone(latest);
    for (const k of keys) (next as unknown as Record<string, unknown>)[k] = clone((draft as unknown as Record<string, unknown>)[k]);
    const changes = await this.b.saveControls(next);
    await this.load();
    return changes;
  }

  /** Calls `fn` whenever the saved controls change. */
  on(fn: () => void): () => void {
    this.fns.add(fn);
    return () => this.fns.delete(fn);
  }

  emit(): void {
    for (const fn of this.fns) fn();
  }

  modelName(id: string): string {
    return this.models.find((m) => m.id === id)?.name ?? id;
  }

  /** Names models the way the change log does. */
  get namer(): Namer {
    return { model: (id) => this.modelName(id) };
  }

  /** Unsaved changes in plain words: the `keys` sections of `draft` against the saved controls. */
  pending(draft: Controls, keys: OwnedKey[]): ChangeDraft[] {
    if (!this.saved) return [];
    return diffControls(this.saved, merged(this.saved, draft, keys), this.knobs, this.namer);
  }

  /** Problems that would stop a save, in plain words. */
  problems(draft: Controls, keys: OwnedKey[]): string[] {
    if (!this.saved) return [];
    return validateControls(merged(this.saved, draft, keys));
  }
}

export const hub = new ControlsHub();
