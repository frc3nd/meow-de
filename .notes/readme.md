> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# meow-de at the pause

2027-01-01 · Development is on hold indefinitely. This is a handover for the experimental `0.0.1` codebase. The useful starting point is a Linux user process that discovers modules, maintains profiles and exposes a small API. A complete desktop, automatic module startup and a working installer are still missing.

## where to look

| Question | Read |
|---|---|
| What does every file do? Where does it run? | [Source, process and deployment trees](../docs/trees.md) |
| Why is the core small? What was settled or left open? | [Design decisions](design.md) |
| What happens between `main()` and shutdown? Which Rust function owns a change? | [Core and function map](core.md) |
| Which commands actually work, including old spellings? | [CLI and TUI](ctl.md) |
| How do I add a method, assign a permission or deliver an event? | [D-Bus contract and recipes](ipc.md) |
| What is saved, inherited, regenerated or moved to trash? | [Data formats and recovery](data.md) |
| Why won't the old provider connect? How was installation meant to work? | [Provider and installer](provider.md) |
| What should I run or test before changing anything? | [Checks and test inventory](tests.md) |

These notes reconcile the Rust sources, example cards, test cases and design discussions from December 2026. **Current** means the checked-out implementation. **Decision** records intent even where the code stops short. **Proposal** marks an option that still needs a decision. Older sketches used `core/state.json`, `--workspace`, `org.meow.Core` and a provider connected through a private descriptor. Following those sketches against this core would give misleading results.

## first run in a disposable workspace

Use Linux, a recent stable Rust toolchain with edition 2024 support, Cargo, a C toolchain, `pkg-config` and the development files for `libdbus-1`. The executable can run without a session bus; the crate still links against libdbus. `gio` is needed for trash operations. `dbus-run-session` and `gdbus` are useful for IPC checks.

Run this from the repository root in a POSIX shell. It builds first, then isolates the user directories, system search paths and bus. Only the sample manifest is copied. The temporary directory is left for inspection.

```sh
cargo build --locked --manifest-path core/Cargo.toml
(
  set -eu
  exe="$PWD/core/target/debug/meow-de"
  work=$(mktemp -d)
  printf 'workspace: %s\n' "$work"
  mkdir -p "$work/my/modules/incoming" "$work/my/configs" "$work/my/logs"
  cp my/modules/frc3nd.example-module/module.json "$work/my/modules/incoming/"
  cd "$work"
  export HOME="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
  export XDG_STATE_HOME="$work/state" XDG_CONFIG_DIRS="$work/etc" XDG_DATA_DIRS="$work/share"
  unset DBUS_SESSION_BUS_ADDRESS
  ctl() { "$exe" --state-file ./my/state.json core "$@"; }
  ctl --modules --scan
  ctl --modules frc3nd.example-module --card ver.modl
  ctl --start
  trap 'ctl --stop' EXIT
  ctl --status
  ctl --state -p
  ctl --logs --last 5 --raw
)
```

Expect the directory `incoming` to become `frc3nd.example-module`, a version string `"0.0.1"`, a running core PID and JSONL records. After the subshell exits, `my/state.json` should say `"clean": true`. The module remains inactive. If the machine overrides Cargo's target directory, adjust `exe`.

The original development invocation was `./core/target/debug/meow-de core --start --state-file ./my/state.json` from the repository root. That command can update the checkout, rename module directories and consult real user settings. Always use the same working directory and state override for subsequent commands.

## if development resumes

1. Reproduce the [baseline](tests.md) and review the public surface of `card(id)` before putting sensitive information in a manifest.
2. Decide whether to retain the prototype. The most reusable contracts are the manifest aliases, separation of settings and state, and the typed method registry.
3. Before adding a provider, decide who starts its process and what proves the identity of the running code. Then test a read-only dependency check against the current bus, including disconnects and revoked grants.
4. Keep installation and destructive cleanup behind separate user decisions. The current inbox can record answers; it cannot authorize a package transaction.
