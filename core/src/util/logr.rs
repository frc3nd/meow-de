use super::{
    stat::State,
    wtch::{Event, Watcher},
};
use std::io;

pub(super) fn log() {}

pub(super) fn init(state: &State) -> io::Result<Watcher> {
    let mut watcher = Watcher::default();
    watcher.listen(state.logs(), changed)?;
    Ok(watcher)
}

fn changed(_event: Event) {
    log();
}
