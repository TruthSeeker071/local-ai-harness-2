# Integration of v2/byom, v2/ui-models, v2/xplat

## Done
- Merged v2/byom (build + npm build green), notes in docs/notes/NOTES-byom.md.

- Merged v2/ui-models (npm build, npm test 34, cargo build green).

- Merged v2/xplat (cargo build, npm build green). Notes files in docs/notes/.

- Assistant.icon: short lowercase icon name or empty (max 24); old emoji icons cleared on load/import so old settings are not moved aside (test in controls_changes.rs).
- Contract check: command names, arg names, event shape all matched. Gap fixed: TS ModelRow lacked unavailable_reason; added and shown in Settings and Controls > Models.
- New tests: tests/custom_json.rs (field names of GgufInfo, Quality, TestResult, CustomSource, CustomModel, CustomPreview) and ModelRow fields test in commands.rs.

## Next
- Full verification: cargo test --workspace (live), npm test/build, ci-smoke, real-app smoke, win/linux cargo check.

## Findings
- Strict icon validation alone would have moved old settings files with emoji icons aside (all settings lost); fixed by clearing legacy icons before validating.
