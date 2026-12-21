# Final fix report
Items 1-7 done. Auto line starts at -38 (gate.rs, voice_prefs.rs, test renamed); head_text is welcome-only; stale room.rs doc removed; App sounds volume reverts to saved value on failed save (try_set wrapper); read_to_head skips non-Read groups (read_blocked + unit test; threads mark_open_read already filtered Read); voice.md corrected (18 dB, -38..-30, ring at 0 %, half a second); 10 Linux native voice-settings goldens re-blessed (png+txt), unblessed run passes.
Tests: voice_settings 33 ok, timeline 59 ok, dilla-client lib 1027 ok, dilla-media lib 233 ok, audio gate 1 ok, clippy -D warnings clean.
Concerns: no macOS native reference set exists (only references/linux); cargo fmt --all touches unrelated dilla-media/src/lib.rs (reverted, not mine).

## Round 2 (item 1 completion)
Re-blessed user-settings-in-call, user-settings-save-failed (stale -48 dB, no App sounds volume row) and user-settings-search-results (the "ring" search now also finds the App sounds volume row: 2 results). No other reference .txt holds "-48 dB" or a Voice section without the row. TOLERANCES.md 144-148 updated (-38, floor+18, -38..-30, renamed test). user_settings (46 ok, 1 ignored) and voice_settings (33 ok) pass unblessed. target incremental pruned.
