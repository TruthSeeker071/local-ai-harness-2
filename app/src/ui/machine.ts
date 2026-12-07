// The word for the machine the app runs on, as shown to the person: "Mac" on
// macOS, "PC" on Windows, "computer" anywhere else. Decided once from the web
// view's user agent. With no navigator, or Node's own (the tests), it is "Mac".

/** The word for this machine, from a user agent text. */
export function machineWordFor(userAgent: string | undefined): string {
  if (userAgent === undefined || userAgent.startsWith("Node.js")) return "Mac";
  if (userAgent.includes("Windows")) return "PC";
  if (userAgent.includes("Mac")) return "Mac";
  return "computer";
}

const ua = typeof navigator === "undefined" ? undefined : navigator.userAgent;

/** "Mac", "PC" or "computer": use it after "this", "your" or "the". */
export const MACHINE: string = machineWordFor(ua);

/** The name of the key that sends a message. */
export const SEND_KEY: string = MACHINE === "Mac" ? "Return" : "Enter";

/** The name of the shortcut key: "Command" on a Mac, "Ctrl" elsewhere. */
export const MOD_KEY: string = MACHINE === "Mac" ? "Command" : "Ctrl";
