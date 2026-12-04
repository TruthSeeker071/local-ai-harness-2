# Bring your own model: backend notes (branch v2/byom)

## Done
- custom.rs (GGUF reader, types, store, to_entry, estimate_quality, parse_hf_link), ModelFile.local_path, InstallSource::Custom
- harness/v2_models.rs facade, catalog merge in Harness::catalog(), scoreboard label, missing-file filter in picker

## Next
- tests (gguf, links, store/facade, fake HF server, live), CLI commands, Tauri commands_models.rs + ModelRow, docs/APP_CONTRACT.md

## Findings
- TypeScript (v2types.ts / index.ts) left to the UI engineer (task says do not touch app/src).
- tests written and passing: custom_gguf (11), custom_links (6), custom_facade (11, incl. live)
- CLI add-model/remove-model/test-model + models marks custom; cli_models test passing
- Tauri commands_models.rs + ModelRow + docs/APP_CONTRACT.md done; next: full workspace test run
