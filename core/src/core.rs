mod conf;
mod logr;
mod mods;
mod stat;
mod wtch;

pub use stat::{USAGE, edit_paths};
use std::{io, thread};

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
        let mut state = stat::State::load()?;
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
        if !self.state.changed()? {
            return Ok(());
        }
        let _lock = stat::State::lock()?;
        if self.state.missing()? {
            return self.state.save();
        }
        let mut next = stat::State::load()?;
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
        Ok(())
    }

    fn check(&mut self) -> io::Result<()> {
        let checks = self
            .reload()
            .and(self.logs.check())
            .and(self.modules.check())
            .and(self.configs.check());
        let settings = self.profile.refresh(&self.state);
        let modules = self.modules.refresh(&mut self.state);
        let defaults = self.profile.defaults(
            self.modules.cards(),
            modules.as_ref().is_ok_and(|changed| *changed),
        );
        checks.and(settings).and(modules).and(defaults)
    }
}

pub fn run() -> io::Result<()> {
    let mut runtime = Runtime::start()?;
    logr::log(format_args!("core initialized"));
    let mut last_error = None;
    loop {
        let error = runtime.check().err().map(|error| error.to_string());
        if error != last_error {
            if let Some(message) = &error {
                logr::log(format_args!("core: {message}"));
                eprintln!("meow-de: {message}");
            }
            last_error = error;
        }
        thread::sleep(runtime.profile.interval());
    }
}
