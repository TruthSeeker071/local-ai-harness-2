# v2/brain progress notes

## Status: tasks 1-4 done; only the save_controls-dependent facade test waits for integration.

## Done
- native/lah-brain/lah-brain.cpp: scan + steer on bundled llama.cpp b11476 (headers in native/lah-brain/include, fetched for tag b11476).
- scripts/build-brain.sh (clang++, ad-hoc sign, rpaths @executable_path/../Frameworks and @loader_path/lib), called from scripts/fetch-llama-server.sh (both paths); externalBin "binaries/lah-brain" in tauri.conf.json.
- Evidence on Qwen 3.5 2B in docs/brain-evidence/ (Paris emerges at layer 20; cheerful/gloomy dial shifts tone both ways at +-1.5, layers 12-17; strength sweep -4..+4).
- crates/harness-core/src/xray.rs: find_brain_tool, find_brain_tool_beside (also the llama-server's folder), scan(_with), build_dial(_with), dial_args, run_tool (timeout, kill on drop, stderr tail, progress lines).
- tests/xray_tool.rs: 10 pass (dial_args, request checks, fake tool parsing/errors/progress/timeout/kill on drop).
- tests/xray_live.rs: 2 pass on 2B (Paris emerges >= layer 12, dial build then scan with it).
- harness/v2_brain.rs: brain_scan (tool renders the chat template, thinking off), build_dial, delete_dial; one brain job at a time (static mutex); stops Helper+Main engines when the job would not fit beside them (memory.rs, model counted twice, unknown engines count as not fitting); dial ids slugged and unique; recommended strength clamped to 0..4.
- v2_brain unit tests: 4 pass. tests/brain_facade.rs: 4 pass, 1 ignored (build+delete need save_controls).

## Next / after integration
- Run `cargo test --test brain_facade -- --ignored` once v2/core's save_controls is merged.
- If v2/engine's ChatClient::apply_template lands, could fall back to it for models whose template libllama's built-in renderer does not know.

## Decisions / findings
- Control vector: direction.N for N=1..n_layer-1 (layer 0 cannot be steered by llama.cpp); stored diff divided by number of recommended layers; lah.layer_start/lah.layer_end stored in the file; directions are zero outside that range (2026-11-08) so llama-server's single union range keeps each dial on its own layers (verified: range 1-23 and 12-17 give the same +1.5 answer word for word).
- Scan memory estimate: file + KV for 2304 tokens + overhead + 400 MB working space.
