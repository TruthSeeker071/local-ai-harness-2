import test from "node:test";
import assert from "node:assert/strict";
import "./register.mjs";

const { machineWordFor, MACHINE, SEND_KEY } = await import("../src/ui/machine.ts");

test("the word for this machine follows the user agent", () => {
  assert.equal(machineWordFor("Mozilla/5.0 (Windows NT 10.0; Win64; x64) WebView2"), "PC");
  assert.equal(machineWordFor("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit"), "Mac");
  assert.equal(machineWordFor("Mozilla/5.0 (X11; Linux x86_64) WebKitGTK"), "computer");
  assert.equal(machineWordFor(undefined), "Mac");
  assert.equal(machineWordFor("Node.js/22"), "Mac");
});

test("with Node's own navigator the helper says Mac and Return", () => {
  assert.equal(MACHINE, "Mac");
  assert.equal(SEND_KEY, "Return");
});
