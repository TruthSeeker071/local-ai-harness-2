// Version 2 screen stub: replaced by the owning engineer.

import type { View } from "../views/registry";

export const assistantsView: View = {
  id: "assistants",
  title: "Assistants",
  blurb: "Personalities you build and use.",
  mount(el) {
    el.textContent = "Assistants: not built yet.";
    return () => {
      el.textContent = "";
    };
  },
};
