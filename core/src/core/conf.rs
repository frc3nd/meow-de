use super::{
    logr,
    mods::Cards,
    stat::State,
    wtch::{Watcher, ensure_dir, replace_file, restore_file},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    theme: String,
    #[serde(alias = "watch_debounce")]
    debounce: u64,
    modules: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "default".into(),
            debounce: 100,
            modules: Map::new(),
        }
    }
}

pub(super) struct Profile {
    needs_defaults: bool,
    changed: Arc<AtomicBool>,
    file: PathBuf,
    contents: Vec<u8>,
    settings: Settings,
    theme_dir: Option<PathBuf>,
}

pub(super) fn init(state: &mut State) -> io::Result<(Watcher, Profile)> {
    let mut watcher = Watcher::default();
    let mut profiles = Vec::new();
    for root in state.configs() {
        let dir = root.join("profiles");
        watcher.require(&dir)?;
        watcher.require(&root.join("themes"))?;
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Ok(name) = entry.file_name().into_string()
            {
                names.push(name);
            }
        }
        names.sort();
        profiles.extend(names.into_iter().map(|name| (dir.join(&name), name)));
    }
    let selected = profiles
        .iter()
        .find(|(_, name)| Some(name.as_str()) == state.profile());
    let (dir, name) = selected
        .or_else(|| profiles.first())
        .cloned()
        .unwrap_or_else(|| {
            (
                state.configs()[0].join("profiles/default"),
                "default".into(),
            )
        });
    watcher.require(&dir)?;
    let changed = Arc::new(AtomicBool::new(true));
    let dirty = changed.clone();
    let roots = state.configs().to_vec();
    watcher.listen(state.configs(), move |event| {
        if event.need_rescan()
            || event.paths.iter().any(|path| {
                roots.iter().any(|root| {
                    path.strip_prefix(root).is_ok_and(|relative| {
                        relative.as_os_str().is_empty()
                            || relative.starts_with("profiles")
                            || relative.starts_with("themes")
                    })
                })
            })
        {
            logr::log(format_args!("configs: {event:?}"));
            dirty.store(true, Ordering::Release);
        }
    })?;
    let mut profile = Profile {
        needs_defaults: true,
        changed,
        file: dir.join("core.json"),
        contents: serde_json::to_vec_pretty(&Settings::default())?,
        settings: Settings::default(),
        theme_dir: None,
    };
    profile.refresh(state)?;
    state.select(&name)?;
    Ok((watcher, profile))
}

impl Profile {
    pub(super) fn interval(&self) -> Duration {
        Duration::from_millis(self.settings.debounce)
    }

    pub(super) fn refresh(&mut self, state: &State) -> io::Result<()> {
        let result = if self.changed.swap(false, Ordering::Acquire) || !self.file.is_file() {
            self.needs_defaults = true;
            self.read_settings(state)
        } else {
            Ok(())
        };
        if let Some(dir) = &self.theme_dir {
            self.needs_defaults |= !dir.is_dir();
            ensure_dir(dir)?;
        }
        result
    }

    fn read_settings(&mut self, state: &State) -> io::Result<()> {
        let contents = match fs::read(&self.file) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                restore_file(&self.file, &self.contents)?;
                self.contents.clone()
            }
            Err(error) => return Err(error),
        };
        if self.theme_dir.is_none() || contents != self.contents {
            let settings: Settings = serde_json::from_slice(&contents)
                .map_err(|error| io::Error::other(format!("{}: {error}", self.file.display())))?;
            if settings.debounce == 0 {
                return Err(io::Error::other("debounce must be positive"));
            }
            self.theme_dir = theme_dir(state.configs(), &settings.theme)?;
            self.settings = settings;
            self.contents = contents;
        }
        Ok(())
    }

    fn register_modules(&mut self, cards: &Cards) -> io::Result<()> {
        let mut modules = self.settings.modules.clone();
        let mut changed = false;
        for id in cards.keys() {
            let entry = modules.entry(id).or_insert_with(|| json!({}));
            let fields = entry.as_object_mut().ok_or_else(|| {
                io::Error::other(format!("core.json: modules.{id} must be an object"))
            })?;
            if !fields.contains_key("enable") {
                let enable = fields
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                fields.insert("enable".into(), Value::Bool(enable));
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        let mut document: Value = serde_json::from_slice(&self.contents)?;
        document["modules"] = Value::Object(modules.clone());
        let contents = serde_json::to_vec_pretty(&document)?;
        if fs::read(&self.file)? != self.contents {
            self.changed.store(true, Ordering::Release);
            return Err(io::Error::other(
                "core.json changed during module discovery; retrying",
            ));
        }
        replace_file(&self.file, &contents)?;
        self.settings.modules = modules;
        self.contents = contents;
        Ok(())
    }

    pub(super) fn defaults(&mut self, cards: &Cards, modules_changed: bool) -> io::Result<()> {
        if !self.needs_defaults && !modules_changed {
            return Ok(());
        }
        let mut failure = self.register_modules(cards).err();
        for (id, card) in cards {
            for (dir, section) in [
                (self.file.parent(), "profile"),
                (self.theme_dir.as_deref(), "theme"),
            ] {
                if let (Some(dir), Some(value)) = (dir, card.config.get(section))
                    && value.is_object()
                {
                    let file = dir.join(format!("{id}.json"));
                    if let Err(error) = write_default(&file, value) {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        self.needs_defaults = failure.is_some();
        failure.map_or(Ok(()), Err)
    }
}

fn write_default(file: &Path, value: &serde_json::Value) -> io::Result<()> {
    if !file.try_exists()? {
        restore_file(file, &serde_json::to_vec_pretty(value)?)?;
    }
    Ok(())
}

fn theme_dir(roots: &[PathBuf], name: &str) -> io::Result<Option<PathBuf>> {
    if name.is_empty() {
        return Ok(None);
    }
    let mut components = Path::new(name).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(io::Error::other("invalid theme name"));
    }
    let dir = roots
        .iter()
        .map(|root| root.join("themes").join(name))
        .find(|dir| dir.is_dir())
        .unwrap_or_else(|| roots[0].join("themes").join(name));
    Ok(Some(dir))
}
