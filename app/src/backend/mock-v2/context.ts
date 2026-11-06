// What the version 2 mock modules get from MockBackend.

import type { AppEvent } from "../types";

export interface MockV2Context {
  /** Deliver an event on a stream, like IPC. */
  emit(streamId: string, event: AppEvent): void;
  /** Installed model ids in the simulation. */
  installed(): string[];
  /** Wait, throwing when the stream was cancelled (pass null for no stream). */
  wait(streamId: string | null, ms: number): Promise<void>;
}
