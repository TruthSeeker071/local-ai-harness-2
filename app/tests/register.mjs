// Lets `node --test` load the UI's TypeScript sources: Node strips the types
// itself, and this hook resolves their extensionless relative imports ("./dom")
// to the ".ts" files.
import { registerHooks } from "node:module";

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (/^\.{1,2}\//.test(specifier) && !/\.[cm]?[jt]s$/.test(specifier)) {
      try {
        return nextResolve(`${specifier}.ts`, context);
      } catch {
        // Not a TypeScript file: resolve it as written.
      }
    }
    return nextResolve(specifier, context);
  },
});
