# QA backend pass (final, before GitHub)

Scope: crates/harness-core, crates/harness-cli, app/src-tauri/src, native/lah-brain, scripts. app/src is someone else's.

## Done
- Read custom.rs, v2_models.rs, commands_models.rs, store paths, engine start/stop, brain jobs, dial args.

## Findings (bug -> status)
- custom.rs kv_bytes_per_token multiplies header numbers unchecked: hostile GGUF panics (debug) or wraps to a tiny number (release). -> FIXED 9e42663 (test custom::tests::absurd_shape_numbers...)
- llama-server b11476 splits --control-vector-scaled at every ':' (proved: "C:\...\x.gguf:1.0" is refused). Every Windows dial path has "C:", so any dial stops the engine from starting on Windows. -> FIXED 4a4a114 (xray_tool dial_args_skip_paths_with_a_colon; Windows uses data-folder-relative path + cwd)
- catalog.rs: a network catalog may set files[].local_path or use a "my-" id (reserved for the user's own models). -> FIXED e7510ba (catalog_tests ...cannot_claim_local_files_or_user_ids)
- Windows canonicalize gives \\?\C:\ paths saved/shown for added files -> FIXED 28cd1af
- "huggingface.co/..." without https was misread as org huggingface.co -> FIXED 4d0ca49
- scripts/ci-smoke.sh.bak stray file -> removed cf40ca2

## Verification
- cargo test --workspace (LAH_LLAMA_SERVER=target/debug/llama-server): 513 passed, 0 failed, 3 ignored (508 before + 5 new).
- cargo check harness-core + harness-cli --all-targets for windows-msvc and linux-gnu: clean. Needs the aws-lc build-script override:
  --config "target.T.aws_lc_0_45_0.rustc-link-lib=[]" --config 'target.T.aws_lc_0_45_0.rustc-cfg=["universal"]' --config 'target.T.aws_lc_0_45_0.include="/tmp"'
- clippy (mac + windows) on harness-core: no warnings in changed lines (3 older ones elsewhere).

## Accepted, not changed
- Download redirects follow reqwest defaults (any host): only HF itself could redirect; overrun is checked; sha256 unknown for added links.
- Link revision (blob/<branch>) is ignored, always resolve/main: a non-main file 404s with a plain message.
- File path parts with ':' in a link (Windows alternate streams) stay inside models/<id>/.
- paths.rs app_data_dir doc names the v1 id; code uses v2 id (doc nit).

## Next
- Done. Final report.
