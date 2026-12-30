use super::logr;
pub(super) use notify::Event;
use notify::{
    Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _,
    event::{AccessKind, AccessMode, CreateKind, RemoveKind},
};
use std::{
    ffi::CString,
    fs,
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Watcher {
    listeners: Vec<Listener>,
    required: Vec<PathBuf>,
}

struct Listener {
    watcher: RecommendedWatcher,
    roots: Vec<Root>,
    callback: Arc<dyn Fn(Event) + Send + Sync>,
}

struct Root {
    path: PathBuf,
    // Keep the inode alive so a replacement cannot reuse its number.
    directory: fs::File,
}

impl Root {
    fn check(&mut self, watcher: &mut RecommendedWatcher) -> io::Result<bool> {
        let old = self.directory.metadata()?;
        let current = fs::metadata(&self.path)?;
        if (old.dev(), old.ino()) == (current.dev(), current.ino()) {
            return Ok(false);
        }
        let directory = fs::File::open(&self.path)?;
        let _ = watcher.unwatch(&self.path);
        watcher
            .watch(&self.path, RecursiveMode::Recursive)
            .map_err(io::Error::other)?;
        self.directory = directory;
        Ok(true)
    }
}

impl Watcher {
    pub(super) fn listen(
        &mut self,
        paths: &[PathBuf],
        callback: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<()> {
        let callback = Arc::new(callback);
        let handler = callback.clone();
        let mut watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| match result {
                Ok(event) => match event.kind {
                    EventKind::Access(AccessKind::Close(AccessMode::Write)) => handler(event),
                    EventKind::Access(_) => (),
                    _ => handler(event),
                },
                Err(error) => logr::log(
                    logr::Level::Error,
                    "wtch",
                    "watch.error",
                    &error.to_string(),
                    None,
                ),
            },
            Config::default().with_follow_symlinks(false),
        )
        .map_err(io::Error::other)?;
        let mut roots = Vec::new();
        for path in paths {
            let directory = fs::File::open(path)?;
            watcher
                .watch(path, RecursiveMode::Recursive)
                .map_err(io::Error::other)?;
            roots.push(Root {
                path: path.clone(),
                directory,
            });
        }
        self.listeners.push(Listener {
            watcher,
            roots,
            callback,
        });
        Ok(())
    }

    pub(super) fn require(&mut self, path: &Path) -> io::Result<()> {
        ensure_dir(path)?;
        self.required.push(path.to_owned());
        Ok(())
    }

    pub(super) fn check(&mut self) -> io::Result<()> {
        let mut failure = None;
        for listener in &mut self.listeners {
            for root in &mut listener.roots {
                match root.check(&mut listener.watcher) {
                    Ok(true) => {
                        for kind in [
                            EventKind::Remove(RemoveKind::Folder),
                            EventKind::Create(CreateKind::Folder),
                        ] {
                            (listener.callback)(Event::new(kind).add_path(root.path.clone()));
                        }
                    }
                    Ok(false) => (),
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        for path in &self.required {
            if let Err(error) = ensure_dir(path) {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

pub(super) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both paths are live, nul-terminated strings. RENAME_NOREPLACE
    // protects even an empty target created concurrently.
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

pub fn ensure_dir(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    Ok(())
}

pub(super) fn replace_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    replace_checked(path, contents, || Ok(()))
}

pub(super) fn replace_checked(
    path: &Path,
    contents: &[u8],
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut output = fs::File::create_new(&tmp)?;
    let result = (|| {
        if let Ok(metadata) = path.metadata() {
            output.set_permissions(metadata.permissions())?;
        }
        output.write_all(contents)?;
        output.sync_all()?;
        check()?;
        fs::rename(&tmp, path)?;
        fs::File::open(path.parent().unwrap())?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn restore_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    if path.try_exists()? {
        return Ok(());
    }
    match fs::File::create_new(path) {
        Ok(mut file) => file.write_all(contents),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn routes_nested_changes_and_reattaches_after_deletion() {
        let base = std::env::temp_dir().join(format!("meow-listen-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let modules = base.join("modules");
        let logs = base.join("logs");
        fs::create_dir_all(modules.join("nested")).unwrap();
        fs::create_dir(&logs).unwrap();
        let mut watcher = Watcher::default();
        let (tx, rx) = mpsc::channel();
        for root in [&modules, &logs] {
            let sender = tx.clone();
            let owner = root.clone();
            watcher
                .listen(std::slice::from_ref(root), move |event| {
                    let _ = sender.send((owner.clone(), event));
                })
                .unwrap();
        }
        let expect = |path: &Path, kind: fn(&EventKind) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let (owner, event) = rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
                if event.paths.iter().any(|p| p == path) && kind(&event.kind) {
                    assert!(path.starts_with(owner));
                    break;
                }
            }
        };
        let file = modules.join("nested/module.json");
        fs::write(&file, "{}").unwrap();
        expect(&file, EventKind::is_create);
        fs::write(&file, "edited").unwrap();
        expect(&file, EventKind::is_modify);
        fs::remove_file(&file).unwrap();
        expect(&file, EventKind::is_remove);
        fs::remove_dir_all(&modules).unwrap();
        assert!(watcher.check().is_err());
        assert!(!modules.exists());
        fs::create_dir(&modules).unwrap();
        watcher.check().unwrap();
        expect(&modules, EventKind::is_remove);
        expect(&modules, EventKind::is_create);
        let restored = modules.join("restored");
        fs::write(&restored, "").unwrap();
        expect(&restored, EventKind::is_create);
        let log = logs.join("test");
        fs::write(&log, "").unwrap();
        expect(&log, EventKind::is_create);
        drop(watcher);
        fs::remove_dir_all(base).unwrap();
    }
}
