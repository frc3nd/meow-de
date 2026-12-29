use dbus::arg::ArgType;
use dbus::blocking::LocalConnection;
use dbus::channel::{MatchingReceiver, Sender};
use dbus::message::MatchRule;
use dbus::strings::BusName;
use dbus::{Message, MethodErr};

const PATH: &str = "/org/meow/DependencyProvider";
const INTERFACE: &str = "org.meow.DependencyProvider";

pub fn listen(conn: &LocalConnection, core: BusName<'static>) {
    let rule = MatchRule::new_method_call()
        .with_path(PATH)
        .with_interface(INTERFACE);

    conn.start_receive(
        rule,
        Box::new(move |call, conn| {
            let error = handle(&call, &core);
            if !call.get_no_reply() && conn.send(error.to_message(&call)).is_err() {
                eprintln!("failed to send a D-Bus method reply");
            }
            true
        }),
    );
}

fn handle(call: &Message, core: &BusName<'_>) -> MethodErr {
    if call.sender().as_ref() != Some(core) {
        return (
            "org.freedesktop.DBus.Error.AccessDenied",
            "only the core can call this method",
        )
            .into();
    }

    let method = call.member();
    let (arg, message) = match method.as_deref() {
        Some("Check") => ("module ID", "dependency checks are not implemented yet"),
        Some("GetPlan") => ("plan ID", "plan lookup is not implemented yet"),
        Some("ApplyPlan") => ("plan ID", "plan execution is not implemented yet"),
        _ => return MethodErr::no_method(method.as_deref().unwrap_or("")),
    };

    let mut args = call.iter_init();
    let Ok(id) = args.read::<&str>() else {
        return MethodErr::invalid_arg(&arg);
    };
    if id.trim().is_empty() || args.arg_type() != ArgType::Invalid {
        return MethodErr::invalid_arg(&arg);
    }

    ("org.freedesktop.DBus.Error.NotSupported", message).into()
}
