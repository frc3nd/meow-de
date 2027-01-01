> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# data ownership and recovery

The shortest way to diagnose a missing module is to compare three views. `core --state` reads the saved registry, `core --modules` scans the effective roots now, and the bus method `modules()` returns the running core's last scan. They can differ during a pending save, after a failed reload, or if the clients started with different environments.

## state and search order

Example after a normal shutdown, with one module and the default XDG roots:

```json
{
  "clean": true,
  "profile": "work",
  "paths": {"modules": ["default"], "configs": ["default"], "logs": ["default"]},
  "demo.panel": {"path": "/example/modules/demo.panel", "status": "inactive", "pid": null}
}
```

`stat.rs` builds initial state in code. The normal location is `$XDG_STATE_HOME/meow-de/state.json`. There is no `core/state.json` template and cleaning the Cargo build directory does not reset the normal state. `--state-file` rejects a symlink, an option-like name, missing filename and the reserved sibling names `notifications.json`, `core.lock`, `core.jsonl`. The directory of the chosen state file determines the lock and inbox. Two filenames in one directory share these resources.

For a **new** custom state file each list starts with `./my/<kind>` then `default`, even if the state file is elsewhere. Missing, null or empty lists in an existing document are repaired with `["default"]`. A legacy `module_id` object is migrated to top-level records. Back up the original before experimenting with migrations.

1. A root is an absolute path, `~` or `~/…`, `./…` relative to the process working directory, or `default`. Bare relative names are invalid. The core does not evaluate arbitrary shell expressions.
2. `default` expands at its position to the user root and accessible system sources shown in the [deployment tree](../docs/trees.md#deployment-and-runtime-files). XDG home variables must be absolute. Custom roots are canonicalized and deduplicated in priority order. An unreadable or absent custom root produces a warning and remains registered for later probes.
3. If no root is usable, the core falls back to defaults. It creates missing user defaults. It does not intentionally create a missing custom mount or populate system directories. `core --state -p` shows the result after profile inheritance.
4. The registry uses the first successfully registered ID. Config lookup selects a profile by name. Logs append to the first writable file; the viewer reads all effective log roots.

### writes and conflicts

`core.lock` is held for the life of the core. `State::lock()` independently locks the parent directory during coordinated edits because replacing a JSON file changes its inode. `clean` becomes false on startup, true after graceful shutdown. A previous false value triggers a warning. A PID in an old JSON record is never enough to authorize a signal.

Profile selection, path edits and clean markers save immediately. Registry updates normally wait about three seconds; startup and a forced reload can flush sooner. The core compares inode and change time, merges its original snapshot, in-memory changes and current disk document, then checks the revision again before replacement. Independent fields survive. Manual conflicting values normally win except for `clean` and the live registry's `path`, `status`, `pid`. Unrelated fields on retained records are preserved. Removing a card removes its registry record on a successful scan.

Malformed input is an error. Save a copy, correct the JSON and reload. Deleting the state file while running can cause the in-memory state to be written back. An atomic replacement uses an exclusive temporary file, file sync, revision check where applicable, rename and directory sync. Multiple files are not one transaction.

## profiles and themes

`profiles/<name>/core.json` controls that profile. A minimal file is `{}`. Default theme: `default`. Default debounce: 100 ms; zero is invalid. The old key `watch_debounce` is accepted. `modules` is an object keyed by literal IDs, including dots. A typical layer:

```json
{
  "theme": "night",
  "debounce": 100,
  "paths": {"configs": ["~/studio"], "modules": ["~/widgets"]},
  "modules": {
    "demo.panel": {
      "enable": true,
      "permissions": ["log"],
      "subscriptions": ["theme.changed"]
    }
  }
}
```

- The selected name belongs to `state.json`. The extra `profile` field in the sample `my/configs/profiles/frc3nd/core.json` does not choose a profile. Its empty path strings are filtered. Both sample modules are disabled.
- Selection prefers the saved name. If it is unavailable and alternatives exist, the chooser excludes `default` when possible and randomly selects a remaining name. If none exist it creates `default`. System profiles can seed a writable user copy.
- The example above can lead to `~/studio/profiles/<name>/core.json`. Each deeper layer prepends its own roots and overlays fields recursively. Missing fields are inherited, arrays and scalars replace earlier values. Canonical file paths detect cycles; a warning ends traversal. The selected writable layer receives edits. Be careful when granting a list: a deeper array replaces the whole earlier array.
- A new module gets `enable: false` unless a setting exists. The legacy `enabled` boolean is recognized. `--enable` and `--disable` edit the profile. They do not spawn a program. [IPC](ipc.md) explains the two grant arrays.
- `config.profile` seeds `profiles/<name>/<id>.json`; `config.theme` seeds `themes/<theme>/<id>.json`. A missing section needs no file. An empty object creates `{}`. Existing edits survive card changes. Deleting one of these files allows regeneration from the current card. An empty theme name disables the theme directory; otherwise the name must be a single normal path component.
- Deleting only `core.json` allows restoration from the last loaded bytes. Removing the active profile directory triggers reselection, persistence and a notice. When the sole `default` disappears the runtime tries to recover its last settings. Profile creation and copying use a staging directory and publish without replacing an existing target.

## module cards

`module.json` must be strict JSON. The commented example in the [module draft](../my/modules/frc3nd.example-module/readme.md) is explanatory. [empty.card.md](../my/modules/frc3nd.example-module/empty.card.md) shows both vocabularies; the blank required values need filling. The [example card](../my/modules/frc3nd.example-module/module.json) includes a custom `some_parameter` and declares `./main` without providing that executable.

| Long key | Compact key | Rule |
|---|---|---|
| `id` | `id` | Required nonempty string. ASCII letters, digits, `.`, `_`, `-`. No leading dot. `core`, `profile`, `paths`, `module_id`, `clean` are reserved. |
| `version` | `ver` | Object with both required strings below. A bare version string is obsolete. |
| `version.core` | `ver.core` | Nonblank target core version. Mismatch is displayed. |
| `version.module` | `ver.modl` | Nonblank module version. |
| `main` | `main` | Required string. Discovery permits an empty value. Native registration checks the actual file. |
| `config` | `conf` | Optional object. |
| `config.profile` | `conf.prfl` | Optional object containing behavior defaults. |
| `config.theme` | `conf.them` | Optional object containing appearance defaults. |
| `access` | `accs` | Optional object. |
| `access.permissions` | `accs.perm` | Optional array of requested rights. |
| `access.subscriptions` | `accs.subs` | Optional array of requested event names. |
| `name` | `name` | Optional display string. |
| `description` | `desc` | Optional display string. |

Long and short spellings can be mixed across levels. Supplying both aliases for one field at the same level is rejected. Dot lookup understands aliases in known scopes and numeric indices in arrays. JSON Pointer lookup starting with `/` uses literal stored keys. For example `ver.module` can find `version.modl`; `/version/modl` only addresses that spelling. Custom subtrees retain their meaning. Fields such as `people`, `license`, `resources`, `dependencies`, `compatibility` or `host` carry no built-in policy. Serialization of a full card preserves values and spellings, not whitespace or key order.

Scanning searches subdirectories, including nested groups, stopping at the first card in each branch. A card directly in a search root is ignored. The walker skips symlink entries, nested registered roots, `.git` and `.prototypes`. A malformed card blocks descent into that directory. A mutating scan renames the containing user directory to the ID in the same parent using no-replace semantics. Occupied names and duplicate IDs generate diagnostics. System roots are left in place. A read-only discovery does not rename. Correcting a card can restore the module on the next scan.

## logs

```jsonl
{"timestamp":"2026-12-29T08:34:00.001Z","level":"info","source":"core","event":"core.start","message":"Starting meow-de core","data":{"pid":1234}}
{"timestamp":"2026-12-29T08:34:00.002Z","level":"info","source":"core","event":"core.reload","message":"Reloaded state and configuration"}
```

One record per line in `core.jsonl`, UTC with milliseconds. `data` is optional. `trace` records fine detail, `debug` diagnostics, `info` normal activity, `warn` recoverable conditions, `error` an operation failure and `fatal` a failure that ends the core. Output filters never discard disk records. New files request mode `0600`; the writer rejects symlinks, non-regular files and multiple hard links. It opens per event so file replacement works. Automatic retention and rotation are absent.

| Producer | Events |
|---|---|
| core lifecycle | `core.start`, `core.reload`, `core.stop`, `core.warning`, `core.error`, `core.fatal` |
| IPC | `bus.unavailable`, `bus.lost`, `event.unknown` |
| registry, settings, filesystem | `modules.scan`, `module.invalid`, `config.load`, `watch.error`, `logs.change` |
| registered module | Caller-selected event and message under the verified module ID |

The viewer tracks device, inode and byte offset. It handles replacement and observed truncation, waits for a newline before accepting the last record, and reports malformed complete lines on stderr. It sorts batches across roots by timestamp and polls every 250 ms in follow mode. If profile resolution fails it can keep previous paths or try base and default log roots. Logs are diagnostic data; they are neither an event replay protocol nor a complete security audit.

## notifications and archives

`notifications.json` next to the state file contains `last_id` and `items`. A notice has `id`, `source`, `text`, `confirmation`, `answer` (null, true or false) and optional `archive` data with `module` and `files`. Unanswered notices survive restart. A source supplied to `--ntfy` is a label, not a trusted approval.

If a module disappears, its settings remain. `conf::archives` checks user profile and theme directories for regular `<id>.json` files without a current card, excluding `core.json`. The inbox reconciles one question per file set and withdraws obsolete ones. A temporarily missing volume or invalid card can also make settings look orphaned. Restore the module or fix the card before answering if in doubt. Approval rechecks the current paths and then trashes files individually. A failure partway through can leave some files in the trash. A negative answer keeps the files.
