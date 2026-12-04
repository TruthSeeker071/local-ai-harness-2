# Windows and Linux port notes (branch v2/xplat)

## Done
- Task 1 Rust: cargo check -p harness-core -p harness-cli --all-targets is warning-free for windows-msvc and linux-gnu (aws-lc override from docs/WINDOWS.md).
  - xray.rs run_tool: CREATE_NO_WINDOW + kill-on-close job (engine::job made pub(crate), takes a name).
  - picker/apple.rs tests gated cfg(unix); tests/xray_tool.rs allows dead code off unix.
  - App crate (local-ai-harness-2) checks clean for windows-msvc with stand-in sidecars and a stub llvm-rc script (stand-ins removed).
  - Not checkable from a Mac: the Linux app crate (needs GTK/WebKitGTK), linking, tauri bundling, real tests on Windows.
- v1 already solved: job object for llama-server, .exe via EXE_SUFFIX, triple names.

## Next
- 2 lah-brain.cpp portability, 3 build-brain.ps1, 4 fetch scripts, 5 tauri configs, 6 ci-smoke, 7 workflows, 8 docs.

## Findings
- Risk: dial files are passed as `--control-vector-scaled FNAME:SCALE`; a Windows path has a drive colon (C:\...). Whether llama.cpp b11476 splits at the last colon is unverified. ci-smoke does not cover it.
