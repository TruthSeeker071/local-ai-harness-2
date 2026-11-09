// A small confirmation dialog (focus trapped, Escape cancels), in the same
// style as the permission dialog.

import { h, trapFocus } from "../dom";

export interface ConfirmOptions {
  title: string;
  text: string;
  hint?: string;
  confirm: string;
  cancel?: string;
  danger?: boolean;
}

/** Resolves true when the person confirms, false when they cancel. */
export function confirmDialog(o: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    const before = document.activeElement as HTMLElement | null;
    const ok = h("button", { class: `btn ${o.danger ? "danger" : "primary"}`, type: "button" }, o.confirm);
    const cancel = h("button", { class: "btn", type: "button" }, o.cancel ?? "Cancel");
    const id = `bx-confirm-${Math.random().toString(36).slice(2, 8)}`;
    const dialog = h(
      "div",
      { class: "modal", role: "alertdialog", "aria-modal": "true", "aria-labelledby": `${id}-t`, "aria-describedby": `${id}-d` },
      h("h2", { id: `${id}-t`, class: "modal-title", text: o.title }),
      h("p", { id: `${id}-d`, class: "modal-text", text: o.text }),
      o.hint ? h("p", { class: "modal-hint", text: o.hint }) : null,
      h("div", { class: "modal-actions" }, cancel, ok),
    );
    const overlay = h("div", { class: "overlay modal-overlay" }, dialog);
    const untrap = trapFocus(dialog);
    const done = (v: boolean) => {
      untrap();
      overlay.remove();
      if (before && document.contains(before)) before.focus();
      resolve(v);
    };
    ok.addEventListener("click", () => done(true));
    cancel.addEventListener("click", () => done(false));
    overlay.addEventListener("click", (e) => {
      if (e.target === overlay) done(false);
    });
    dialog.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        done(false);
      }
    });
    document.body.appendChild(overlay);
    cancel.focus();
  });
}
