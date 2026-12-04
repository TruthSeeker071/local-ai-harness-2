// Fails when any emoji or pictograph codepoint appears in app/src or app/index.html.
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const EMOJI = /[\p{Extended_Pictographic}\p{Emoji_Presentation}\u{FE0F}\u{200D}\u{20E3}\u{1F1E6}-\u{1F1FF}\u{2600}-\u{27BF}\u{2B00}-\u{2BFF}]/u;
// Plain typographic marks that are not pictographs.
const ALLOWED = new Set(["✓", "→", "←", "↑", "↓", "✕"]);

function files(dir) {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) out.push(...files(p));
    else if (/\.(ts|css|html|mjs|js|json)$/.test(e.name)) out.push(p);
  }
  return out;
}

test("no emoji or pictographs in app/src or app/index.html", () => {
  const bad = [];
  for (const f of [...files(path.join(root, "src")), path.join(root, "index.html")]) {
    fs.readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      for (const ch of line) {
        if (!ALLOWED.has(ch) && EMOJI.test(ch)) bad.push(`${path.relative(root, f)}:${i + 1} U+${ch.codePointAt(0).toString(16).toUpperCase()}`);
      }
    });
  }
  assert.deepEqual(bad, [], "emoji found:\n" + bad.join("\n"));
});
