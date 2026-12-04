# QA backend pass (final, before GitHub)

Scope: crates/harness-core, crates/harness-cli, app/src-tauri/src, native/lah-brain, scripts. app/src is someone else's.

## Done
- Read custom.rs, v2_models.rs, commands_models.rs, store paths, engine start/stop, brain jobs, dial args.

## Findings (bug -> status)
- custom.rs kv_bytes_per_token multiplies header numbers unchecked: hostile GGUF panics (debug) or wraps to a tiny number (release). -> fixing
- llama-server b11476 splits --control-vector-scaled at every ':' (proved: "C:\...\x.gguf:1.0" is refused). Every Windows dial path has "C:", so any dial stops the engine from starting on Windows. -> fixing
- catalog.rs: a network catalog may set files[].local_path or use a "my-" id (reserved for the user's own models). -> fixing

## Next
- Fix the three, tests, then remaining scenarios.
