> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# dependency provider and installation

**Status:** [frc3nd.dependency-provider](../my/modules/frc3nd.dependency-provider/) is an older experiment intended for a rewrite. It can listen to a simulated older core and return specific errors. It cannot resolve, install or remove packages. The [module README](../my/modules/frc3nd.dependency-provider/readme.md) describes the goal. The current core does not start the provider.

## why it exists

A panel may need a command named `qs`, while a package manager knows the package as `quickshell`. A developer should be able to describe the requirement once. A replaceable provider can check the actual environment, find candidate packages and ask the user what to do. Another author may supply manual instructions, use a different provider or explicitly require one they tested. The core stays usable without any provider.

## files and calls in the prototype

Paths below are relative to `my/modules/frc3nd.dependency-provider/`.

| File | Current responsibility |
|---|---|
| `Cargo.toml` | Unpublished Rust 2024 package `frc3nd-dependency-provider`, binary `main`, library rooted at `src/adapters/mod.rs`, dependency `dbus`. |
| `Cargo.lock` | Pins this crate's graph independently of the core. |
| `.gitignore`, `main` | Ignore the target directory and the local executable placed alongside the manifest. Cargo's normal output is `target/debug/main`. A local copy can be stale or missing. |
| `module.json` | Declares `./main`, both versions, display metadata, empty config and access lists, an Arch-family/driftwm compatibility example, dependency slots and resource placeholders. No grant follows from these fields. |
| `readme.md` | Draft description of the optional cross-distribution provider. |
| `src/main.rs` | `main` reads `meow_bus`, validates a unique name, connects to the session, sets owner and event matches before querying ownership, calls `calls::listen`, prints diagnostics and processes messages until the original owner disappears. It does not parse installer modes. |
| `src/events.rs` | `handle_module_changes` maps `added` to a check, `updated` or `changed` to a recheck, and `removed` to a cleanup check. It prints the proposed action to stderr and ignores unknown changes. |
| `src/calls.rs` | `listen` registers the method match and sends error replies unless suppressed. `handle` validates the pinned sender, method and exactly one nonblank string. |
| `src/adapters/mod.rs` | Exports `pacman` and `unique`. The binary does not perform adapter transactions. |
| `src/adapters/pacman.rs` | `is_installed(package)`, `search(requirement)`, `reverse_dependencies(package)`, `plan_install(packages)` and `install(packages)` all return the `Unsupported` error produced by `not_implemented`. |
| `src/adapters/unique.rs` | Reserved name only. No behavior defined. |

### incompatible bus contracts

| Item | Provider expects | Current core |
|---|---|---|
| Service | `org.meow.Core` | `meow-de.core` |
| Object and interface | `/org/meow/Core`, `org.meow.Core` | `/core`, `meow.core` |
| Initial trust | `meow_bus` contains the expected unique owner, checked via `GetNameOwner` | Persistent client calls `register(id)`; core checks bus PID and executable |
| Change format | `ModulesChanged(a(ss))`: pairs of ID and action | Public `ModulesChanged()` plus addressed `event("modules.changed", JSON)` containing current IDs |
| Lifetime | Exit on `NameOwnerChanged` when the original core loses ownership | No module supervisor or automatic handoff |

Changing the service string alone cannot make these work together. The old provider calls `GetNameOwner` on `org.freedesktop.DBus` at `/org/freedesktop/DBus`. It filters signals by unique sender and object path. An environment variable alone does not establish trust. The old provider receives direct methods at its unique bus address, path `/org/meow/DependencyProvider`, interface `org.meow.DependencyProvider`:

| Method | Argument | Intended result |
|---|---|---|
| `Check` | module ID | Evaluate its requirements. |
| `GetPlan` | plan ID | Return a plan for review. |
| `ApplyPlan` | plan ID | Execute a current, approved plan. |

All three currently return `org.freedesktop.DBus.Error.NotSupported` for valid input from the expected owner. Other cases include `AccessDenied`, `InvalidArgs` and `UnknownMethod`. The core has no forwarding API for them. An earlier stdin-based distribution detector and proposed fd 3 protocol are historical designs.

## a possible rewrite

1. **Start read-only.** Pin the current service owner, subscribe and take an initial `modules()` snapshot. Retrieve `card(id)` for requirements. Reconcile again after registration to close the startup race. A change to a manifest can leave the ID list unchanged. Compare cached cards, not just sets of IDs. A removed card may already be unavailable.
2. **Resolve module needs.** Separate required, optional and conflicting components. Detect cycles, distinguish installed from running, and let the author decide fallback behavior. A catalog lookup by ID was proposed; its format, trust model and downloader are open. Never silently disable a conflicting module.
3. **Resolve system needs.** Consider distribution `ID`, `ID_LIKE`, version, CPU architecture, session, init system, available interfaces, immutable filesystems and installation scope. Read `/etc/os-release` with `/usr/lib/os-release` as fallback. Prefer checking the required command or service in the target environment. A package being installed may not satisfy it.
4. **Find candidates.** Identify the owner of the system package database. A user can also have Nix or Flatpak. Search native file indexes and enabled repositories, with project hints from a catalog or [Repology](https://repology.org/api). [PackageKit](https://github.com/PackageKit/PackageKit/blob/main/src/org.freedesktop.packagekit1.Transaction.xml) was another candidate. For example `notify-send` can come from `libnotify` on Arch and `libnotify-bin` on Debian. Report unavailable indexes, missing results and ambiguity separately.
5. **Present a plan.** Group actions by scope. Store an ID, requester, card revisions, exact proposed operations and unresolved needs. Let a trusted terminal or graphical view show it. A delivered notice does not imply consent. A changed plan requires fresh approval. System elevation is a separate step. The current local inbox has no binding to provider transactions.
6. **Apply and verify.** Use the native transaction mechanism, record actual outcomes, recheck capabilities, and recover from partial failure using current facts. On update, resolve the new version before retiring the old one where possible. Avoid partial system upgrades.
7. **Removal is conservative.** Recalculate requirements for all remaining modules, including disabled ones. Distinguish provider-installed dependencies from explicitly installed software. Check current reverse dependencies and install reasons. If ownership or consumers are uncertain, keep the package. External scripts and portable applications may use it without appearing in the package database. Never automatically cascade removal.

Candidate responsibilities were a bus client, environment detection, module graph checks, package resolution, native adapters, plan coordination and installation history. These are design responsibilities, not additional files in the tree. Open questions include the schema of `dependencies.packages`, who activates downloaded modules, how to verify releases and which manager follows pacman.

## installer design — unimplemented

[`install.sh`](../install.sh) is empty. [`packaging/.gitkeep`](../packaging/.gitkeep) reserves the recipe directory. No installation command or supported distribution is promised.

**Decision:** the script should own selection and initial installation. A separate mandatory installer executable was rejected. The user chooses a minimal core, an optional base and extra modules. Show required and optional dependencies, download size where known, the commands that change the machine and a cancellation path. Preserve existing settings. Only elevate for approved system operations.

**Native packages:** let the distribution install declared prerequisites and retain ownership of packaged files. Run an interactive setup menu as the user after the package manager releases its lock. An Arch package, AUR recipe, Debian package, Fedora spec, Alpine or Void recipe were possibilities. None is supplied.

**Website, release or source tree:** verify a compatible temporary provider and its own prerequisites before invoking it. The provider cannot install the runtime it needs to start. A proposed `main --installer` mode would accept JSONL on stdin and return a plan on stdout without the core. The script would validate program names and argument arrays, show the user the transaction and execute without `eval`. Offer to keep or remove the provider according to runtime requirements. This mode is absent today.

Future work could include signed release archives, architecture-specific builds, dry runs, offline bundles and recovery. Terminal menus should account for noninteractive input, terminal width, Unicode, cursor movement and `NO_COLOR`. A standalone diagnostic CLI was discussed separately from the bus client.
