// Brain screen: "Your dials" (make, test and use brain dials) and "Look
// inside" (a brain scan of any text). Owned by the Brain UI engineer.

import "../../styles/brain.css";
import type { Backend } from "../../backend";
import { h, setChildren } from "../dom";
import type { View } from "../views/registry";
import { mountDials } from "./dials";
import { closeExplainer } from "./explain";
import { mountLookInside } from "./lookinside";

type Tab = "dials" | "scan";

const TABS: { id: Tab; label: string }[] = [
  { id: "dials", label: "Your dials" },
  { id: "scan", label: "Look inside (brain scan)" },
];

/** The tab shown last, kept while the app runs. */
let lastTab: Tab = "dials";

function mountBrain(el: HTMLElement, backend: Backend): () => void {
  let cleanup: (() => void) | null = null;
  const panel = h("div", { class: "bx-tabpanel", role: "tabpanel", id: "bx-tabpanel" });
  const buttons = TABS.map((t) =>
    h("button", { class: "bx-tab", type: "button", role: "tab", id: `bx-tab-${t.id}`, "aria-controls": "bx-tabpanel" }, t.label),
  );
  const select = (tab: Tab, focus = false) => {
    lastTab = tab;
    closeExplainer();
    cleanup?.();
    buttons.forEach((b, i) => {
      const on = TABS[i]!.id === tab;
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
      if (on && focus) b.focus();
    });
    panel.setAttribute("aria-labelledby", `bx-tab-${tab}`);
    cleanup = tab === "dials" ? mountDials(panel, backend) : mountLookInside(panel, backend);
  };
  buttons.forEach((b, i) => {
    b.addEventListener("click", () => select(TABS[i]!.id));
    b.addEventListener("keydown", (e) => {
      const k = e.key;
      if (k !== "ArrowRight" && k !== "ArrowLeft" && k !== "Home" && k !== "End") return;
      e.preventDefault();
      const j = k === "Home" ? 0 : k === "End" ? TABS.length - 1 : (i + (k === "ArrowRight" ? 1 : TABS.length - 1)) % TABS.length;
      select(TABS[j]!.id, true);
    });
  });
  setChildren(
    el,
    h(
      "div",
      { class: "bx-screen" },
      h(
        "header",
        { class: "bx-screen-head" },
        h("h1", { class: "bx-title", text: "Brain dials" }),
        h("p", { class: "bx-lead", text: "Steer the model from the inside with dials you make from examples, and look inside it to see how its layers work on a sentence." }),
      ),
      h("div", { class: "bx-tabs", role: "tablist", "aria-label": "Brain screen" }, buttons),
      panel,
    ),
  );
  select(lastTab);
  return () => {
    cleanup?.();
    closeExplainer();
    el.replaceChildren();
  };
}

export const brainView: View = {
  id: "brain",
  title: "Brain dials",
  blurb: "Steer the model from the inside, and look inside it.",
  mount: mountBrain,
};
