// Per-message settings ("overrides") for a chat come from more than one place
// (the chat's brain dials today, other per-chat choices later). They are merged
// here so one source never wipes out another.

import type { DialSetting, Overrides } from "../../backend/v2types";

/**
 * Merge overrides in order: a later source wins for the model and the
 * priorities, writing dials are merged field by field, and brain dials are
 * combined (a later setting for the same dial replaces the earlier one).
 * Returns null when nothing is set.
 */
export function mergeOverrides(...parts: (Overrides | null | undefined)[]): Overrides | null {
  const out: Overrides = {};
  let dials: DialSetting[] | null = null;
  for (const p of parts) {
    if (!p) continue;
    if (p.model) out.model = p.model;
    if (p.priorities) out.priorities = p.priorities;
    if (p.sampling) out.sampling = { ...(out.sampling ?? {}), ...p.sampling };
    if (p.dials && p.dials.length) {
      const next: DialSetting[] = (dials ?? []).filter((d) => !p.dials!.some((x) => x.dial_id === d.dial_id));
      dials = next.concat(p.dials.map((d) => ({ ...d })));
    }
  }
  if (dials) out.dials = dials;
  return Object.keys(out).length ? out : null;
}
