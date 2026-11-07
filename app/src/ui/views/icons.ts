// Icons for the version 2 navigation and screens, drawn like ui/icons.ts:
// simple strokes on a 24 by 24 grid, built as SVG elements, hidden from
// screen readers (the text next to them carries the meaning).

const PATHS = {
  chat: "M5 5.5h14a1.5 1.5 0 0 1 1.5 1.5v8.5a1.5 1.5 0 0 1-1.5 1.5h-8.5l-4.5 3.5V17H5a1.5 1.5 0 0 1-1.5-1.5V7A1.5 1.5 0 0 1 5 5.5z",
  assistants: "M12 11.5a3.5 3.5 0 1 0 0-7a3.5 3.5 0 0 0 0 7zM5 20a7 7 0 0 1 14 0M18.5 3.5v3M17 5h3",
  controls: "M4 7h9M17 7h3M4 17h3M11 17h9M17 7a2 2 0 1 1-4 0a2 2 0 1 1 4 0M11 17a2 2 0 1 1-4 0a2 2 0 1 1 4 0",
  brain: "M12 20.5a8.5 8.5 0 1 1 0-17a8.5 8.5 0 1 1 0 17zM12 12l3.5-3.5M7.5 16h.01M16.5 16h.01M12 6.5v.01M6.5 11h.01",
  compare: "M4 5.5h7v13H4zM13 5.5h7v13h-7zM6.5 9h2M15.5 9h2M6.5 12h2M15.5 12h2",
  history: "M4.5 12a7.5 7.5 0 1 0 2.2-5.3L4.5 9M4.5 4.5V9H9M12 8v4.5l3 2",
  gear: "M12 15a3 3 0 1 0 0-6a3 3 0 0 0 0 6zM12 3.5V6M12 18v2.5M3.5 12H6M18 12h2.5M6 6l1.8 1.8M16.2 16.2L18 18M6 18l1.8-1.8M16.2 7.8L18 6",
  undo: "M9 14L4.5 9.5 9 5M4.5 9.5H15a4.5 4.5 0 0 1 0 9h-3",
  exportFile: "M12 15V4M7.5 8.5L12 4l4.5 4.5M5 15v4.5h14V15",
  importFile: "M12 4v11M7.5 10.5L12 15l4.5-4.5M5 15v4.5h14V15",
  duplicate: "M9 9h10.5v10.5H9zM15 9V4.5H4.5V15H9",
  star: "M12 4l2.4 5 5.4.6-4 3.7 1.1 5.3L12 16l-4.9 2.6 1.1-5.3-4-3.7 5.4-.6z",
  edit: "M5 19l1-4L15.5 5.5a2.1 2.1 0 0 1 3 3L9 18zM13.5 7.5l3 3",
  trash: "M4.5 7h15M10 11v6M14 11v6M6.5 7l1 12.5h9l1-12.5M9.5 7V4.5h5V7",
  plus: "M12 5v14M5 12h14",
  back: "M14.5 6L8.5 12l6 6",
  spin: "M4 12a8 8 0 0 1 13.7-5.6L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 0 1-13.7 5.6L4 15.5M4 20v-4.5h4.5",
  reset: "M5 12a7 7 0 1 0 2-4.9L5 9M5 4.5V9h4.5",
} as const;

export type ViewIconName = keyof typeof PATHS;

const NS = "http://www.w3.org/2000/svg";

export function vicon(name: ViewIconName, size = 18): SVGSVGElement {
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.classList.add("icon");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", PATHS[name]);
  svg.appendChild(path);
  return svg;
}
