// Version 2 mock: brain scan and brain dials. Owned by the Brain UI engineer.

import type { BrainScan, BrainTarget, Dial, DialDraft } from "../v2types";
import type { MockV2Context } from "./context";

export async function brainScan(_ctx: MockV2Context, _streamId: string, _target: BrainTarget): Promise<BrainScan> {
  throw new Error("mock brainScan not built yet");
}

export async function buildDial(_ctx: MockV2Context, _streamId: string, _draft: DialDraft): Promise<Dial> {
  throw new Error("mock buildDial not built yet");
}

export async function deleteDial(_ctx: MockV2Context, _dialId: string): Promise<void> {
  throw new Error("mock deleteDial not built yet");
}
