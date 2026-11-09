// What screens may ask of the app shell. Screens only get (el, backend) when
// mounted, so the shell fills these in at start; until then they do nothing.

import type { Store } from "../state";
import type { ViewId } from "./registry";

export interface ShellHooks {
  /** Shows another screen. */
  go(id: ViewId): void;
  /** Opens version 1's app settings drawer (folders, router, MCP servers, models on this Mac). */
  openSettings(): void;
  /** Shared app state (status, models, current chat), or null before the chat starts. */
  store: Store | null;
  /** Marks a screen as having unsaved changes (the navigation shows a dot). */
  dirty(id: ViewId, unsaved: boolean): void;
}

export const shell: ShellHooks = {
  go: () => undefined,
  openSettings: () => undefined,
  store: null,
  dirty: () => undefined,
};
