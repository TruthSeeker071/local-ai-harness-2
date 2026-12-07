// Plain-language words for model facts.

import type { GgufInfo, Quality } from "../../backend";
import { MACHINE } from "../machine";

/** "Q4_K_M" as a person would say it. The code itself is only in the technical details. */
export function precisionWords(label: string): string {
  const l = label.toUpperCase();
  if (l === "F32") return "Full precision (the largest file, the best quality)";
  if (l === "F16" || l === "BF16") return "Nearly full precision (large file, best quality)";
  const n = /^I?Q(\d)/.exec(l);
  if (!n) return "Compressed (the file does not say how much)";
  const bits = Number(n[1]);
  if (bits >= 8) return "Lightly compressed (large file, almost no quality loss)";
  if (bits >= 6) return "Lightly compressed (very little quality loss)";
  if (bits === 5) return "Compressed (small quality loss)";
  if (bits === 4) return "Compressed to 4-bit (about a quarter of the full size, a small quality loss)";
  return "Heavily compressed (very small file, a noticeable quality loss)";
}

/** "7 billion parameters" or an empty string when unknown. */
export function paramsWords(params: number | null): string {
  if (!params) return "";
  const b = params / 1e9;
  return b >= 1 ? `${b >= 10 ? Math.round(b) : b.toFixed(1).replace(/\.0$/, "")} billion parameters` : `${Math.round(params / 1e6)} million parameters`;
}

/** The kind of model in words. */
export function kindWords(info: GgufInfo): string {
  const p = paramsWords(info.params);
  const chat = info.has_chat_template ? "chat model" : "model without a chat format";
  return p ? `${p}, ${chat}` : chat;
}

export const QUALITY_FIELDS: { key: keyof Quality; label: string }[] = [
  { key: "general", label: "Everyday chat and writing" },
  { key: "coding", label: "Coding" },
  { key: "reasoning", label: "Careful reasoning" },
  { key: "long_context", label: "Long documents" },
  { key: "tool_use", label: "Using tools" },
];

export function sourceWords(c: { type: "file"; path: string } | { type: "hugging_face"; repo: string; file: string }): string {
  return c.type === "file" ? `A file on this ${MACHINE}: ${c.path}` : `Downloaded from Hugging Face: ${c.repo}`;
}
