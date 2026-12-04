# Windows and Linux port notes (branch v2/xplat)

## Done (all 8 tasks written; commits on v2/xplat)
- 1 Rust: cargo check -p harness-core -p harness-cli --all-targets warning-free for windows-msvc and linux-gnu (aws-lc override). xray.rs run_tool: CREATE_NO_WINDOW + kill-on-close job (engine::job pub(crate)). apple.rs tests cfg(unix), xray_tool.rs dead-code allowed off unix. App crate checks clean for windows-msvc with stand-in sidecars and a stub llvm-rc (removed after). v1 already had job object, EXE_SUFFIX names.
- 2 lah-brain.cpp portable (MappedFile, UTF-8 wide paths, binary stdio, std::_Exit, ggml_backend_load_all on Windows/Linux). macOS build + xray_live pass.
- 3 build-brain.ps1: dumpbin /exports -> .def -> lib /def -> cl. The b11476 zips ship DLLs only, no .lib. Links llama, ggml, ggml-base, ggml-cpu-x64 (exports ggml_cpu_init, ggml_get_type_traits_cpu).
- 4 fetch-llama-server.ps1 (vulkan default, cpu, cuda) + linux script builds brain with g++.
- 5 tauri.windows/linux configs (externalBin override, NSIS currentUser, embedBootstrapper). Arrays replace on merge, so base apple router is not forced.
- 6 ci-smoke.sh / .ps1. On Mac, brain steps PASS; add-model/test-model absent in this branch so those FAIL (other engineer).
- 7 ci.yml, release.yml (YAML valid via ruby). Smoke runs before the Vulkan installer build (needs CPU staging).
- 8 docs/WINDOWS.md rewritten.

## Findings / gaps
- No PowerShell on this Mac: the .ps1 files were never parsed or run.
- Dial path colon risk (C:\ with FNAME:SCALE) unverified.
- Brain on Vulkan/CUDA backends never run (macOS uses Metal via libggml).
- Linux: brain links libggml-cpu-x64.so while load_all may load another CPU variant; symbol interposition could make it use x64 routines (speed only).
- Model for CI smoke: Qwen2.5-0.5B-Instruct Q4_K_M (Apache-2.0, 491400032 bytes), pinned commit 9217f5db.
