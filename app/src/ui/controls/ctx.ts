// What every Controls section gets: the backend, the unsaved draft, and ways
// to report a change and to listen for changes (for live previews).

import type { Backend, Controls } from "../../backend";
import { h, setChildren, type Child } from "../dom";
import { section, type SectionOpts } from "./widgets";

export interface Ctx {
  backend: Backend;
  /** The draft. Sections mutate it, then call `changed`. */
  readonly draft: Controls;
  /** The saved controls with this screen's sections taken from the draft. */
  effective(): Controls;
  /** Call after mutating the draft. `rerender` re-draws those sections from the draft. */
  changed(rerender?: string[]): void;
  /** Calls `fn` after every draft change (after `changed`). */
  onDraft(fn: () => void): () => void;
  /** Cleanup to run when the screen closes. */
  dispose(fn: () => void): void;
}

/** A section whose body re-draws from the draft. */
export interface LiveSection {
  id: string;
  el: HTMLElement;
  refresh(): void;
}

/** Builds a `section` whose body comes from `body()`, re-drawn by `refresh`. */
export function liveSection(o: SectionOpts, body: () => Child[]): LiveSection {
  const inner = h("div", { class: "sec-body" });
  const el = section(o, inner);
  const refresh = () => setChildren(inner, ...body());
  refresh();
  return { id: o.id, el, refresh };
}

/** Runs `fn` at most once per `ms` after the last call. */
export function debounce(fn: () => void, ms: number): { (): void; cancel(): void } {
  let t: ReturnType<typeof setTimeout> | null = null;
  const run = () => {
    if (t) clearTimeout(t);
    t = setTimeout(() => {
      t = null;
      fn();
    }, ms);
  };
  run.cancel = () => {
    if (t) clearTimeout(t);
    t = null;
  };
  return run;
}
