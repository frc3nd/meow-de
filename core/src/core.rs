#[path = "util/conf.rs"]
mod conf;
#[path = "util/logr.rs"]
mod logr;
#[path = "util/mods.rs"]
mod mods;
#[path = "util/ntfy.rs"]
mod ntfy;
#[path = "util/stat.rs"]
mod stat;
#[path = "util/wtch.rs"]
mod wtch;

pub use conf::edit_profile;
use dbus::{
    Message, MessageType, MethodErr,
    arg::{AppendAll, ArgAll, ArgType, ReadAll},
    blocking::{LocalConnection, stdintf::org_freedesktop_dbus::RequestNameReply},
    channel::{BusType, Channel, default_reply},
};
pub use logr::show_logs;
use logr::{Level::*, log};
pub use mods::modules;
use serde_json::json;
pub use stat::{edit_paths, show_state, state_file};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const USAGE: &str = "usage: meow-de
       meow-de {-h|--help|-v|--version}
       meow-de core --start [-f|--follow [LOG OPTIONS] | -t] [--state-file FILE]
       meow-de core --logs [SOURCE] [-f|--follow] [--last N] [LOG OPTIONS] [--state-file FILE]
       meow-de core --modules [--enabled|--scan] [--state-file FILE]
       meow-de core --modules ID {--enable|--disable|--card [KEY]} [--state-file FILE]
       LOG OPTIONS: --level LIST --exclude LIST --no-date --no-color --raw
       LIST: comma-separated trace,debug,info,warn,error,fatal. --raw prints JSONL.
       meow-de core --stop [-f|--force] [--state-file FILE]
       meow-de core {--status|--restart|--reload} [--state-file FILE]
       meow-de core --state [-p [modules|configs|logs]] [--state-file FILE]
       meow-de core --state {set|add|remove|trash} {modules|configs|logs}:dir [--confirm] [--state-file FILE]
       --state-file FILE overrides $XDG_STATE_HOME/meow-de/state.json for this invocation.
       meow-de --start [-f|-fl]
       meow-de --stat {add|remove} {modules|configs|logs}:dir
       meow-de --stat remove {modules|configs|logs}:dir --trash
       meow-de --stat trash {modules|configs|logs}:dir --confirm
       meow-de --profile {create|copy} NAME [--select]
       meow-de --profile select NAME
       meow-de --ntfy {send|ask} SOURCE MESSAGE
       meow-de --ntfy answer ID {yes|no}
       meow-de --conf (reserved)

No arguments: open the terminal interface. Ctrl+C closes only this interface.
core --start: background; -f/--follow: foreground diagnostics; -t: foreground with TUI.
Legacy --start (without core): -f opens TUI, -fl shows diagnostics.
Ctrl+C stops a foreground core. --stop -f skips shutdown and pending saves.
--restart stops a running core and starts it in background. --reload requests a live refresh.
--stat remove keeps files; --trash moves the directory and its contents to trash.";

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Tui,
    Logs,
    Daemon,
}

pub fn start_background() -> io::Result<()> {
    let mut cmd = Command::new(std::env::current_exe()?);
    if let Some(file) = stat::override_file() {
        cmd.arg("--state-file").arg(file);
    }
    let mut child = cmd
        .arg("--daemon-child")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let mut reply = String::new();
    let mut reader = io::BufReader::new(child.stdout.take().unwrap());
    loop {
        reply.clear();
        reader.read_line(&mut reply)?;
        if !reply.starts_with("warning: ") {
            break;
        }
        eprint!("meow-de: {reply}");
    }
    if reply.trim() != "ready" {
        child.wait()?;
        return Err(io::Error::other(format!(
            "startup failed: {}",
            reply.trim()
        )));
    }
    println!("meow-de PID {}", child.id());
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Instance {
    pid: i32,
    fd: i32,
    state: PathBuf,
}

fn instance_lock() -> io::Result<fs::File> {
    // A suspended core may also be holding the state directory lock.
    Instance::check_start()?;
    let _lock = stat::State::lock()?;
    let mut file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(stat::state_dir()?.join("core.lock"))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::other("invalid core.lock"));
    }
    match file.try_lock() {
        Ok(()) => (),
        Err(fs::TryLockError::WouldBlock) => {
            Instance::check_start()?;
            return Err(io::Error::other("core.lock changed during startup; retry"));
        }
        Err(fs::TryLockError::Error(error)) => return Err(error),
    }
    let owner = Instance {
        pid: std::process::id() as i32,
        fd: file.as_raw_fd(),
        state: stat::path()?,
    };
    file.set_len(0)?;
    file.write_all(&serde_json::to_vec(&owner)?)?;
    Ok(file)
}

impl Instance {
    fn current() -> io::Result<Option<Self>> {
        let file = match fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(stat::state_dir()?.join("core.lock"))
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        match file.try_lock() {
            Ok(()) => return Ok(None),
            Err(fs::TryLockError::WouldBlock) => (),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
        let owner: Self = serde_json::from_reader(file).map_err(|_| {
            io::Error::other(
                "core.lock is held without valid owner data; restart the older core manually",
            )
        })?;
        let parent = owner
            .state
            .parent()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("invalid state path in core.lock"))?;
        if owner.state.file_name() != stat::path()?.file_name()
            || parent.canonicalize()? != stat::state_dir()?.canonicalize()?
        {
            return Err(io::Error::other(format!(
                "another state file is active: {}",
                owner.state.display()
            )));
        }
        Ok(Some(owner))
    }

    fn paused(&self) -> io::Result<bool> {
        let status = fs::read_to_string(format!("/proc/{}/status", self.pid))?;
        Ok(status.lines().any(|line| {
            line.strip_prefix("State:")
                .is_some_and(|s| s.trim_start().starts_with('T'))
        }))
    }

    fn label(&self) -> io::Result<String> {
        let state = if self.paused()? { "paused" } else { "running" };
        Ok(format!("{state} | PID {}", self.pid))
    }

    fn check_start() -> io::Result<()> {
        let Some(owner) = Self::current()? else {
            return Ok(());
        };
        owner.process()?;
        let paused = if owner.paused()? { ", paused" } else { "" };
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("core already running (PID {}{paused})", owner.pid),
        ))
    }

    fn process(&self) -> io::Result<OwnedFd> {
        // Pin the process before verifying its lock. PID reuse cannot redirect the signal.
        // SAFETY: pidfd_open takes only a process ID and flags.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, self.pid, 0) as i32 };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pidfd_open returned a fresh descriptor owned by this process.
        let process = unsafe { OwnedFd::from_raw_fd(fd) };
        let dir = PathBuf::from(format!("/proc/{}", self.pid));
        let info = fs::read_to_string(dir.join(format!("fdinfo/{}", self.fd)))?;
        let held = fs::metadata(dir.join(format!("fd/{}", self.fd)))?;
        let expected = fs::metadata(stat::state_dir()?.join("core.lock"))?;
        let owns_lock = info.lines().filter(|line| line.starts_with("lock:")).any(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            matches!(
                fields.as_slice(),
                ["lock:", _, "FLOCK", "ADVISORY", "WRITE", pid, ..] if pid.parse() == Ok(self.pid)
            )
        });
        if (held.dev(), held.ino()) != (expected.dev(), expected.ino()) || !owns_lock {
            return Err(io::Error::other("cannot verify core.lock owner"));
        }
        Ok(process)
    }

    fn signal(signal: i32) -> io::Result<OwnedFd> {
        let owner = Self::current()?.ok_or_else(|| io::Error::other("core is not running"))?;
        let process = owner.process()?;
        let resume = signal == libc::SIGTERM && owner.paused()?;
        Self::send(&process, signal)?;
        // Queue termination before resuming so the core can finish shutdown.
        if resume
            && let Err(error) = Self::send(&process, libc::SIGCONT)
            && error.raw_os_error() != Some(libc::ESRCH)
        {
            return Err(error);
        }
        Ok(process)
    }

    fn send(process: &OwnedFd, signal: i32) -> io::Result<()> {
        // SAFETY: the live pidfd refers to the verified process; no siginfo is supplied.
        if unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                process.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub fn status() -> io::Result<()> {
    match Instance::current()? {
        Some(owner) => println!("{} | {}", owner.label()?, owner.state.display()),
        None => println!("stopped | {}", stat::path()?.display()),
    }
    Ok(())
}

pub fn stop(force: bool) -> io::Result<()> {
    let process = Instance::signal(if force { libc::SIGKILL } else { libc::SIGTERM })?;
    let mut poll = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll has one valid entry, and the pidfd stays open for the entire wait.
    match unsafe { libc::poll(&mut poll, 1, 5000) } {
        -1 => return Err(io::Error::last_os_error()),
        0 => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "core did not stop within 5 seconds",
            ));
        }
        _ => (),
    }
    if !force && !stat::State::load()?.clean() {
        return Err(io::Error::other("core exited without saving a clean state"));
    }
    println!("stopped");
    Ok(())
}

pub fn reload() -> io::Result<()> {
    Instance::signal(libc::SIGHUP)?;
    println!("reload requested");
    Ok(())
}

pub fn notify(source: &str, text: &str, confirmation: bool) -> io::Result<u64> {
    let _lock = stat::State::lock()?;
    ntfy::post(source, text, confirmation)
}

pub fn answer(id: u64, yes: bool) -> io::Result<()> {
    let _lock = stat::State::lock()?;
    ntfy::answer(id, yes)
}

pub fn summary() -> io::Result<String> {
    screen(None)
}

fn screen(cards: Option<&mods::Cards>) -> io::Result<String> {
    let _lock = stat::State::lock()?;
    let running = Instance::current()?
        .map(|owner| owner.label())
        .transpose()?
        .unwrap_or_else(|| "stopped".into());
    let state = stat::State::load()?;
    let mut text = format!(
        "meow-de | {} | profile: {:?}\n",
        running,
        state.profile().unwrap_or("—")
    );
    let local;
    let cards = match cards {
        Some(cards) => cards,
        None => {
            local = mods::discover(&conf::working_state()?, false)?;
            &local
        }
    };
    for (id, record) in state.records() {
        let title = cards.get(id).map(mods::Card::title).unwrap_or_default();
        text.push_str(&format!(
            "{id:?}  {}  {}{title}\n",
            record["status"], record["path"]
        ));
    }
    text.push_str(&ntfy::display()?);
    Ok(text)
}

struct Runtime {
    state: stat::State,
    modules: mods::Modules,
    configs: wtch::Watcher,
    profile: conf::Profile,
    warnings: std::collections::BTreeSet<String>,
    events: Vec<(&'static str, serde_json::Value)>,
}

impl Runtime {
    fn start() -> io::Result<Self> {
        let mut state = stat::State::load()?;
        logr::init(&state);
        let resolved = conf::resolve(&mut state)?;
        state.prepare()?;
        logr::init(&state);
        let modules = mods::init(&state)?;
        let (configs, profile) = conf::init(&mut state, resolved)?;
        Ok(Self {
            state,
            modules,
            configs,
            profile,
            warnings: Default::default(),
            events: Vec::new(),
        })
    }

    fn emit(&mut self, name: &'static str, data: serde_json::Value) {
        self.events.push((name, data));
    }

    fn reload(&mut self, force: bool) -> io::Result<()> {
        if !self.state.paths_changed() {
            self.state.prepare()?;
            self.configs.check()?;
            if !self.profile.changed(&self.state)? && !force && !self.state.changed()? {
                return Ok(());
            }
        }
        let mut next = self.state.clone();
        next.sync()?;
        let resolved = self.profile.reselect(&mut next)?;
        next.prepare()?;
        let modules = (force || next.modules() != self.state.modules())
            .then(|| mods::init(&next))
            .transpose()?;
        let config_changed = force
            || next.configs() != self.state.configs()
            || next.profile() != self.state.profile()
            || !self.profile.matches(&resolved);
        if config_changed {
            let (configs, profile) = conf::init(&mut next, resolved)?;
            if self.state.profile() != next.profile() {
                self.emit(
                    "profile.changed",
                    json!({"old":self.state.profile(),"new":next.profile()}),
                );
            }
            if self.profile.theme() != profile.theme() {
                self.emit(
                    "theme.changed",
                    json!({"old":self.profile.theme(),"new":profile.theme()}),
                );
            }
            self.configs = configs;
            self.profile = profile;
        }
        if next.logs() != self.state.logs() {
            logr::init(&next);
            log(
                Info,
                "logr",
                "logs.change",
                "Log directories changed",
                Some(json!({"paths":next.logs()})),
            );
        }
        if let Some(mut modules) = modules {
            // Compare the new scan with the last registry even after a forced reload.
            modules.cards = std::mem::take(&mut self.modules.cards);
            self.modules = modules;
        }
        if config_changed {
            self.profile.log();
        }
        self.state = next;
        if force {
            log(
                Info,
                "core",
                "core.reload",
                "Reloaded state and configuration",
                None,
            );
        }
        Ok(())
    }

    fn check(&mut self, first: bool, force: bool) -> io::Result<bool> {
        // A path must not be restored while ctl is moving it to the trash.
        let _lock = stat::State::lock()?;
        let reload = self.reload(force);
        if reload.is_err() && self.state.paths_changed() {
            return reload.map(|_| false);
        }
        let checks = self.modules.check();
        let settings = self.profile.refresh();
        let modules = self.modules.refresh(&mut self.state);
        if matches!(modules, Ok(true)) {
            self.emit(
                "modules.changed",
                json!({"ids":self.modules.cards.keys().collect::<Vec<_>>()}),
            );
        }
        let changed = self.profile.needs_defaults() || matches!(modules, Ok(true));
        let defaults = self.profile.defaults(
            &self.modules.cards,
            modules.as_ref().is_ok_and(|changed| *changed),
        );
        checks.and(settings).and(modules).and(defaults)?;
        if changed {
            ntfy::sync_archives(&self.state, &self.modules.cards)?;
        }
        reload?;
        self.state.flush(first || force)?;
        Ok(changed)
    }

    fn shutdown(mut self) -> io::Result<()> {
        let _lock = stat::State::lock()?;
        self.state.mark(true)?;
        log(
            Info,
            "core",
            "core.stop",
            "Stopped meow-de core",
            Some(json!({"pid":std::process::id()})),
        );
        Ok(())
    }
}

const SERVICE: &str = "meow-de.core";
const IFACE: &str = "meow.core";
const PATH: &str = "/core";
const DBUS: &str = "org.freedesktop.DBus";
const INTRO: &str = "org.freedesktop.DBus.Introspectable";

type Reply<T> = Result<T, MethodErr>;
type Peers = BTreeMap<String, (String, u32)>;
type Handler = dyn Fn(&mut Call, &Message) -> Reply<Message>;

struct Call<'a> {
    rt: &'a mut Runtime,
    conn: &'a LocalConnection,
    peers: &'a mut Peers,
    sender: &'a str,
    reload: &'a mut bool,
}

fn denied() -> MethodErr {
    (
        "org.freedesktop.DBus.Error.AccessDenied",
        "module identity or permission denied",
    )
        .into()
}

impl Runtime {
    fn verify(&self, id: &str, pid: u32) -> bool {
        if !self.profile.enabled(id) {
            return false;
        }
        let Some(file) = self.modules.cards.get(id).and_then(mods::Card::binary) else {
            return false;
        };
        fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe == file)
    }

    fn allows(&self, id: &str, list: &str, key: &str) -> bool {
        self.profile.allows(id, list, key)
            && self
                .modules
                .cards
                .get(id)
                .is_some_and(|card| card.requests(list, key))
    }
}

impl Call<'_> {
    fn source(&self) -> Reply<&str> {
        let (id, pid) = self.peers.get(self.sender).ok_or_else(denied)?;
        self.rt
            .verify(id, *pid)
            .then_some(id.as_str())
            .ok_or_else(denied)
    }
}

impl Api {
    fn status(ctx: &mut Call, (): ()) -> Reply<(u32, String)> {
        Ok((
            std::process::id(),
            ctx.rt.state.profile().unwrap_or_default().into(),
        ))
    }

    fn modules(ctx: &mut Call, (): ()) -> Reply<(Vec<String>,)> {
        Ok((ctx.rt.modules.cards.keys().cloned().collect(),))
    }

    fn card(ctx: &mut Call, (id,): (String,)) -> Reply<(String,)> {
        ctx.rt
            .modules
            .cards
            .get(&id)
            .and_then(|c| c.get(""))
            .map(|v| (v.to_string(),))
            .ok_or_else(|| ("meow.core.UnknownModule", "unknown module").into())
    }

    fn register(ctx: &mut Call, (id,): (String,)) -> Reply<()> {
        if !ctx.rt.modules.cards.contains_key(&id) {
            return Err(denied());
        }
        let proxy = ctx
            .conn
            .with_proxy(DBUS, "/org/freedesktop/DBus", Duration::from_millis(500));
        let (pid,): (u32,) = proxy
            .method_call(DBUS, "GetConnectionUnixProcessID", (ctx.sender,))
            .map_err(|_| denied())?;
        if !ctx.rt.verify(&id, pid) {
            return Err(denied());
        }
        ctx.peers.insert(ctx.sender.to_owned(), (id, pid));
        Ok(())
    }

    fn log(ctx: &mut Call, (level, event, text): (String, String, String)) -> Reply<()> {
        let level =
            serde_json::from_value(json!(level)).map_err(|_| MethodErr::invalid_arg("level"))?;
        log(level, ctx.source()?, &event, &text, None);
        Ok(())
    }

    fn reload(ctx: &mut Call, (): ()) -> Reply<()> {
        *ctx.reload = true;
        Ok(())
    }
}

#[derive(Default)]
struct Api {
    calls: BTreeMap<&'static str, Box<Handler>>,
    events: Vec<&'static str>,
    xml: String,
}

impl Api {
    fn new() -> Self {
        let mut api = Self {
            xml: format!(
                r#"<node><interface name="{INTRO}"><method name="Introspect"><arg type="s" direction="out"/></method></interface><interface name="{IFACE}">"#
            ),
            ..Self::default()
        };
        api.call("status", None, (), ("pid", "profile"), Self::status);
        api.call("modules", None, (), ("ids",), Self::modules);
        api.call("card", None, ("id",), ("json",), Self::card);
        api.call("register", None, ("id",), (), Self::register);
        api.call(
            "log",
            Some("log"),
            ("level", "event", "message"),
            (),
            Self::log,
        );
        api.call("reload", Some("reload"), (), (), Self::reload);
        api.events
            .extend(["modules.changed", "profile.changed", "theme.changed"]);
        let names = api.events.join(",");
        api.xml.push_str(&format!(
            r#"<signal name="ModulesChanged"/>
            <signal name="event">
              <annotation name="{IFACE}.Events" value="{names}"/>
              <arg type="s" name="name"/><arg type="s" name="json"/>
            </signal></interface></node>"#
        ));
        api
    }

    fn call<I: ArgAll + ReadAll + 'static, O: ArgAll + AppendAll + 'static>(
        &mut self,
        name: &'static str,
        right: Option<&'static str>,
        input: I::strs,
        output: O::strs,
        run: fn(&mut Call, I) -> Reply<O>,
    ) {
        self.xml.push_str(&format!(r#"<method name="{name}">"#));
        if let Some(key) = right {
            self.xml.push_str(&format!(
                r#"<annotation name="{IFACE}.Permission" value="{key}"/>"#
            ));
        }
        I::strs_sig(input, |arg, sig| {
            self.xml.push_str(&format!(
                r#"<arg type="{sig}" name="{arg}" direction="in"/>"#
            ))
        });
        O::strs_sig(output, |arg, sig| {
            self.xml.push_str(&format!(
                r#"<arg type="{sig}" name="{arg}" direction="out"/>"#
            ))
        });
        self.xml.push_str("</method>");
        let handler = move |ctx: &mut Call, msg: &Message| {
            if let Some(key) = right
                && !ctx.rt.allows(ctx.source()?, "permissions", key)
            {
                return Err(denied());
            }
            let mut args = msg.iter_init();
            let input = I::read(&mut args).map_err(|e| MethodErr::invalid_arg(&e))?;
            if args.arg_type() != ArgType::Invalid {
                return Err(MethodErr::invalid_arg("extra argument"));
            }
            let mut reply = msg.method_return();
            reply.append_all(run(ctx, input)?);
            Ok(reply)
        };
        assert!(
            self.calls.insert(name, Box::new(handler)).is_none(),
            "duplicate method {name}"
        );
    }
}

struct Bus {
    conn: LocalConnection,
    peers: Peers,
    api: Api,
    pending: bool,
}

impl Bus {
    fn open() -> io::Result<Self> {
        let mut ch = Channel::get_private(BusType::Session).map_err(io::Error::other)?;
        ch.set_watch_enabled(true);
        let conn = LocalConnection::from(ch);
        conn.add_match_no_cb("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',path='/org/freedesktop/DBus'").map_err(io::Error::other)?;
        if conn
            .request_name(SERVICE, false, false, true)
            .map_err(io::Error::other)?
            != RequestNameReply::PrimaryOwner
        {
            return Err(io::Error::other("meow-de.core is already taken"));
        }
        Ok(Self {
            conn,
            peers: Default::default(),
            api: Api::new(),
            pending: true,
        })
    }

    fn send(&self, rt: &Runtime, name: &str, data: &serde_json::Value) {
        if !self.api.events.contains(&name) {
            log(
                Warn,
                "core",
                "event.unknown",
                "unregistered event",
                Some(json!({"name":name})),
            );
            return;
        }
        let data = data.to_string();
        for (sender, (id, pid)) in &self.peers {
            if !rt.allows(id, "subscriptions", name) || !rt.verify(id, *pid) {
                continue;
            }
            let mut msg = Message::new_signal(PATH, IFACE, "event")
                .unwrap()
                .append2(name, data.as_str());
            msg.set_destination(Some(sender.as_str().into()));
            let _ = self.conn.channel().send(msg);
        }
    }

    fn changed(&mut self, rt: &Runtime) {
        self.peers.retain(|_, (id, pid)| rt.verify(id, *pid));
        let msg = Message::new_signal(PATH, IFACE, "ModulesChanged").unwrap();
        let _ = self.conn.channel().send(msg);
    }

    fn flush(&self, rt: &mut Runtime) {
        for (name, data) in &rt.events {
            self.send(rt, name, data)
        }
        rt.events.clear();
    }

    fn call(&mut self, rt: &mut Runtime, msg: &Message, reload: &mut bool) -> Message {
        let unknown = || default_reply(msg).unwrap();
        if msg.path().as_deref() != Some(PATH) {
            return unknown();
        }
        let iface = msg.interface();
        let member = msg.member();
        if iface.as_deref() == Some(INTRO) && member.as_deref() == Some("Introspect") {
            if msg.iter_init().arg_type() != ArgType::Invalid {
                return MethodErr::invalid_arg("extra argument").to_message(msg);
            }
            return msg.method_return().append1(&self.api.xml);
        }
        if iface.as_deref() != Some(IFACE) {
            return unknown();
        }
        let Some(sender) = msg.sender() else {
            return denied().to_message(msg);
        };
        let Some(run) = self.api.calls.get(member.as_deref().unwrap_or_default()) else {
            return unknown();
        };
        let mut ctx = Call {
            rt,
            conn: &self.conn,
            peers: &mut self.peers,
            sender: &sender,
            reload,
        };
        run(&mut ctx, msg).unwrap_or_else(|err| err.to_message(msg))
    }

    fn pump(&mut self, rt: &mut Runtime) -> io::Result<bool> {
        let mut reload = false;
        let lost = || io::Error::other("session bus disconnected");
        self.conn
            .channel()
            .read_write(Some(Duration::ZERO))
            .map_err(|_| lost())?;
        // Bound each batch so that incoming calls cannot starve signals.
        self.pending = true;
        for _ in 0..64 {
            let Some(msg) = self.conn.channel().pop_message() else {
                self.pending = false;
                break;
            };
            if msg.msg_type() == MessageType::MethodCall {
                let reply = self.call(rt, &msg, &mut reload);
                if !msg.get_no_reply() {
                    self.conn.channel().send(reply).map_err(|_| lost())?;
                }
                self.flush(rt);
            } else if msg.msg_type() == MessageType::Signal
                && msg.sender().as_deref() == Some(DBUS)
                && msg.interface().as_deref() == Some(DBUS)
                && msg.member().as_deref() == Some("NameOwnerChanged")
                && let Ok((name, _, new)) = msg.read3::<&str, &str, &str>()
                && new.is_empty()
            {
                self.peers.remove(name);
            }
        }
        Ok(reload)
    }
}

fn control_signals() -> io::Result<fs::File> {
    // SAFETY: initialize the set before use. Block before starting watcher
    // threads so they inherit the mask and only the main loop consumes signals.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGHUP);
        let code = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fs::File::from_raw_fd(fd))
    }
}

fn wait(
    signals: &mut fs::File,
    bus: &mut Option<Bus>,
    rt: &mut Runtime,
) -> io::Result<Option<i32>> {
    let interval = rt.state.interval(rt.profile.interval());
    let start = Instant::now();
    loop {
        let mut fds = [
            libc::pollfd {
                fd: signals.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0,
            },
        ];
        if let Some(bus) = bus.as_ref() {
            let watch = bus.conn.channel().watch();
            fds[1].fd = watch.fd;
            if watch.read {
                fds[1].events |= libc::POLLIN
            }
            if watch.write {
                fds[1].events |= libc::POLLOUT
            }
        }
        let ms = if bus.as_ref().is_some_and(|b| b.pending) {
            0
        } else {
            interval
                .saturating_sub(start.elapsed())
                .as_nanos()
                .div_ceil(1_000_000)
                .min(i32::MAX as u128) as i32
        };
        // SAFETY: both descriptors remain owned for the duration of poll.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if fds[0].revents != 0 {
            let mut buf = [0; size_of::<libc::signalfd_siginfo>()];
            signals.read_exact(&mut buf)?;
            return Ok(Some(i32::from_ne_bytes(buf[..4].try_into().unwrap())));
        }
        if let Some(conn) = bus {
            match conn.pump(rt) {
                Ok(true) => return Ok(Some(libc::SIGHUP)),
                Ok(false) => (),
                Err(err) => {
                    log(Warn, "core", "bus.lost", &err.to_string(), None);
                    *bus = None;
                }
            }
        }
        if start.elapsed() >= interval {
            return Ok(None);
        }
    }
}

pub fn follow(args: &[&str]) -> io::Result<()> {
    logr::follow(args)?;
    run(Mode::Logs)
}

pub fn run(mode: Mode) -> io::Result<()> {
    let signals = control_signals()?;
    let instance = instance_lock()?;
    run_core(mode, signals, instance).inspect_err(|error| {
        log(
            Fatal,
            "core",
            "core.fatal",
            &error.to_string(),
            Some(json!({"pid":std::process::id()})),
        );
    })
}

fn run_core(mode: Mode, mut signals: fs::File, mut instance: fs::File) -> io::Result<()> {
    let (mut runtime, unclean) = {
        let _lock = stat::State::lock()?;
        let mut runtime = Runtime::start().inspect_err(|_| logr::startup_failure())?;
        let unclean = !runtime.state.clean();
        runtime.state.mark(false)?;
        (runtime, unclean)
    };
    if mode == Mode::Tui {
        crate::tui::follow();
    }
    log(
        Info,
        "core",
        "core.start",
        "Starting meow-de core",
        Some(json!({"pid":std::process::id()})),
    );
    runtime.profile.log();
    let mut bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
        .filter(|addr| !addr.is_empty())
        .and_then(|_| {
            Bus::open()
                .inspect_err(|err| log(Warn, "core", "bus.unavailable", &err.to_string(), None))
                .ok()
        });
    let mut last_error = None;
    let mut first = true;
    let mut force = false;
    let mut screen = String::new();
    loop {
        if instance.metadata()?.nlink() == 0 {
            instance = instance_lock()?;
        }
        let startup_warnings = first.then(|| runtime.state.warnings.clone());
        let result = runtime.check(first, force);
        if let (Ok(changed), Some(bus)) = (&result, &mut bus) {
            if *changed {
                bus.changed(&runtime)
            }
            bus.flush(&mut runtime);
        } else {
            runtime.events.clear();
        }
        let error = result.err().map(|error| error.to_string());
        if let Some(warnings) = startup_warnings {
            runtime.state.warnings.extend(warnings);
        }
        let messages = runtime
            .state
            .warnings
            .difference(&runtime.warnings)
            .map(String::as_str)
            .chain((first && unclean).then_some("previous core session did not shut down cleanly"));
        for warning in messages {
            log(Warn, "core", "core.warning", warning, None);
            if mode == Mode::Daemon && first {
                println!("warning: {}", warning.replace(['\r', '\n'], " "));
            } else if mode != Mode::Logs {
                eprintln!("meow-de: warning: {warning}");
            }
            let _ = notify("core", warning, false);
        }
        runtime.warnings.clone_from(&runtime.state.warnings);
        if first && mode == Mode::Daemon {
            if let Some(message) = &error {
                return Err(io::Error::other(message.clone()));
            }
            writeln!(io::stdout(), "ready")?;
            io::stdout().flush()?;
        }
        first = false;
        if mode == Mode::Tui
            && let Ok(next) = self::screen(Some(&runtime.modules.cards))
            && next != screen
        {
            crate::tui::show(&next);
            println!("yes ID / no ID: answer | Ctrl+C: stop core");
            screen = next;
        }
        if error != last_error {
            if let Some(message) = &error {
                log(Error, "core", "core.error", message, None);
                if mode != Mode::Logs {
                    eprintln!("meow-de: {message}");
                }
                let _ = notify("core", message, false);
            }
            last_error = error;
        }
        match wait(&mut signals, &mut bus, &mut runtime)? {
            Some(libc::SIGHUP) => force = true,
            Some(_) => return runtime.shutdown(),
            None => force = false,
        }
    }
}
