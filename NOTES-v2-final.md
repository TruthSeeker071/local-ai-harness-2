# Version 2 final step: notes

Task: README for version 2, docs/USER_GUIDE.md, local app bundle (ad-hoc) with a smoke run, em dash sweep, remove merged v2/* branches, final test counts.

## Done
- Read V2_DESIGN.md, README (still version 1's), RELEASING.md, APP_CONTRACT.md, release-mac.sh. No earlier attempt of this step existed.
- Run 2 (resumed after the 09222ca start note): release bundle with `--features e2e`, ad-hoc (`APPLE_SIGNING_IDENTITY="-"`, hardenedRuntime false). Contents/MacOS: local-ai-harness-2, llama-server, lah-brain, lah-apple-router; Contents/Frameworks: the 10 dylibs. `codesign --verify --deep --strict` passes. Bundled llama-server, lah-brain and the router helper start.
- README.md rewritten for version 2 (test counts filled in at the end).
- Bundle smoke run (e2e build, temp LAH_DATA_DIR, 2B hard-linked, then removed): ok true, "The capital of France is Paris.", 9 step events, first word "The" 0.984, 43 word pieces/s, every process exited. Saved as docs/screenshots-v2/app/bundle-e2e-answer.png and bundle-e2e-result.json.
- Normal bundle (no e2e) rebuilt, codesign --verify --deep --strict passes, sidecars start; copied with ditto to dist/Local AI Harness 2.app (51 MB, still verifies). target/release (1.4 GB) deleted.
- APP_CONTRACT testing aids now describe version 2's model folders and bundle name; RELEASING lists lah-brain; release-mac.sh checks that the bundled lah-brain starts.

- docs/USER_GUIDE.md written; every screen claim checked against the UI code (labels, Redo, dial build time 1.8 s on the 2B, setup rule).
- Em dash grep (U+2014, excluding target, node_modules, dist, .git): 0, with a positive control.

## Next
1. Final cargo test (running) and npm test, README counts.
2. Branch cleanup, v1 data folder check, commit, git log.

## Findings
- Starting point: main at c1839b8, about 12 GB free, target/ is 5.8 GB (debug only).
- The app never refreshes the hosted catalog (only `harness2 catalog-refresh` does); online traffic from the app is model downloads, the web fetch tool and MCP servers the user adds.
