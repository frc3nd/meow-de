> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# session bus contract

The service lives in [core.rs](../core/src/core.rs), inside the process that owns the state lock. It tries the session bus only if `DBUS_SESSION_BUS_ADDRESS` is nonempty. The connection requests `meow-de.core` without replacing or queuing behind an owner. The object path is `/core`, the interface is `meow.core`. A bus error leaves file-based control available. There is no automatic reconnect. Two cores with different state directories can coexist, but only one can own this name on a given bus.

## inspect a running instance

```sh
gdbus introspect --session --dest meow-de.core --object-path /core
gdbus call --session --dest meow-de.core --object-path /core --method meow.core.status
gdbus call --session --dest meow-de.core --object-path /core --method meow.core.modules
gdbus call --session --dest meow-de.core --object-path /core --method meow.core.card frc3nd.example-module
```

Use the bus where the core is running. `--state-file` is a CLI setting; D-Bus calls address the bus name. Compare `status()` with the expected PID. Separate `gdbus call` commands open separate connections, so they cannot perform registration followed by a protected call on one connection.

## methods

Names are case-sensitive. `s` is a UTF-8 string, `u` an unsigned 32-bit integer, `as` an array of strings and `()` an empty argument or result list. Only the JSON fields in the tables below need JSON decoding.

| Method | Input → output | Authority and behavior |
|---|---|---|
| `status` | `()` → `u pid, s profile` | Public. Reports the responding process and current profile. |
| `modules` | `()` → `as ids` | Public. Sorted keys of the in-memory registry, including disabled modules. |
| `card` | `s id` → `s json` | Public. Complete parsed manifest with original key spellings and custom fields. `meow.core.UnknownModule` if missing. CLI key lookup is separate. |
| `register` | `s id` → `()` | Checks the actual sender, enabled module and executable. Binds this connection to the ID. |
| `log` | `s level, s event, s message` → `()` | Requires `log`. Uses the registered source. Six lowercase levels only. No optional data argument on this wire method. |
| `reload` | `()` → `()` | Requires `reload`. Schedules a full refresh in the main loop. The reply acknowledges the request; application errors go to diagnostics. |

`org.freedesktop.DBus.Introspectable.Introspect()` returns XML. `dbus::channel::default_reply` handles standard peer calls and unknown methods. The dispatcher rejects wrong types, missing or surplus arguments with `org.freedesktop.DBus.Error.InvalidArgs`. An unauthenticated or unauthorized protected call returns `org.freedesktop.DBus.Error.AccessDenied` before running the handler. Calls marked no-reply still execute.

## connection and authority

1. A native module opens a persistent session connection and calls `register(id)`. The core takes the unique sender name from the message. It asks `org.freedesktop.DBus` at `/org/freedesktop/DBus` for `GetConnectionUnixProcessID(sender)` with a 500 ms timeout.
2. `Runtime::verify` checks the effective enable flag. `Card::binary` resolves relative `main` inside the canonical module directory and requires a regular file. Its path must match `/proc/<pid>/exe`. The peer table stores `unique name → (module ID, PID)`.
3. Each protected call checks that binding again. A method's permission key must occur in both the manifest request and effective profile grant. A granted name cannot expand what the manifest requests. Public methods have no permission key; `register` performs its own identity checks.
4. The bus watches `NameOwnerChanged` from the bus daemon. Disappearing senders are forgotten. Refreshes also prune invalid peers. An independent connection from the same PID must register separately.

The comparison identifies a native executable path. It cannot distinguish QML components sharing a runtime, authenticate a script by its interpreter, prove binary integrity or sandbox the user account. Treat clients as trusted local software. Every session client can read cards, including their custom data. Keep credentials out of manifests.

## subscriptions

Example request in `module.json`:

```json
{
  "id": "demo.panel",
  "ver": {"core": "0.0.1", "modl": "1"},
  "main": "./main",
  "accs": {"perm": ["log"], "subs": ["theme.changed", "modules.changed"]}
}
```

Corresponding `core.json` excerpt, granting just one subscription:

```json
{
  "modules": {
    "demo.panel": {
      "enable": true,
      "permissions": ["log"],
      "subscriptions": ["theme.changed"]
    }
  }
}
```

The client listens on the registered connection for `meow.core.event(s name, s json)`. The core sets the destination to the authorized unique bus name. It checks both lists and identity at delivery, using the **new** profile during a switch. There is no wildcard, runtime `subscribe()` method or replay queue. Read the initial snapshot explicitly. Clients should verify the sender against the unique owner of the service and handle owner loss.

| Event name | Example JSON body | Trigger |
|---|---|---|
| `modules.changed` | `{"ids":["demo.panel"]}` | Comparison of old and newly scanned cards differs. IDs describe the complete current set. A changed description can produce the same IDs. Fetch cards again for details. |
| `profile.changed` | `{"old":"work","new":"home"}` | Selected profile name changes. Editing the same profile does not rename it. |
| `theme.changed` | `{"old":"dark","new":"light"}` | The selected theme name changes. Editing colors inside the current theme is a different operation. |

The older public `ModulesChanged()` signal has **no arguments**. It invalidates cached views when the registry or profile defaults need refreshing, including some reloads with identical cards. It carries no per-module change list. A client subscribing only to this public signal receives no addressed event payloads.

## adding a call or event

`Api::new` is the registration point. The handler's Rust tuples supply D-Bus input and output types through `ArgAll`, `ReadAll` and `AppendAll`. The registration supplies argument names. The same definition drives validation, dispatch and introspection. `None` makes a method public. `Some("key")` requires that permission even if the method has another name. Multiple methods can share a key.

For example, a **hypothetical** method to read the theme could be implemented inside `impl Api`:

```rust
fn theme(ctx: &mut Call, (): ()) -> Reply<(String,)> {
    Ok((ctx.rt.profile.theme().to_owned(),))
}
```

And registered in `Api::new`:

```rust
api.call("theme", Some("config.read"), (), ("name",), Self::theme);
```

Grant `config.read` in both permission lists. The trailing comma means a one-element tuple. Return `MethodErr` on failure. Use `ctx.source()?` for the verified ID. Keep handlers short: they run on the core thread. Avoid waiting on package transactions or user dialogs there.

For a new event, add its exact name to `api.events`, choose a stable JSON shape, and call `self.emit("name", json!(...))` from `Runtime` or `ctx.rt.emit(...)` from a handler. Queue only after the operation succeeds. The bus flushes after a successful check and after dispatching a call. Unknown event names are logged and skipped. No bus means no delivery. Introspection exposes `meow.core.Permission` and `meow.core.Events`. Extend the [isolated bus test](tests.md) with both an allowed and a denied case.
