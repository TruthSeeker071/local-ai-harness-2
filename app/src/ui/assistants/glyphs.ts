// The built-in assistant icons: small line drawings with a slightly hand-drawn feel,
// stored on an assistant by name (Assistant.icon). Older or unknown values show the
// first letter of the assistant's name instead.

const NS = "http://www.w3.org/2000/svg";

const GLYPHS: Record<string, { label: string; d: string }> = {
  book: { label: "Book", d: "M4.2 5.6c2.6-.9 5-.7 7.8.9v12.6c-2.7-1.5-5.2-1.7-7.8-.8zM19.8 5.4c-2.6-.8-5.1-.6-7.8 1v12.6c2.7-1.4 5.1-1.6 7.8-.7z" },
  pen: { label: "Pen", d: "M5 19.2l.9-4.1L15.6 5.4a2.2 2.2 0 0 1 3.1 3.1L9 18.3zM13.6 7.5l3 3.1M4.6 20.2c2.5-.5 4.7.4 7.4-.2" },
  magnifier: { label: "Magnifier", d: "M10.6 17.6a6.9 6.9 0 1 1 .1-13.8a6.9 6.9 0 0 1-.1 13.8zM15.6 15.7l4.6 4.5" },
  lightbulb: { label: "Light bulb", d: "M9.2 17.2c.1-1.7-2.5-2.6-2.5-5.6a5.3 5.3 0 0 1 10.6 0c0 3-2.6 3.9-2.5 5.6zM9.6 20h4.8M10.4 22h3.2" },
  chat: { label: "Speech bubble", d: "M5 5.4c4.7-.5 9.3-.4 14 0a1.5 1.5 0 0 1 1.5 1.5v8.4a1.5 1.5 0 0 1-1.5 1.5h-8.4L6 20.2v-3.4H5a1.5 1.5 0 0 1-1.5-1.5V6.9A1.5 1.5 0 0 1 5 5.4z" },
  wrench: { label: "Wrench", d: "M14.6 4.2a4.6 4.6 0 0 0-4.2 6.3L4.3 16.6a2 2 0 0 0 2.9 2.9l6.1-6.1a4.6 4.6 0 0 0 6.3-4.2l-2.8 2.7-2.6-.6-.7-2.7z" },
  leaf: { label: "Leaf", d: "M5 19.5C4.2 11.4 9 5.2 19.6 4.4c.6 9.4-4.5 14.6-12.4 14.4M5 19.5c2.4-4 5-6.6 8.6-8.5" },
  star: { label: "Star", d: "M12 3.9l2.5 5.2 5.6.7-4.1 3.9 1.1 5.6L12 16.6l-5.1 2.7L8 13.7 3.9 9.8l5.6-.7z" },
  cap: { label: "Graduation cap", d: "M2.8 9.4L12 5l9.2 4.4L12 13.9zM6.6 11.7v4.2c1.6 1.9 9.2 1.9 10.8 0v-4.2M21 9.8v5.2" },
  briefcase: { label: "Briefcase", d: "M4 8.2h16a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1zM9 8.2V6a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2.2M3 13.2c6 1.4 12 1.4 18 0" },
  compass: { label: "Compass", d: "M12 20.6a8.6 8.6 0 1 1 .1-17.2a8.6 8.6 0 0 1-.1 17.2zM15.6 8.4l-1.9 5.3-5.3 1.9 1.9-5.3z" },
  heart: { label: "Heart", d: "M12 19.6C5.8 15.2 3.6 12 3.8 9.2a4.2 4.2 0 0 1 8.2-1.1 4.2 4.2 0 0 1 8.2 1.1c.2 2.8-2 6-8.2 10.4z" },
};

/** The names of the built-in icons, in the order the picker shows them. */
export const ICON_NAMES = Object.keys(GLYPHS);

/** A short plain name for an icon (for the picker's labels). */
export function glyphLabel(name: string): string {
  return GLYPHS[name]?.label ?? name;
}

/** True when `name` is one of the built-in icons. */
export function isGlyph(name: string): boolean {
  return Object.prototype.hasOwnProperty.call(GLYPHS, name);
}

/** The icon for a stored name, or the first letter of `fallbackName` when the name is old or unknown. Hidden from screen readers. */
export function glyph(name: string, fallbackName: string, size = 20): SVGSVGElement | HTMLSpanElement {
  const g = isGlyph(name) ? GLYPHS[name] : null;
  if (!g) {
    const s = document.createElement("span");
    s.className = "glyph-letter";
    s.setAttribute("aria-hidden", "true");
    s.textContent = (Array.from((fallbackName || "").trim())[0] ?? "A").toUpperCase();
    return s;
  }
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.7");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.classList.add("icon", "glyph");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", g.d);
  svg.appendChild(path);
  return svg;
}
