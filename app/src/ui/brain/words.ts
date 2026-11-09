// How token pieces read on screen: chat-format markers in plain words, line
// breaks and spaces made visible, nothing parsed as HTML.

const MARKERS: Record<string, string> = {
  "<|im_start|>": "[message start]",
  "<|im_end|>": "[message end]",
  "<think>": "[thinking start]",
  "</think>": "[thinking end]",
  "<|endoftext|>": "[end of text]",
};

/** True for chat-format markers and pure whitespace pieces. */
export function isMarker(piece: string): boolean {
  return piece in MARKERS || /^<\|[a-z_]+\|>$/.test(piece) || /^\s+$/.test(piece);
}

/** A short readable label for a token piece. */
export function pieceLabel(piece: string): string {
  if (piece in MARKERS) return MARKERS[piece]!;
  if (/^<\|[a-z_]+\|>$/.test(piece)) return `[${piece.slice(2, -2).replace(/_/g, " ")}]`;
  if (/^\n+$/.test(piece)) return piece.length > 1 ? "[blank line]" : "[new line]";
  if (/^\s+$/.test(piece)) return "[space]";
  if (piece === "") return "[nothing]";
  return piece.replace(/\n/g, " ").trim() || piece;
}

/** A guess as quoted text: `"Paris"`. */
export function quoted(piece: string): string {
  const label = pieceLabel(piece);
  return label.startsWith("[") ? label : `“${label}”`;
}

/** Percent with no decimals, but "<1%" for tiny values. */
export function pct(p: number): string {
  const v = p * 100;
  if (v > 0 && v < 1) return "<1%";
  return `${Math.round(v)}%`;
}

/** Signed strength: "+1.2", "-0.8", "0". */
export function signed(s: number): string {
  if (Math.abs(s) < 0.05) return "0";
  return `${s > 0 ? "+" : "−"}${Math.abs(s).toFixed(1)}`;
}
