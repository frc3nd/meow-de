mod calls;
mod events;

use dbus::blocking::LocalConnection;
use dbus::message::MatchRule;
use dbus::strings::BusName;
use std::cell::Cell;
use std::env;
use std::io;
use std::rc::Rc;
use std::time::Duration;

const CORE: &str = "org.meow.Core";
const CORE_ENV: &str = "meow_bus";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let core =
        env::var(CORE_ENV).map_err(|error| io::Error::other(format!("{CORE_ENV}: {error}")))?;
    if !core.starts_with(':') {
        return Err(format!("{CORE_ENV} must be a unique D-Bus name").into());
    }
    let sender = BusName::new(core.clone())
        .map_err(|error| io::Error::other(format!("{CORE_ENV}: {error}")))?;

    let connection = LocalConnection::new_session()?;
    let gone = Rc::new(Cell::new(false));
    let watch = Rc::clone(&gone);
    let watched = core.clone();
    let owner_rule = MatchRule::new_signal(BUS, "NameOwnerChanged")
        .with_strict_sender(BUS)
        .with_path(BUS_PATH);
    connection.add_match(
        owner_rule,
        move |(name, old_owner, _): (String, String, String), _, _| {
            if name == CORE && old_owner == watched {
                watch.set(true);
            }
            true
        },
    )?;

    let rule = MatchRule::new_signal(CORE, "ModulesChanged")
        .with_strict_sender(sender.clone())
        .with_path("/org/meow/Core");

    connection.add_match(rule, |(changes,): (Vec<(String, String)>,), _, _| {
        events::handle_module_changes(changes);
        true
    })?;
    // Install both matches before checking the owner, so a later name change is reported.
    let bus = connection.with_proxy(BUS, BUS_PATH, Duration::from_secs(5));
    let (owner,): (String,) = bus.method_call(BUS, "GetNameOwner", (CORE,))?;
    if owner != core {
        return Err(format!("{CORE} belongs to {owner}, expected {core}").into());
    }
    calls::listen(&connection, sender);
    eprintln!("listening for module changes from {core}");
    eprintln!("provider D-Bus name: {}", connection.unique_name());

    while !gone.get() {
        connection.process(Duration::from_secs(60))?;
    }
    eprintln!("meow-de at {core} is no longer the owner of {CORE}");
    Ok(())
}
