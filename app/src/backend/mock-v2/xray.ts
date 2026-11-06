// Version 2 mock: X-ray data (traces, tokens), tokenizer, next words, branching.
// Owned by the X-ray UI engineer; MockBackend.sendMessage also uses makeTrace.

import type { BranchRequest } from "../index";
import type { TokenAlt, TokenPiece } from "../v2types";
import type { MockV2Context } from "./context";

export async function tokenize(_ctx: MockV2Context, _modelId: string | null, _text: string): Promise<TokenPiece[]> {
  throw new Error("mock tokenize not built yet");
}

export async function nextWords(_ctx: MockV2Context, _modelId: string | null, _text: string, _topN: number): Promise<TokenAlt[]> {
  throw new Error("mock nextWords not built yet");
}

export async function branchMessage(_ctx: MockV2Context, _streamId: string, _request: BranchRequest): Promise<void> {
  throw new Error("mock branchMessage not built yet");
}
