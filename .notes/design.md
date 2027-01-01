> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# design decisions

The project starts from a practical question: can someone keep their window manager, replace a panel, and share the resulting setup without requiring everyone else to adopt the same desktop? A panel is a useful test. It might use a shared theme, ask a window manager adapter for workspaces and hide its volume widget when the audio service disappears. The rest of the session should still work.

## boundaries

| Decision | Consequence |
|---|---|
| A small Rust core runs as the user, including in a terminal without graphics. | Discovery, settings, diagnostics and control remain available when a desktop component fails. Distribution rules, package operations and rendering belong outside the core. |
| One module model covers services, panels, adapters, libraries and individual controls. | A package provider has no privileged module type. An optional base bundle is a distribution choice. A profile and a theme are data. |
| Let modules choose their language, dependencies and hosting arrangement. | A QML button can live in a Quickshell process. The core does not interpret `host`, load QML, or enforce a runtime dependency graph. A component using its host's bus connection shares that identity and failure boundary. |
| Keep the manifest reader in `mods.rs` and IPC in `core.rs`. | Other code asks for `card.profile()` or `card.theme()`. The spelling of card fields is local to the registry. New methods and grants belong together in `Api::new`. |
| Keep authored data, user choices and observations separate. | `module.json` describes the author's component. A profile grants access and stores `enable`. The state file records discovered paths and status. An observed crash should not silently rewrite user preferences. |
| Separate appearance from behavior. | Two profiles can share a theme. Copying a profile preserves its theme reference. A module can supply defaults for either part independently. |
| Keep the core usable offline and without optional modules. | File-based commands can inspect or repair a stopped installation. Missing external volumes remain registered. The user can restore a mount without recreating a directory over it. |

The repository is a prototype. Its Linux-specific interfaces include `/proc`, `pidfd`, `signalfd`, `renameat2`, XDG paths and a session bus. Rust was selected for the core and first provider. Other clients can use any compatible D-Bus library, subject to the [registration limits](ipc.md).

## graphics and compatibility

The intended scope includes X11 and Wayland. A general panel could use different integrations for driftwm and Hyprland. Window control, workspaces, layer surfaces, global shortcuts and locking need feature checks for each session. Possible backends include EWMH, i3/Sway IPC, compositor-specific interfaces and KWin. Quickshell was a candidate for shared UI. None of these integrations ships here. Earlier names such as CachyOS, Omarchy, driftwm and Hyprland are design targets, not a verified support matrix.

An author can require one specific window manager. Several supported managers are alternatives, each potentially offering different features. A list of mandatory dependencies must not accidentally mean “any one of these”. The author handles fallback behavior. Two bars can coexist; a well-known name such as `org.freedesktop.Notifications` has a single owner at a time. A replaceable receiver could distribute notifications to multiple views.

## versions and execution

**Decision:** keep module and core versions separate. The registry accepts a mismatch and shows it. A future launch should warn and obtain user confirmation for that launch, through a trusted view or an explicit `--confirm`. The current comparison uses string equality. No version ranges, schema negotiation or launch confirmation exist yet.

**Decision:** a new card starts disabled. A missing `main` field invalidates the card. An empty string or absent executable can still be catalogued. The proposed launch behavior for an unusable entry point is to keep the card, disable the module and explain why. A subsequent crash of a valid service is a different case. Resolve hosted and interpreted entry points before enforcing a native executable check on every launch.

**Intended lifetime:** a failed module should leave independent modules and the core alive. A lost core should end the modules belonging to that session, including their managed descendants. The next session could restore enabled modules. Ordinary applications launched by a user may need a different lifetime. No supervisor, restart policy or descendant cleanup is implemented.

```text
possible logical session
meow-de
├── settings, package provider, window manager adapter
├── notification receiver, audio or network service
└── Quickshell runtime
    ├── panel and button instances
    └── launcher
```

This is a relationship sketch. A rendered component may have no independent PID. A single native process can isolate its own crash from siblings; all components loaded into one runtime share its fate.

**Proposals to evaluate:** watch a unique bus owner rather than assuming the bus dies with the core. Compare a private socket pair with EOF detection, parent-death signals for direct children and externally supervised session cleanup. A stuck process may ignore EOF, and a leaked descriptor may prevent it. Keep non-systemd installations viable. Check graceful exit, forced death, stale children, concurrent sessions and crash loops before enabling restoration. Bounded retries with backoff, timeouts, a watchdog and a safe startup mode were discussed. No retry count was adopted.

## access and resources

Current grants mediate core calls and event delivery. A user process can still access that user's files and other services. Treat installed modules as trusted code. A future grant UI should show the requester, operation and scope, permit revocation, and ask again when an update broadens access. Identity across code replacement, shared runtimes and script interpreters remains open.

OS isolation options included namespaces, Bubblewrap, Landlock, seccomp, portals and bus filtering. A single session budget was preferred for visibility. An individual runaway process could exhaust it, so compare delegated cgroups v2, per-module controls and behavior without delegation. No sandbox or resource limit is active. Measure PSS, idle CPU, wakeups, startup, bus traffic, log growth and memory after reloads on an empty core and with the same widgets hosted together or separately. Earlier estimates were never benchmarks.

## alternatives and unfinished interfaces

- **Transport:** a Unix socket or fd 3 carrying JSONL, stdin/stdout pipes and direct module channels were explored. The current core uses session D-Bus and stores logs as JSONL. Direct calls between third parties would bypass core checks and logging. Routing, request IDs, cancellation, timeouts, streaming and audit records remain design work. Avoid logging secrets, clipboard contents and notification bodies by default.
- **Client API:** the desired spelling was `core.func()`. Existing methods are listed in [IPC](ipc.md). Ideas included `core.start(id)`, `stop`, `restart`, `on`, `off`, `emit`, `call(id, method, data)`, `config`, `theme`, `notify`, `ask` and filtered monitoring from a shell. There is no SDK or general RPC proxy yet.
- **Manifest:** strict JSON is implemented. TOML, editor schemas, versioned capabilities, `provides`, install hooks, conflict resolution, platform constraints, catalog metadata and `license: "inherit"` semantics were discussed. Arbitrary fields survive for clients to interpret. The core never executes a card as a setup script.
- **Settings and distribution:** shareable bundles, a module catalog, automatic compatibility checks, trusted confirmation UI and portable import/export remain open. The [installer design](provider.md) separates dependency planning from execution.

Relevant specifications: [XDG base directories](https://specifications.freedesktop.org/basedir-spec/latest/), [D-Bus](https://dbus.freedesktop.org/doc/dbus-specification.html), [Qt Loader](https://doc.qt.io/qt-6/qml-qtquick-loader.html) and [Quickshell Process](https://quickshell.org/docs/v0.2.1/types/Quickshell.Io/Process/).
