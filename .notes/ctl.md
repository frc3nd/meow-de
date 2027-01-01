> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# command reference

The binary is `meow-de`. The package is `meow-core`. `ctl` means the control commands built into that binary. See [main.rs](../core/src/main.rs) for the actual argument patterns. In the tables, prepend `meow-de` to each invocation. Brackets mean optional arguments; uppercase words stand for values.

`--state-file FILE` can appear once anywhere. The dispatcher removes the first pair before matching the command. Repeat it on every invocation, including the viewer, profile commands and the standalone TUI. A relative state filename becomes absolute immediately. A relative `./` root *inside* the file still depends on the invoking working directory. Arguments must be UTF-8. Errors normally go to stderr with a nonzero exit code.

## control

| Invocation | Effect |
|---|---|
| no arguments | Show a standalone TUI. With nonterminal stdin, print one snapshot and exit. |
| `-h`, `--help` | Print usage. |
| `-v`, `--version` | Print the Cargo package version. |
| `core --start` | Spawn the background core. Report its PID after the first successful check. |
| `core --start -f [OPTIONS]`, `core --start --follow [OPTIONS]` | Run in the foreground with live logs. Ctrl+C shuts down this core. |
| `core --start -t` | Run in the foreground with the attached terminal view. Ctrl+C shuts down this core. |
| `core --status` | Inspect the lock. A live instance reports `running` or `paused`, PID and state path. |
| `core --stop` | Send SIGTERM, then SIGCONT if suspended. Wait up to five seconds and check `clean`. |
| `core --stop -f`, `core --stop --force` | Send SIGKILL. Unsaved changes can be lost. The next launch can warn of an unclean exit. |
| `core --restart` | Stop gracefully, then start in the background using the caller's environment. Requires a running instance. |
| `core --reload` | Send SIGHUP. A successful response confirms delivery of the request. Check logs for the outcome. |

Standalone input: `start`, `stop`, Enter to redraw, `yes ID`, `no ID`, `q` or EOF to leave. Ctrl+C in this view leaves a background core alive. The attached view accepts answers while the core runs. If a second start fails, the PID in the diagnostic belongs to the lock owner. Ctrl+Z can suspend a foreground process; use `core --status` and ordinary `core --stop` before considering force.

## state and paths

`KIND` is `modules`, `configs` or `logs`. `TARGET` is one argument such as `'modules:~/dev/modules'` or `'logs:./my/logs'`. Quote paths containing spaces.

| Invocation | Effect |
|---|---|
| `core --state` | Print the loaded state document as JSON, including in-memory repairs performed on load. The running registry may be ahead of disk. |
| `core --state -p [KIND]` | Print all effective search roots or one array after resolving the profile. |
| `core --state set TARGET` | Insert or move a registered root to the front of the base list. |
| `core --state add TARGET` | Append a root unless already registered. |
| `core --state remove TARGET` | Unregister only. Files stay in place. |
| `core --state trash TARGET [--confirm]` | Unregister and move the directory **and its contents** to the desktop trash. Interactive input accepts `y` or `yes`; otherwise explicit confirmation is required. |

You cannot remove the last base root. Edits change `state.json`; a profile may still prepend another root. `trash` checks canonical paths, protected ancestors and overlaps with registered base paths. It saves the removal before running `gio trash` and tries to restore the entry if that command fails. There is no permanent deletion fallback. See [data](data.md) before changing an active mount.

## modules and profiles

| Invocation | Effect |
|---|---|
| `core --modules` | Discover cards on disk and print ID, enable flag, optional display text and core version mismatch. |
| `core --modules --enabled` | Filter by the selected profile. This says nothing about running processes. |
| `core --modules --scan` | Ask a running core to reload. Offline, prepare roots, discover and rename modules, seed defaults, update state and print a count. |
| `core --modules ID --card [KEY]` | Print the complete parsed card or one JSON value. A missing key or unknown module fails. |
| `core --modules ID --enable`, `core --modules ID --disable` | Write `modules[ID].enable` for a discovered module in the active profile. No process starts or stops. |
| `--profile create NAME [--select]` | Stage a clean profile using current cards, disabled by default. Optionally select it. |
| `--profile copy NAME [--select]` | Recursively copy the active profile and validate it. Theme files remain shared. Links and special files fail the copy. |
| `--profile select NAME` | Validate an existing profile and save the selection. |

Examples from the repository root, using the [development data](../my/configs/profiles/frc3nd/core.json):

```sh
./core/target/debug/meow-de --state-file ./my/state.json core --modules
./core/target/debug/meow-de --state-file ./my/state.json core --modules frc3nd.example-module --card version.modl
./core/target/debug/meow-de --state-file ./my/state.json core --modules frc3nd.example-module --card /people/authors/0
```

## logs and inbox

`core --logs [SOURCE] [-f|--follow] [--last N] [OPTIONS]` reads existing files even after shutdown. The source matches exactly. `--last N` applies after filtering, once. `--last 0 -f` starts at new records. Ctrl+C stops only this viewer.

`OPTIONS` also work after `core --start -f`:

| Option | Meaning |
|---|---|
| `--level LIST` | Include exact comma-separated levels, e.g. `info,warn,error`. No threshold, spaces or empty entries. |
| `--exclude LIST` | Remove these levels after inclusion. |
| `--no-date`, `--no-data` | Hide the date, keeping time and event data. The second spelling is a legacy alias. |
| `--no-color` | Suppress ANSI colors. Nonterminal output and `NO_COLOR` also disable color. |
| `--raw` | One JSON object per line, retaining UTC timestamps. A filtered-out startup PID is printed separately on stderr. |

`--ntfy send SOURCE TEXT` posts a notice. `--ntfy ask SOURCE TEXT` posts a question. Both print a numeric ID. `--ntfy answer ID yes` or `--ntfy answer ID no` persists an answer. The source is supplied by the CLI user. It carries no IPC authorization. Check the listed files before approving an archive question: that operation uses `gio trash`.

## compatibility and unfinished commands

- `--start` starts in the background. **`--start -f` opens the attached TUI**, whereas `core --start -f` follows logs. Legacy `--start -fl [OPTIONS]` follows logs.
- `--stat ACTION TARGET` forwards to the same path editor. `--stat trash TARGET --confirm` and `--stat remove TARGET --trash` both request confirmed trash.
- `--daemon-child` is the internal startup handshake. `--conf` is reserved and returns an error.
- **Drafts only:** `core --modules --running`, per-module `--start`, `--stop`, `--restart`, module import/export, `core --config`, and `core --notify`. The proposed settings UI covered get/set, editor, reset, session history, profile/theme creation and selection, per-module overrides and bundles. The proposed inbox covered pending items, history, details, delivery and answers. The implemented commands are the ones above.
