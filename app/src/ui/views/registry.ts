// Version 2 top-level screens. The app shell (navigation) lists these; each
// screen lives in its own folder and is owned by one engineer:
//   controls/, assistants/, history/  (Controls engineer, who also owns the shell)
//   brain/, compare/                  (Brain engineer)
// The X-ray drawer (xray/) opens from chat messages, not from navigation.

import type { Backend } from "../../backend";

export type ViewId = "chat" | "assistants" | "controls" | "brain" | "compare" | "history";

export interface View {
  id: ViewId;
  /** Navigation label. */
  title: string;
  /** One plain sentence under the title. */
  blurb: string;
  /** Render into `el`; return a cleanup function. */
  mount(el: HTMLElement, backend: Backend): () => void;
}
