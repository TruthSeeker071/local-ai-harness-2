// Version 2 screen stub: replaced by the owning engineer.

import type { View } from "../views/registry";

export const brainView: View = {
  id: "brain",
  title: "Brain dials",
  blurb: "Steer the model from the inside.",
  mount(el) {
    el.textContent = "Brain dials: not built yet.";
    return () => {
      el.textContent = "";
    };
  },
};
