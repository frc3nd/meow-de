> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# verification

Run from the repository root. Cargo uses separate manifests. `--locked` keeps their recorded dependency resolutions. Add `--offline` when all dependencies are cached.

```sh
cargo fmt --manifest-path core/Cargo.toml --check
cargo build --locked --manifest-path core/Cargo.toml
cargo test --locked --manifest-path core/Cargo.toml
cargo clippy --locked --manifest-path core/Cargo.toml --all-targets
cargo check --locked --manifest-path my/modules/frc3nd.dependency-provider/Cargo.toml
```

Pause baseline: **4 core unit tests and 32 integration tests**. The `bus` test runs a second copy of itself inside `dbus-run-session`. The nested result is part of the 32. If that executable is missing the test can skip its bus exercise. Confirm a nested success when testing IPC. The provider check only verifies compilation. It cannot demonstrate interoperability with the current core.

## unit tests

| File | Test | What it protects |
|---|---|---|
| `stat.rs` | `three_way_merge_keeps_independent_changes_and_manual_conflicts` | Simultaneous local and disk changes. |
| `stat.rs` | `preserves_search_order` | Root priority during expansion. |
| `stat.rs` | `rejects_missing_or_invalid_paths` | Invalid path forms and empty lists. |
| `wtch.rs` | `routes_nested_changes_and_reattaches_after_deletion` | Recursive delivery and replacement of a watched root. |

## integration tests

[watch.rs](../core/tests/watch.rs) exercises the built `meow-de` binary. `TestCore::drop` kills and reaps a test child and removes its temporary home. `launch` prepares isolated input and starts a foreground child. `wait_for` bounds asynchronous checks. `read` parses a snapshot if available. `command` runs an isolated CLI invocation; `ctl` wraps path edits. `jsonl` decodes complete output lines. Some cases build a custom environment or daemon explicitly.

| Test | Scenario |
|---|---|
| `foreground_logs_are_filtered_but_disk_retains_the_full_session` | Live filtering, PID, timestamps, shutdown and full history. |
| `logs_support_exactly_six_levels_and_ignore_bad_lines` | Six accepted levels, malformed lines and invalid filter arguments. |
| `malformed_state_still_allows_fatal_log_inspection` | Preserve broken input and make the fatal event readable. |
| `changing_primary_log_directory_redirects_new_events` | Live log path changes and merged history. |
| `standalone_tui_and_persistent_questions_do_not_start_core` | Offline inbox and terminal view. |
| `legacy_state_migrates_and_profile_paths_are_live` | Old registry conversion and active path changes. |
| `archive_confirmation_is_cancelled_when_module_returns` | Stale cleanup approval must not trash restored settings. |
| `first_start_prefers_existing_named_profile_and_failed_copy_is_not_published` | Profile fallback and staging failure. |
| `clean_copy_and_live_profile_switch` | Fresh defaults versus copies and switching while running. |
| `offline_profile_creation_uses_cards_without_renaming` | Nonmutating card discovery during profile creation. |
| `shutdown_interrupts_long_intervals` | Stop promptly despite debounce. |
| `trash_needs_confirmation_and_rolls_back_on_failure` | Destructive action consent and failed trash recovery. |
| `repairs_missing_paths_and_creates_default_profile` | Missing lists and first-run settings. |
| `repairs_only_empty_paths_and_falls_back_to_an_existing_profile` | Preserve existing choices while repairing missing ones. |
| `bus` | Real isolated bus, typed introspection, invalid arguments, executable registration, per-connection authorization, log source, grant changes, reload, three addressed events and revocation. |
| `button` | Compact and mixed aliases, custom fields, JSON lookup, theme seeding, offline enable/disable. No UI runtime is required. |
| `invalid` | Missing entry point field, duplicate aliases, blank version, empty `main` and diagnostics. |
| `discovers_renames_and_tracks_module_defaults` | Directory normalization, card changes and preservation of settings. |
| `startup_scan_skips_invalid_cards_and_never_replaces_directories` | Invalid IDs, occupied targets and valid neighbors. |
| `changes_working_paths_without_restarting` | Watchers follow current roots. |
| `offline_edits_preserve_priority_and_reject_invalid_updates` | Path ordering and refused edits. |
| `deleting_selected_profile_updates_state_and_notifies_once` | Persist fallback and avoid duplicate warnings. |
| `deleting_only_core_json_preserves_selected_profile` | Restore a missing file from memory. |
| `restores_xdg_roots_and_live_profile_settings` | Directory recovery and live settings. |
| `uses_selected_profile_from_secondary_root` | Selection across configuration roots. |
| `xdg_defaults_ignore_project_cwd_and_leave_system_roots_untouched` | XDG precedence and system-source protection. |
| `duplicate_start_identifies_paused_owner_and_stop_resumes_it` | Correct PID, suspended owner and graceful stop. |
| `control_reloads_without_waiting_for_debounce_then_stops_cleanly` | Immediate control signals and clean marker. |
| `controls_reject_a_different_state_and_a_tampered_lock` | Refuse mismatched or unverified control targets. |
| `custom_file_survives_daemon_launch_and_tracks_shutdown` | Background override propagation and state lifecycle. |
| `profile_chain_inherits_settings_detects_cycles_and_tracks_missing_roots` | Layering, root precedence, cycles and returning volumes. |
| `pending_scan_merges_manual_changes_and_preserves_invalid_edits` | Delayed persistence and preservation of manual input. |

## gaps to keep visible

Use the [disposable run](readme.md#first-run-in-a-disposable-workspace) for a manual smoke test. For IPC, inspect the service from the same private session using [these calls](ipc.md#inspect-a-running-instance). Test loss of the bus separately from core shutdown. For new privileged methods check missing registration, a second connection, absent request, absent grant, wrong types, extra arguments and live revocation.

The suite does not establish desktop compatibility, process supervision, sandboxing, package installation, production reliability or performance. The proposed provider rewrite will need its own fixtures and a test for a client that encounters a new bus owner while an approval is pending.
