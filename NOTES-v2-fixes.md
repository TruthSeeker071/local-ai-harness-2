# Version 2 review fixes

Fixing the findings in NOTES-v2-security-review.md (S1-S10) and NOTES-v2-ux-review.md (U1-U17).

## Done
- Started on main at 34f7f5b.
- S1 (blocker): paths::models_dir() is now always v2's own <data>/models (LAH_MODELS_DIR override). Version 1's folder is a read-only shared root (paths::shared_models_dir, HarnessConfig.shared_models_dir, ModelStore::with_shared_root, InstallSource::Version1). Downloads go to v2's folder; Harness::remove_model refuses a model only another app holds ("belongs to Local AI Harness 1"); Settings shows "Shared from Local AI Harness 1" instead of Remove (ModelRow.installed_elsewhere). Tests: store_installed version_1_folder_is_read_but_never_removed, version_2_models_folder_is_never_version_1s; harness_facade remove_model_never_deletes_version_1s_copy.
- S2: LAH_BRAIN and LAH_MODELS_DIR added to TESTING_ENV; release_builds_ignore_the_testing_env asserts find_brain_tool and models_dir ignore them after the scrub.
- S3: brain jobs are streams (StreamKind::Brain via open_brain in commands_v2.rs), so Stop and quitting reach them. Harness::brain_scan_until / build_dial_until race the job against the token; dropping it kills lah-brain (kill_on_drop) and a RemoveOnDrop guard deletes a half-written dial file. Tests: brain_facade stopping_a_brain_job_kills_the_tool_and_saves_nothing (fake hanging tool), state stop_and_quit_reach_brain_jobs.
- S4: Harness.engine_gate (tokio RwLock). respond, branch, tokenize, next_words and speed_test take a shared turn (engine_turn; waits with a BrainProgress line "Waiting for the brain scan or dial build to finish", cancellable); brain jobs take it alone (engines_alone, after BRAIN_JOB) and wait for answers in progress before stopping engines. Chat shows the waiting line (LiveState.waiting). Brain jobs always take it alone, even when they would fit beside the engine: a message could otherwise switch to a bigger model mid-scan. Test: brain_facade a_message_waits_for_a_running_brain_job_instead_of_loading_a_second_copy.
- S5: RespondRequest.files_read_earlier and Reply.files_read. respond pre-marks the task's registry (ToolRegistry::mark_files_read) when the message has attachments or files were read earlier in the chat; the UI (filesReadEarlier in chat/controller.ts) and CLI chat send it from earlier replies and attachments. Reason text now says "read or attached earlier in this chat"; knob text narrowed (non-web tools set to Allow are not covered, said plainly). Tests: controls_tools files_from_earlier_in_the_chat_keep_web_fetches_asking, harness_v2_fake files_read_in_a_chat_carry_over_to_its_next_messages.
- S9 (second half): a read counts only after it succeeded, so the lead's planning list_dir with no shared folder no longer makes every later fetch ask with an untrue reason (same test, "a failed read is not a read").
- U1: BrainTarget.prompt (the answer's PromptXray.rendered). The scan then reads that text plus the answer so far (lah-brain's plain-text path, special tokens parsed), not the message alone; the first scan note says which (SCAN_READS_THE_ANSWER_TEXT / _MESSAGE_ONLY), and the X-ray brain tab says it next to the Run button. Fallback to the message alone when the stored prompt was shortened or the answer had thinking notes (scannablePrompt in xray/model.ts). Live check on the 2B: answer "The" 0.998, scan of the rendered prompt "The" 0.998. Tests: brain_facade a_scan_of_an_answer_reads_the_exact_text_the_model_read (fake tool records the request), live_scan_of_an_answer_matches_its_first_word, xray.test.mjs scannablePrompt.

## Next
- U2 preview, U3 dial undo, U4 reset group, U5 markdown in word views.
- Cheap minors, then full test run, npm test/build, real-app E2E smoke.

## Findings / disagreements
