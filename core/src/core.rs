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
pub use stat::edit_paths;
use std::{
    fs,
    io::{self, BufRead, Write},
    os::unix::{fs::MetadataExt, process::CommandExt},
    process::{Command, Stdio},
    time::Duration,
};

pub const USAGE: &str = "usage: meow-de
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
--start: start in background; -f: foreground with TUI; -fl: foreground diagnostics.
Ctrl+C stops a foreground core. Send SIGTERM to the background PID to stop it.
--stat remove keeps files; --trash moves the directory and its contents to trash.";

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Tui,
    Logs,
    Daemon,
}

pub fn start_background() -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--daemon-child")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let mut reply = String::new();
    io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut reply)?;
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

fn instance_lock() -> io::Result<fs::File> {
    let _lock = stat::State::lock()?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(stat::state_dir()?.join("core.lock"))?;
    file.try_lock()
        .map_err(|_| io::Error::other("core already running"))?;
    Ok(file)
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
    let _lock = stat::State::lock()?;
    let running = match fs::File::open(stat::state_dir()?.join("core.lock")) {
        Ok(file) => file.try_lock().is_err(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    let state = stat::State::load()?;
    let mut text = format!(
        "meow-de | {} | profile: {:?}\n",
        if running { "running" } else { "stopped" },
        state.profile().unwrap_or("—")
    );
    for (id, record) in state.records() {
        text.push_str(&format!(
            "{id:?}  {}  {}\n",
            record["status"], record["path"]
        ));
    }
    text.push_str(&ntfy::display()?);
    Ok(text)
}

struct Runtime {
    state: stat::State,
    logs: wtch::Watcher,
    modules: mods::Modules,
    configs: wtch::Watcher,
    profile: conf::Profile,
}

impl Runtime {
    fn start() -> io::Result<Self> {
        let _lock = stat::State::lock()?;
        let mut state = conf::working_state()?;
        let logs = logr::init(&state)?;
        let modules = mods::init(&state)?;
        let (configs, profile) = conf::init(&mut state)?;
        Ok(Self {
            state,
            logs,
            modules,
            configs,
            profile,
        })
    }

    fn reload(&mut self) -> io::Result<()> {
        if !self.state.changed()? && !self.profile.paths_changed() {
            return Ok(());
        }
        if self.state.missing()? {
            return self.state.save();
        }
        let mut next = conf::working_state()?;
        let logs = (next.logs() != self.state.logs())
            .then(|| logr::init(&next))
            .transpose()?;
        let modules = (next.modules() != self.state.modules())
            .then(|| mods::init(&next))
            .transpose()?;
        if next.configs() != self.state.configs() || next.profile() != self.state.profile() {
            (self.configs, self.profile) = conf::init(&mut next)?;
        }
        if let Some(logs) = logs {
            self.logs = logs;
        }
        if let Some(modules) = modules {
            self.modules = modules;
        }
        self.state = next;
        self.profile.paths_applied();
        Ok(())
    }

    fn check(&mut self) -> io::Result<()> {
        // A path must not be restored while ctl is moving it to the trash.
        let _lock = stat::State::lock()?;
        let checks = self
            .reload()
            .and(self.logs.check())
            .and(self.modules.check())
            .and(self.configs.check());
        let settings = self.profile.refresh(&self.state);
        let modules = self.modules.refresh(&mut self.state);
        let changed = self.profile.needs_defaults() || matches!(modules, Ok(true));
        let defaults = self.profile.defaults(
            self.modules.cards(),
            modules.as_ref().is_ok_and(|changed| *changed),
        );
        checks.and(settings).and(modules).and(defaults)?;
        if changed {
            ntfy::sync_archives(&self.state, self.modules.cards())?;
        }
        Ok(())
    }

    fn shutdown(self) {
        drop(self);
        logr::log();
    }
}

fn shutdown_signals() -> io::Result<libc::sigset_t> {
    // SAFETY: initialize the set before use. Block before starting watcher
    // threads so they inherit the mask and only the main loop consumes signals.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        let code = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(set)
    }
}

fn wait_for_shutdown(signals: &libc::sigset_t, interval: Duration) -> io::Result<bool> {
    let timeout = libc::timespec {
        tv_sec: interval.as_secs().try_into().unwrap_or(libc::time_t::MAX),
        tv_nsec: interval.subsec_nanos().into(),
    };
    // SAFETY: both inputs are initialized and siginfo is optional on Linux.
    let signal = unsafe { libc::sigtimedwait(signals, std::ptr::null_mut(), &timeout) };
    if signal >= 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(false),
        _ => Err(error),
    }
}

pub fn run(mode: Mode) -> io::Result<()> {
    let signals = shutdown_signals()?;
    let mut instance = instance_lock()?;
    let mut runtime = Runtime::start()?;
    if mode == Mode::Tui {
        crate::tui::follow();
    }
    logr::log();
    let mut last_error = None;
    let mut first = true;
    let mut screen = String::new();
    loop {
        if instance.metadata()?.nlink() == 0 {
            instance = instance_lock()?;
        }
        let error = runtime.check().err().map(|error| error.to_string());
        if first && mode == Mode::Daemon {
            if let Some(message) = &error {
                return Err(io::Error::other(message.clone()));
            }
            writeln!(io::stdout(), "ready")?;
            io::stdout().flush()?;
        }
        if first && mode == Mode::Logs {
            eprintln!("meow-de: running in foreground; log storage is disabled");
        }
        first = false;
        if mode == Mode::Tui
            && let Ok(next) = summary()
            && next != screen
        {
            crate::tui::show(&next);
            println!("yes ID / no ID: answer | Ctrl+C: stop core");
            screen = next;
        }
        if error != last_error {
            if let Some(message) = &error {
                logr::log();
                eprintln!("meow-de: {message}");
                let _ = notify("core", message, false);
            }
            last_error = error;
        }
        if wait_for_shutdown(&signals, runtime.profile.interval())? {
            runtime.shutdown();
            return Ok(());
        }
    }
}
