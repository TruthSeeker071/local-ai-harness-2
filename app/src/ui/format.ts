// Plain-language formatting for sizes, speeds, times and enum values.

import type { FitVerdict, HardwareSnapshot, PowerSource, Risk, TaskKind, ThermalState } from "../backend";

/** Decimal size, the way Finder shows it: "850 MB", "5.7 GB", "214 GB". */
export function fmtBytes(bytes: number): string {
  if (bytes < 1e6) return `${Math.max(1, Math.round(bytes / 1e3))} KB`;
  if (bytes < 1e9) return `${Math.round(bytes / 1e6)} MB`;
  const gb = bytes / 1e9;
  return `${gb < 100 ? gb.toFixed(1) : Math.round(gb)} GB`;
}

/** Installed memory the way Apple sells it: 17,179,869,184 bytes is "16 GB". */
export function fmtRam(bytes: number): string {
  return `${Math.round(bytes / 2 ** 30)} GB`;
}

/** "24 MB/s". */
export function fmtRate(bytesPerSec: number): string {
  if (bytesPerSec >= 1e9) return `${(bytesPerSec / 1e9).toFixed(1)} GB/s`;
  return `${Math.max(0, Math.round(bytesPerSec / 1e6))} MB/s`;
}

/** "40 s", "about 3 min", "about 1 h 10 min". */
export function fmtDuration(secs: number): string {
  if (!isFinite(secs) || secs < 0) return "";
  if (secs < 60) return `${Math.max(1, Math.round(secs))} s`;
  const min = Math.round(secs / 60);
  if (min < 60) return `about ${min} min`;
  const h = Math.floor(min / 60);
  const m = min % 60;
  return m === 0 ? `about ${h} h` : `about ${h} h ${m} min`;
}

/** "21 word pieces/s" (one unit across the app; the X-ray explains word pieces). */
export function fmtTps(tps: number | null | undefined): string {
  return tps === null || tps === undefined ? "" : `${Math.round(tps)} word pieces/s`;
}

/** "32k" tokens. */
export function fmtTokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1024)}k` : String(n);
}

/** Short label for a task kind, used in the model chip. */
export function taskLabel(task: TaskKind): string {
  switch (task) {
    case "long_document":
      return "long document";
    case "vision":
      return "image";
    default:
      return task;
  }
}

/** Plain words for a memory fit verdict. */
export function fitLabel(fit: FitVerdict): string {
  switch (fit) {
    case "comfortable":
      return "Fits comfortably";
    case "tight":
      return "Tight fit";
    case "split":
      return "Runs partly on the CPU (slower)";
    case "no_fit":
      return "Does not fit";
  }
}

/** Plain words for the heat state. */
export function thermalLabel(t: ThermalState): string {
  switch (t) {
    case "nominal":
      return "Normal";
    case "fair":
      return "Warm";
    case "serious":
      return "Hot, using smaller models";
    case "critical":
      return "Very hot, heavy work paused";
  }
}

/** Plain words for the power source. */
export function powerLabel(p: PowerSource, battery: number | null): string {
  switch (p) {
    case "ac":
      return "Plugged in";
    case "battery":
      return battery === null ? "On battery" : `On battery (${battery}%)`;
    case "unknown":
      return "Unknown";
  }
}

/** Plain words for a tool's risk. */
export function riskLabel(r: Risk): string {
  switch (r) {
    case "risky":
      return "Changes files or sends data";
    case "network":
      return "Reads from the web";
    case "read_only":
      return "Only reads files";
  }
}

/** "Apple M1 Pro with 16 GB. About 12.7 GB of it is available to AI." */
export function machineSummary(hw: HardwareSnapshot): string {
  return `${hw.chip} with ${fmtRam(hw.total_memory_bytes)}. About ${fmtBytes(hw.ai_budget_bytes)} of it is available to AI.`;
}

/** Sidebar timestamp: "14:05" today, "Yesterday", "Mon" this week, else "Sep 21". */
export function fmtWhen(updated: number | string): string {
  const d = new Date(typeof updated === "number" ? updated : Date.parse(updated) || Number(updated));
  if (isNaN(d.getTime())) return "";
  const now = new Date();
  const startOfDay = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const t = d.getTime();
  if (t >= startOfDay) return d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (t >= startOfDay - 86_400_000) return "Yesterday";
  if (t >= startOfDay - 6 * 86_400_000) return d.toLocaleDateString(undefined, { weekday: "short" });
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** `fmtWhen` for the middle of a sentence: "today at 1:00 PM", "yesterday", "on Mon", "on Oct 28". */
export function fmtWhenInSentence(when: number | string): string {
  const d = new Date(typeof when === "number" ? when : Date.parse(when) || Number(when));
  if (isNaN(d.getTime())) return "";
  const now = new Date();
  const startOfDay = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const t = d.getTime();
  if (t >= startOfDay) return `today at ${d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}`;
  if (t >= startOfDay - 86_400_000) return "yesterday";
  return `on ${fmtWhen(when)}`;
}

/** A readable name for a model id when the catalog row is not at hand: "qwen3.5-9b" to "Qwen3.5 9B". */
export function prettyModelId(id: string): string {
  return id
    .split("-")
    .map((p, i) => (i === 0 ? p.charAt(0).toUpperCase() + p.slice(1) : /^\d+(\.\d+)?b$/i.test(p) ? p.toUpperCase() : p))
    .join(" ");
}
