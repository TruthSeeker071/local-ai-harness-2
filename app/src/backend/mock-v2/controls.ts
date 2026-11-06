// Version 2 mock: controls, knobs, what-if previews, change history.
// Owned by the Controls UI engineer. The brain mock adds and removes dials
// through addDial / removeDial.

import type { Change, Controls, ControlsSection, Dial, Knob, UserRequestLite, WhatIf } from "../v2types";
import type { MockV2Context } from "./context";

export async function getControls(_ctx: MockV2Context): Promise<Controls> {
  throw new Error("mock getControls not built yet");
}

export async function saveControls(_ctx: MockV2Context, _controls: Controls): Promise<Change[]> {
  throw new Error("mock saveControls not built yet");
}

export async function undoChange(_ctx: MockV2Context, _changeId: number): Promise<Change> {
  throw new Error("mock undoChange not built yet");
}

export async function resetControls(_ctx: MockV2Context, _section: ControlsSection): Promise<Change[]> {
  throw new Error("mock resetControls not built yet");
}

export async function exportControlsFile(_ctx: MockV2Context): Promise<string | null> {
  throw new Error("mock exportControlsFile not built yet");
}

export async function importControlsFile(_ctx: MockV2Context): Promise<Controls | null> {
  throw new Error("mock importControlsFile not built yet");
}

export async function listKnobs(_ctx: MockV2Context): Promise<Knob[]> {
  throw new Error("mock listKnobs not built yet");
}

export async function whatIf(_ctx: MockV2Context, _request: UserRequestLite, _controls: Controls, _profile: string | null): Promise<WhatIf> {
  throw new Error("mock whatIf not built yet");
}

export async function listProfiles(_ctx: MockV2Context): Promise<string[]> {
  throw new Error("mock listProfiles not built yet");
}

/** Used by the brain mock after a dial is built. */
export function addDial(_dial: Dial): void {
  throw new Error("mock addDial not built yet");
}

/** Used by the brain mock when a dial is deleted. */
export function removeDial(_dialId: string): void {
  throw new Error("mock removeDial not built yet");
}
