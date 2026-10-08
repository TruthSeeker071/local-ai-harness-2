// Entry point: picks the Tauri backend inside the app (the mock in a plain browser) and starts the UI.

import "./styles/app.css";
import { createBackend } from "./backend";
import { App } from "./ui/app";

async function main(): Promise<void> {
  const root = document.getElementById("app");
  if (!root) throw new Error("missing #app");
  const backend = await createBackend();
  document.documentElement.dataset.backend = backend.kind;
  await new App(root, backend).start();
}

void main();
