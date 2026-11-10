# Version 2 review fixes

Fixing the findings in NOTES-v2-security-review.md (S1-S10) and NOTES-v2-ux-review.md (U1-U17).

## Done
- Started on main at 34f7f5b.
- S1 (blocker): paths::models_dir() is now always v2's own <data>/models (LAH_MODELS_DIR override). Version 1's folder is a read-only shared root (paths::shared_models_dir, HarnessConfig.shared_models_dir, ModelStore::with_shared_root, InstallSource::Version1). Downloads go to v2's folder; Harness::remove_model refuses a model only another app holds ("belongs to Local AI Harness 1"); Settings shows "Shared from Local AI Harness 1" instead of Remove (ModelRow.installed_elsewhere). Tests: store_installed version_1_folder_is_read_but_never_removed, version_2_models_folder_is_never_version_1s; harness_facade remove_model_never_deletes_version_1s_copy.
- S2: LAH_BRAIN and LAH_MODELS_DIR added to TESTING_ENV; release_builds_ignore_the_testing_env asserts find_brain_tool and models_dir ignore them after the scrub.

## Next
- S3 brain cancel, S4 brain/chat gate, S5 web-after-reading across messages.
- U1 scan prompt, U2 preview, U3 dial undo, U4 reset group, U5 markdown in word views.
- Cheap minors, then full test run, npm test/build, real-app E2E smoke.

## Findings / disagreements
