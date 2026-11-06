// Version 2 screen stub: replaced by the owning engineer.

import type { View } from "../views/registry";

export const controlsView: View = {
  id: "controls",
  title: "Controls",
  blurb: "How the app decides and how the model writes.",
  mount(el) {
    el.textContent = "Controls: not built yet.";
    return () => {
      el.textContent = "";
    };
  },
};
