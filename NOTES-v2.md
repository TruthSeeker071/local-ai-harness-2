# v2/brain progress notes

## Done (from earlier interrupted runs, reviewed 2026-11-08)
- native/lah-brain/lah-brain.cpp: scan + steer on bundled llama.cpp b11476 (headers in native/lah-brain/include).
- scripts/build-brain.sh, called from scripts/fetch-llama-server.sh; externalBin "binaries/lah-brain" in tauri.conf.json.
- Evidence on Qwen 3.5 2B in docs/brain-evidence/ (Paris emerges at layer 20; cheerful/gloomy dial shifts tone both ways at +-1.5, layers 12-17).
- crates/harness-core/src/xray.rs: find_brain_tool, scan(_with), build_dial(_with), dial_args, run_tool (timeout, kill on drop, stderr tail).

- tests/xray_tool.rs (10 pass: dial_args, request checks, fake tool parsing/errors/progress/timeout/kill on drop); tests/xray_live.rs (2 pass on 2B: Paris emerges >= layer 12, dial build + scan with it).

## Next
- harness/v2_brain.rs: brain_scan, build_dial, delete_dial; brain_*.rs tests.

## Decisions / findings
- Control vector: direction.N for N=1..n_layer-1 (layer 0 cannot be steered by llama.cpp); stored diff divided by number of recommended layers.
