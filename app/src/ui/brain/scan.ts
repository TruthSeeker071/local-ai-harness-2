// Brain scan view: used by the X-ray drawer's "Brain scan" tab.
// Owned by the Brain UI engineer; the X-ray engineer only calls mountBrainScan.

import type { Backend } from "../../backend";
import type { BrainTarget } from "../../backend/v2types";

/** Render a brain scan for `target` into `el` (runs the scan); returns a cleanup function. */
export function mountBrainScan(el: HTMLElement, _backend: Backend, _target: BrainTarget): () => void {
  el.textContent = "Brain scan: not built yet.";
  return () => {
    el.textContent = "";
  };
}
