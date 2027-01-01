> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# meow-de trees

Snapshot at the development pause, 2027-01-01. See the [project notes](../.notes/readme.md) for the decisions behind this layout. Paths describe the working tree; local and generated entries are marked separately.

## source

```text
meow-de/
├── readme.md                              purpose and project status
├── contributing.md                        author's contribution policy
├── license                                Mozilla Public License 2.0
├── .gitignore                             excludes local workspaces and notes
├── .assets/
│   ├── logo.svg                           project wordmark
│   ├── docs.svg                           documentation badge
│   ├── donate.svg                         donation badge
│   └── site.svg                           website badge
├── .notes/
│   ├── readme.md                          reading guide and safe first run
│   ├── design.md                          decisions, alternatives and open questions
│   ├── core.md                            runtime and Rust call map
│   ├── ctl.md                             command line and terminal interface
│   ├── ipc.md                             methods, subscriptions and extension points
│   ├── data.md                            persistence, settings, cards and logs
│   ├── provider.md                        older provider and installation design
│   └── tests.md                           verification and test inventory
├── docs/
│   └── trees.md                           this map
├── core/
│   ├── .gitignore                         excludes /target/
│   ├── Cargo.toml                         meow-core package, meow-de executable
│   ├── Cargo.lock                         pinned dependency graph
│   ├── src/
│   │   ├── main.rs                        argument dispatch and exit status
│   │   ├── tui.rs                         standalone and attached terminal views
│   │   ├── core.rs                        lifecycle, event loop and session D-Bus
│   │   └── util/
│   │       ├── stat.rs                    state, root priority, edits and trash
│   │       ├── mods.rs                    discovery, cards and registry
│   │       ├── conf.rs                    profiles, themes and defaults
│   │       ├── wtch.rs                    recursive watches and file operations
│   │       ├── logr.rs                    JSONL writer, viewer and filters
│   │       └── ntfy.rs                    persistent notices and decisions
│   └── tests/
│       └── watch.rs                       end-to-end CLI, filesystem and IPC tests
├── my/
│   ├── state.json                         mutable development snapshot
│   ├── core.lock                          instance lock; can remain after exit
│   ├── logs/                              local log root, may be empty or absent
│   ├── configs/
│   │   ├── profiles/frc3nd/
│   │   │   ├── core.json                  selects frc3nd.default; modules disabled
│   │   │   ├── frc3nd.dependency-provider.json
│   │   │   └── frc3nd.example-module.json
│   │   └── themes/frc3nd.default/
│   │       ├── frc3nd.dependency-provider.json
│   │       └── frc3nd.example-module.json
│   └── modules/
│       ├── frc3nd.example-module/
│       │   ├── module.json                sample card with a custom field
│       │   ├── empty.card.md              verbose and compact templates
│       │   └── readme.md                  annotated manifest draft
│       └── frc3nd.dependency-provider/
│           ├── .gitignore                 excludes /target/ and /main
│           ├── Cargo.toml                 adapter library and main executable
│           ├── Cargo.lock                 separate pinned dependency graph
│           ├── module.json                prototype manifest
│           ├── readme.md                  intended capabilities
│           ├── main                       local compiled artifact, if present
│           └── src/
│               ├── main.rs                legacy session bus client
│               ├── calls.rs               method validation and error replies
│               ├── events.rs              change diagnostics
│               └── adapters/
│                   ├── mod.rs             library root
│                   ├── pacman.rs          unsupported operation stubs
│                   └── unique.rs          reserved adapter
├── install.sh                             empty placeholder
└── packaging/
    └── .gitkeep                           keeps the empty recipe directory
```

The four per-module JSON files in `my/configs/` currently contain `{}`. Profile copies hold behavior; theme copies hold appearance. Their names match module IDs. `my/state.json` contains machine-specific discovery results. Neither those paths nor the existence of `my/core.lock` establishes that a process is running.

Local-only areas excluded by the root ignore rules: `notes/` (working notes), `.prototypes/` (archives), `.tmp/` (scratch space) and `.obsidian/` (editor settings: `app.json`, `appearance.json`, `core-plugins.json`, `workspace.json`). They are outside the build and runtime. The English `.notes/` directory is separate. Cargo generates a `target/` per crate by default. Dependency sources, compiled intermediates, editor state and repository metadata are outside the source inventory.

## processes

```text
user shell
├── meow-de                              independent TUI; can run without a core
├── meow-de core --start                 short-lived parent, waits for readiness
│   └── meow-de --daemon-child           same executable, new process group
├── meow-de core --start -f or -t        alternative foreground core
├── meow-de core --logs -f               independent file reader
└── meow-de ...                          one-shot control or file operation
    └── gio trash PATH                   only on a confirmed trash operation
```

These are alternative invocations. The standalone TUI can also be the launching parent. After the background parent exits, Linux reparents the child. One core holds the lock in each state directory. Session bus name ownership is a separate, bus-wide constraint. File watchers and attached terminal input use threads. The session bus is external. All of these core operations run as the user.

The current core launches **no module processes**. A registered client connects independently. The intended relationship between native services and hosted UI components is described in [design](../.notes/design.md).

## deployment and runtime files

There is no installer output, service unit, system account, or installed executable path defined here. A normal debug build produces `core/target/debug/meow-de`. The provider builds separately under its own `target/debug/main`. The following paths describe what the user process looks for or creates at runtime.

```text
$XDG_STATE_HOME/meow-de/                  fallback: ~/.local/state/meow-de/
├── state.json                            selected profile, roots, clean flag, registry
├── core.lock                             PID, descriptor number and state path
├── notifications.json                    created when the inbox is saved
└── logs/core.jsonl                        default append-only log
$XDG_CONFIG_HOME/meow-de/                 fallback: ~/.config/meow-de/
├── profiles/<profile>/
│   ├── core.json                          effective layer's local settings
│   └── <id>.json                          module behavior
└── themes/<theme>/<id>.json               module appearance
$XDG_DATA_HOME/meow-de/modules/            fallback: ~/.local/share/meow-de/modules/
└── [groups/]<id>/module.json              module directory may contain its own code
```

`default` also searches existing system roots in `$XDG_CONFIG_DIRS` (fallback `/etc/xdg`) under `meow-de/` and `$XDG_DATA_DIRS` (fallback `/usr/local/share:/usr/share`) under `meow-de/modules/`. These are read-only sources for the core. There is no separate system log root. `--state-file` moves the state file and its adjacent lock and inbox; it does not relocate every XDG path. See [path resolution](../.notes/data.md).
