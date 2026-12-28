use super::{
    stat::State,
    wtch::{Event, Watcher},
};
use std::{fmt, io};

pub(super) fn log(_message: fmt::Arguments<'_>) {}

pub(super) fn init(state: &State) -> io::Result<Watcher> {
    let mut watcher = Watcher::default();
    watcher.listen(state.logs(), changed)?;
    Ok(watcher)
}

fn changed(event: Event) {
    log(format_args!("logs: {event:?}"));
}
