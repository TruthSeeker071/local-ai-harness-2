// Version 2 screen stub: replaced by the owning engineer.

import type { View } from "../views/registry";

export const compareView: View = {
  id: "compare",
  title: "Compare",
  blurb: "The same message with two setups, side by side.",
  mount(el) {
    el.textContent = "Compare: not built yet.";
    return () => {
      el.textContent = "";
    };
  },
};
