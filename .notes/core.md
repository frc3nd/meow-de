> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# core: runtime and function map

[Cargo.toml](../core/Cargo.toml) defines the unpublished Rust 2024 package `meow-core` and a single binary `meow-de`. `Cargo.lock` pins the resolved packages. `libc` supplies Linux process, time and file primitives; `notify` supplies recursive filesystem events; `serde` and `serde_json` handle documents; `dbus` supplies the session connection and typed arguments. There is no workspace-level crate or separate control daemon. `core/src/core.rs` loads the utility files using explicit `#[path]` declarations.

## follow one change

Suppose a user copies a module into a watched root:

1. `Watcher::listen` forwards a directory or card event to the closure in `mods::init`. The callback sets an atomic flag. Filesystem callbacks do not rewrite state themselves.
2. `wait` returns at the next check interval or a control request. `Runtime::check` takes the state directory lock. `Runtime::reload` first resolves any changes to the active roots and profile.
3. `Modules::refresh` consumes the dirty flag. `walk` finds `module.json`; `register` parses and may rename the directory. `State::update_modules` receives only serializable record fields. The complete card remains in memory.
4. `Profile::defaults` fills missing settings and `ntfy::sync_archives` reconciles stale questions. A changed card set queues `modules.changed`. The first or forced pass can save immediately. Later scans may still be pending on disk when clients receive an event.
5. After a successful check, `Bus::changed` prunes registrations and sends the public invalidation. `Bus::flush` delivers eligible events to specific connections. A failed check or missing bus discards that pass's queue. Clients can reread the registry.

This separation matters for debugging: a watcher event, validated card, successful profile write, persisted state and delivered signal are distinct points of failure.

## entry and terminal

| File | Functions and responsibilities |
|---|---|
| [main.rs](../core/src/main.rs) | `main` translates success or error to process status. `dispatch` validates UTF-8, extracts the global override, matches exact argument shapes, prompts for trash, and calls the appropriate subsystem. `--restart` sequences stop and background start. |
| [tui.rs](../core/src/tui.rs) | `show` clears terminal output when applicable and prints a snapshot. `reply` parses `yes ID` and `no ID`. `follow` spawns the attached input thread only on a terminal. `run` is the independent command loop with explicit start, stop and refresh. |

## [core.rs](../core/src/core.rs)

### startup and control

- `start_background` launches this executable with `--daemon-child`, propagating the explicit state path. The child uses a new process group, null stdin and stderr and a pipe for stdout. The parent forwards initial `warning: ` lines and waits for `ready` before printing the child PID. An error line or premature EOF means startup failed.
- `follow` installs the foreground log options. `run` blocks control signals, acquires the instance lock and wraps runtime failures in `core.fatal`. `run_core` records the previous clean flag, marks the session dirty, optionally attaches terminal input, logs the PID, tries the bus and drives checks, warnings, readiness, screen updates and shutdown.
- `instance_lock` checks for an existing owner before taking the state directory lock. It opens a single-link regular `core.lock`, acquires an exclusive lock, and stores the PID, descriptor number and state filename. The loop reacquires a lock if the held inode was unlinked.
- `Instance::current` distinguishes a free lock from an active owner and checks the requested state path. `paused` reads Linux process state `T`; `label` formats the result. `check_start` reports the verified incumbent's PID on duplicate launch.
- `Instance::process` obtains a pidfd and checks `/proc/<pid>/fdinfo/<fd>` for lock ownership and `/proc/<pid>/fd/<fd>` for the correct device and inode. `signal` selects the owner and handles suspended shutdown. `send` uses `pidfd_send_signal`. This avoids signaling a new process just because a PID was reused.
- Free functions `status`, `stop` and `reload` implement CLI control. `stop` polls the pidfd and verifies clean shutdown unless forced. `reload` requests SIGHUP. `notify` and `answer` serialize inbox operations with the state lock. `summary` calls `screen`, which combines the process label, profile, saved records, titles and pending notices. A standalone view discovers cards; an attached view can reuse the runtime registry.

### loop and IPC

- `control_signals` blocks SIGINT, SIGTERM and SIGHUP before worker threads start, then creates a close-on-exec Linux signalfd. `wait` polls it alongside the optional bus descriptor, respecting the state save deadline and profile debounce. A reload request wakes the loop without waiting out a long debounce. Loss of the bus is logged and disables that connection.
- `Runtime::start` loads base state, initializes log paths, resolves configuration, prepares directories, adjusts logging and installs module and profile watchers. `reload` compares availability probes, revisions and profile layers. It constructs candidate state, replaces affected watchers and carries forward old cards for comparison. `check` performs the coordinated pass described above. `shutdown` saves `clean: true` and logs `core.stop`.
- `Runtime::emit` queues a name and JSON value. `verify` checks enabled status and executable identity. `allows` intersects the profile grant with the card request. `Call::source` finds and revalidates the connection. `denied` constructs the standard access error.
- `Api::new` registers calls and events. `Api::call` binds a typed handler, permission, argument names, validation and XML. `Api::status`, `modules`, `card`, `register`, `log` and `reload` are the handlers. The latter sets a flag for the main loop. See the [complete wire contract](ipc.md).
- `Bus::open` sets up the private session connection, owner-change match and service name. `Bus::pump` bounds each batch to 64 messages, handles disconnect notices and respects no-reply calls. `Bus::call` selects the method or introspection response. `changed` handles public invalidation. `flush` drains runtime events. `send` validates each subscription and addresses the signal to the eligible peer.

## [stat.rs](../core/src/util/stat.rs)

| Functions | Role |
|---|---|
| `state_file`, `override_file`, `path`, `state_dir`, `default_logs` | Validate the one-shot override and locate the state, sibling files and fallback logs. |
| `initial_state`, `fill_missing_paths`, `migrate`, `is_module` | Build initial JSON, repair missing lists, convert old records and recognize module-shaped objects. |
| `home`, `xdg`, `resolve_one`, `resolve`, `accessible`, `defaults`, `invalid` | Resolve individual entries or lists, probe readable directories, expand user/system roots and report invalid input. |
| `State::load`, `reset`, `extend_paths`, `restore_configs`, `prepare` | Load disk plus baseline, rebuild effective lists, prepend profile paths, undo a cyclic config path and prepare owned roots. |
| `State::system`, `modules`, `configs`, `logs`, `profile`, `records` | Query source ownership, active roots, selection and saved module entries. |
| `State::update_modules`, `select`, `clean`, `mark` | Reconcile records, persist selection, read and change the session marker. |
| `State::lock`, `changed`, `paths_changed`, `interval`, `flush`, `sync`, `save` | Coordinate directory edits, detect changes, schedule and perform writes. `revision` reads inode and ctime; `merge` recursively reconciles base, local and disk values. |
| `show_state`, `edit_paths`, `State::check_trash_target`, `trash` | Present saved or resolved data, edit registered paths, guard targets and invoke `gio trash`. |

## [mods.rs](../core/src/util/mods.rs)

- `Kind` and `FIELDS` define field types and scoped aliases. `Card::parse` validates IDs, required values and ambiguous aliases. `get` handles the full card, pointer and dot lookups. `text` reads a string. `profile` and `theme` expose just their defaults to configuration code.
- `Card::requests` tests a named access list. `binary` resolves the native entry point. `mismatch` compares target and package versions. `title` formats optional metadata and the warning for terminal views.
- `init` installs listeners; `affects_cards` filters changes. `Modules::check` verifies the watcher. `refresh` rescans when dirty, logs new issues, posts notices, updates serialized state and compares full cards. Failed directory walks set the flag again.
- `modules` dispatches the CLI forms. `discover` provides a scan with stderr diagnostics. `walk` traverses ordered roots and grouped directories. `register` reads one file, checks collisions, optionally renames and inserts the winner into the ordered `Cards` map. This filesystem registration is independent of `Api::register`.

## [conf.rs](../core/src/util/conf.rs)

- `Settings::default` supplies theme, debounce, paths and module map. `parse_settings` checks the JSON and interval. `available` finds profile directories by root priority. `choose_profile` and `random_index` select a fallback. `working_state` resolves state for offline callers.
- `resolve` follows same-name `core.json` layers, using `overlay` to merge JSON objects and tracking canonical paths to stop cycles. `init` creates required user containers, installs the config watcher, restores missing files, selects the profile and resolves the theme. `theme_dir` validates the name and chooses a writable-side location.
- `Profile::enabled` and `Resolved::enabled` consult `Settings::enabled`. `Profile::theme`, `allows`, `toggle` and `log` expose the active theme, check a grant, write enablement and report configuration loads.
- `Profile::missing`, `reselect`, `changed` and `matches` distinguish disappearing directories, missing files and layer edits. `needs_defaults`, `interval` and `refresh` expose pending work, pace the loop and ensure the theme directory exists.
- `Profile::register_modules` seeds enable flags. `write` rechecks the previous contents before replacing the active layer and updating memory. `defaults` fills missing per-module files via `write_default`.
- `edit_profile` validates the requested operation, uses `write_clean` or `copy_dir`, checks copied/selected settings with `validate_profile`, and publishes a staged directory. `archives` collects sorted, deduplicated paths for settings whose module is absent.

## [wtch.rs](../core/src/util/wtch.rs)

`Watcher::listen` attaches recursive listeners without following symlinks. It ignores ordinary access events but passes close-after-write. `require` records directories to keep present. `Root::check` compares a held directory handle to the current path by device and inode. `Watcher::check` reattaches replacements, synthesizes remove/create callbacks and repairs required directories.

`rename_new` uses `RENAME_NOREPLACE` to preserve an occupied destination. `ensure_dir` creates parents. `replace_file` delegates to `replace_checked` with a no-op precondition. `replace_checked` writes and syncs a sibling temporary file, checks the precondition, renames and syncs the parent. `restore_file` creates missing files exclusively and leaves existing files alone.

## [logr.rs](../core/src/util/logr.rs) and [ntfy.rs](../core/src/util/ntfy.rs)

`Level::label` selects names and colors. `timestamp` builds UTC text. `Output::parse`, `accepts` and `print` implement terminal selection and formatting. `follow` installs live output, `init` chooses roots and `startup_failure` prepares a diagnostic fallback. `log` serializes an `Entry` and tries `append` in priority order. `Cursor::read` tracks progress per file. `show_logs` handles closed pipes; `view` merges history and follows changes. The writer deliberately avoids a watcher that would log its own writes.

`Inbox::load`, `save` and `push` read, replace and extend the notice list. `post` validates source and text. `sync_archives` reconciles outstanding cleanup questions with discovery. `answer` rejects stale IDs, rechecks destructive operations and records the result. `display` renders unanswered items and any affected filenames. See [data and recovery](data.md) for the formats.
