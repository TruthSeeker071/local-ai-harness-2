// What the X-ray drawer needs from the chat, and what each tab gets.

import type { Backend } from "../../backend";
import type { AssistantMessage } from "../state";
import type { AnswerVersion } from "./model";

export type TabId = "decided" | "told" | "thinking" | "words" | "brain";

/** The chat side of the X-ray. */
export interface XrayHost {
  readonly backend: Backend;
  modelName(id: string): string;
  /** The user's message this answer replies to. */
  question(msg: AssistantMessage): string;
  /** True while any answer, rewrite or download runs. */
  isBusy(): boolean;
  /** Rewrites version `from` of the answer from word piece `at`, writing `word` there. */
  rewrite(msg: AssistantMessage, from: number, at: number, word: string): void;
  /** Shows version `index` of the answer in the chat. */
  showVersion(msg: AssistantMessage, index: number): void;
}

/** Everything a tab renders from. */
export interface TabCtx {
  msg: AssistantMessage;
  /** The version of the answer the drawer looks at. */
  version: AnswerVersion;
  host: XrayHost;
  /** Switches tab; `word` preselects a word piece (Word by word, Brain scan). */
  goTo(tab: TabId, word?: number): void;
  /** Switches the version the drawer looks at. */
  selectVersion(index: number): void;
  /** Word piece preselected by `goTo`, if any. */
  word: number | null;
}

/** A rendered tab: its element, an optional live refresh, and cleanup. */
export interface TabView {
  el: HTMLElement;
  /** The message changed (a rewrite streamed in, a version finished). */
  update?(): void;
  cleanup?(): void;
}
