use super::{
    logr,
    stat::State,
    wtch::{Event, Watcher},
};
use notify::{
    EventKind,
    event::{CreateKind, ModifyKind, RemoveKind},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::CString,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Serialize)]
pub(super) struct Card {
    path: PathBuf,
    version: String,
    status: &'static str,
    pid: Option<u32>,
    #[serde(skip)]
    pub(super) config: Value,
}

pub(super) type Cards = BTreeMap<String, Card>;

pub(super) struct Modules {
    watcher: Watcher,
    changed: Arc<AtomicBool>,
    cards: Cards,
}

pub(super) fn init(state: &State) -> io::Result<Modules> {
    let mut watcher = Watcher::default();
    let changed = Arc::new(AtomicBool::new(true));
    let dirty = changed.clone();
    watcher.listen(state.modules(), move |event| {
        if affects_cards(&event) {
            logr::log(format_args!("modules: {event:?}"));
            dirty.store(true, Ordering::Release);
        }
    })?;
    Ok(Modules {
        watcher,
        changed,
        cards: Cards::new(),
    })
}

fn affects_cards(event: &Event) -> bool {
    event.need_rescan()
        || matches!(
            event.kind,
            EventKind::Create(CreateKind::Folder | CreateKind::Any)
                | EventKind::Remove(RemoveKind::Folder | RemoveKind::Any)
                | EventKind::Modify(ModifyKind::Name(_))
        )
        || event.paths.iter().any(|path| path.ends_with("module.json"))
}

impl Modules {
    pub(super) fn check(&mut self) -> io::Result<()> {
        self.watcher.check()
    }

    pub(super) fn cards(&self) -> &Cards {
        &self.cards
    }

    pub(super) fn refresh(&mut self, state: &mut State) -> io::Result<bool> {
        if !self.changed.swap(false, Ordering::Acquire) {
            return Ok(false);
        }
        match scan(state) {
            Ok(cards) => {
                self.cards = cards;
                Ok(true)
            }
            Err(error) => {
                self.changed.store(true, Ordering::Release);
                Err(error)
            }
        }
    }
}

fn scan(state: &mut State) -> io::Result<Cards> {
    let mut cards = Cards::new();
    for root in state.modules() {
        let mut pending = vec![root.clone()];
        while let Some(parent) = pending.pop() {
            let mut children = Vec::new();
            for entry in fs::read_dir(&parent)? {
                let entry = entry?;
                if matches!(entry.file_name().to_str(), Some(".git" | ".prototypes")) {
                    continue;
                }
                if entry.file_type()?.is_dir() {
                    children.push(entry.path());
                }
            }
            children.sort();
            for dir in children {
                if state.modules().contains(&dir) {
                    continue;
                }
                let file = dir.join("module.json");
                match file.symlink_metadata() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => pending.push(dir),
                    Err(error) => return Err(error),
                    Ok(metadata) if metadata.is_file() => {
                        if let Err(error) = register(&dir, &file, &mut cards) {
                            logr::log(format_args!("{}: {error}", file.display()));
                        }
                    }
                    Ok(_) => (),
                }
            }
        }
    }
    state.update_modules(serde_json::to_value(&cards)?)?;
    Ok(cards)
}

fn register(dir: &Path, file: &Path, cards: &mut Cards) -> io::Result<()> {
    let mut data: Value = serde_json::from_slice(&fs::read(file)?)?;
    let id = data["id"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing id"))?;
    if id.is_empty()
        || id.starts_with('.')
        || id == "core"
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return Err(io::Error::other("invalid module id"));
    }
    if cards.contains_key(id) {
        return Ok(());
    }
    let version = data["version"]["module"]
        .as_str()
        .or_else(|| data["version"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| io::Error::other("missing module version"))?
        .to_owned();
    let path = dir.with_file_name(id);
    if path != dir {
        rename_module(dir, &path)?;
    }
    cards.insert(
        id.to_owned(),
        Card {
            path,
            version,
            status: "inactive",
            pid: None,
            config: data["config"].take(),
        },
    );
    Ok(())
}

fn rename_module(from: &Path, to: &Path) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths are live, nul-terminated strings. RENAME_NOREPLACE
    // also protects an empty target created concurrently with discovery.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
