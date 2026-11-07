// Shared data for the brain dial screens: controls (dials, assistants) and models.

import type { Backend, ModelRow } from "../../backend";
import type { Controls, Dial } from "../../backend/v2types";
import { prettyModelId } from "../format";

export interface DialData {
  controls: Controls;
  models: ModelRow[];
}

export async function loadDialData(backend: Backend): Promise<DialData> {
  const [controls, models] = await Promise.all([backend.getControls(), backend.listModels()]);
  return { controls, models };
}

/** Installed models that can chat (routers excluded), smallest first. */
export function chatModels(models: ModelRow[]): ModelRow[] {
  return models.filter((m) => m.installed && m.capabilities.includes("chat") && !m.roles.includes("router")).sort((a, b) => a.params_b - b.params_b);
}

export function modelName(models: ModelRow[], id: string): string {
  return models.find((m) => m.id === id)?.name ?? prettyModelId(id);
}

export function isInstalled(models: ModelRow[], id: string): boolean {
  return models.some((m) => m.id === id && m.installed);
}

/** "layers 8 to 17" (1-based, inclusive). */
export function layersText(d: Dial): string {
  return `layers ${d.layer_start + 1} to ${d.layer_end + 1}`;
}

/** Rough real build time for a model, in seconds (the tool reads every example once). */
export function buildEstimateSecs(m: ModelRow | undefined, examples: number): number {
  const params = m?.params_b ?? 4;
  return Math.round(12 + params * 4.5 + examples * 0.6);
}

/** "about 40 seconds" or "about 2 minutes". */
export function aboutSecs(secs: number): string {
  if (secs < 90) return `about ${Math.max(10, Math.round(secs / 10) * 10)} seconds`;
  return `about ${Math.round(secs / 60)} minutes`;
}

/** Assistants that use this dial. */
export function assistantsUsing(c: Controls, dialId: string): string[] {
  return c.assistants.filter((a) => a.dials.some((d) => d.dial_id === dialId)).map((a) => a.name);
}
