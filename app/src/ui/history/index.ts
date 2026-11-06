// Version 2 screen stub: replaced by the owning engineer.

import type { View } from "../views/registry";

export const historyView: View = {
  id: "history",
  title: "History",
  blurb: "Every change you made, with undo.",
  mount(el) {
    el.textContent = "History: not built yet.";
    return () => {
      el.textContent = "";
    };
  },
};
