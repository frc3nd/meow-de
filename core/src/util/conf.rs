use super::{
    USAGE, logr,
    mods::{self, Cards},
    stat::State,
    wtch::{Watcher, ensure_dir, rename_new, replace_file, restore_file},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    io::Read,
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
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    paths: BTreeMap<String, Vec<String>>,
    modules: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "default".into(),
            debounce: 100,
            paths: BTreeMap::new(),
            modules: Map::new(),
        }
    }
}

pub(super) struct Profile {
    paths_changed: bool,
    needs_defaults: bool,
    changed: Arc<AtomicBool>,
    file: PathBuf,
    contents: Vec<u8>,
    settings: Settings,
    theme_dir: Option<PathBuf>,
}

fn random_index(count: usize) -> io::Result<usize> {
    if count == 1 {
        return Ok(0);
    }
    let mut random = fs::File::open("/dev/urandom")?;
    let mut bytes = [0; size_of::<usize>()];
    let limit = usize::MAX - usize::MAX % count;
    loop {
        random.read_exact(&mut bytes)?;
        let value = usize::from_ne_bytes(bytes);
        if value < limit {
            return Ok(value % count);
        }
    }
}

fn available(state: &State) -> io::Result<BTreeMap<String, PathBuf>> {
    let mut profiles = BTreeMap::new();
    for root in state.configs() {
        let dir = root.join("profiles");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Ok(name) = entry.file_name().into_string()
            {
                profiles.entry(name).or_insert_with(|| entry.path());
            }
        }
    }
    Ok(profiles)
}

pub(super) fn working_state() -> io::Result<State> {
    let mut state = State::load()?;
    if let Some(name) = state.profile()
        && let Some(dir) = available(&state)?.get(name)
    {
        let file = dir.join("core.json");
        if file.try_exists()? {
            let settings = parse_settings(&file, &fs::read(&file)?)?;
            state.extend_paths(&settings.paths)?;
        }
    }
    Ok(state)
}

pub(super) fn choose_profile(state: &State) -> io::Result<(String, PathBuf)> {
    let mut profiles = available(state)?;
    let (name, dir) =
        if let Some(selected) = state.profile().and_then(|name| profiles.remove_entry(name)) {
            selected
        } else if profiles.is_empty() {
            (
                "default".into(),
                state.configs()[0].join("profiles/default"),
            )
        } else {
            if profiles.len() > 1 {
                profiles.remove("default");
            }
            let index = random_index(profiles.len())?;
            profiles.into_iter().nth(index).unwrap()
        };
    Ok((name, dir))
}

pub(super) fn init(state: &mut State) -> io::Result<(Watcher, Profile)> {
    let mut watcher = Watcher::default();
    for root in state.configs() {
        watcher.require(&root.join("profiles"))?;
        watcher.require(&root.join("themes"))?;
    }
    let (name, dir) = choose_profile(state)?;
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
            logr::log();
            dirty.store(true, Ordering::Release);
        }
    })?;
    let mut profile = Profile {
        paths_changed: false,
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
    pub(super) fn paths_changed(&self) -> bool {
        self.paths_changed
    }

    pub(super) fn paths_applied(&mut self) {
        self.paths_changed = false;
    }

    pub(super) fn needs_defaults(&self) -> bool {
        self.needs_defaults
    }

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
            let settings = parse_settings(&self.file, &contents)?;
            self.theme_dir = theme_dir(state.configs(), &settings.theme)?;
            self.paths_changed |= settings.paths != self.settings.paths;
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

fn parse_settings(file: &Path, contents: &[u8]) -> io::Result<Settings> {
    let settings: Settings = serde_json::from_slice(contents)
        .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))?;
    if settings.debounce == 0 {
        return Err(io::Error::other("debounce must be positive"));
    }
    Ok(settings)
}

fn validate_profile(state: &State, dir: &Path) -> io::Result<()> {
    let file = dir.join("core.json");
    if file.try_exists()? {
        let settings = parse_settings(&file, &fs::read(&file)?)?;
        theme_dir(state.configs(), &settings.theme)?;
    }
    Ok(())
}

fn write_clean(dir: &Path, cards: &Cards) -> io::Result<()> {
    let mut settings = Settings::default();
    for (id, card) in cards {
        settings
            .modules
            .insert(id.clone(), json!({"enable": false}));
        if let Some(value) = card.config.get("profile").filter(|v| v.is_object()) {
            write_default(&dir.join(format!("{id}.json")), value)?;
        }
    }
    fs::write(dir.join("core.json"), serde_json::to_vec_pretty(&settings)?)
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

pub fn edit_profile(action: &str, name: &str, select: bool) -> io::Result<()> {
    if !matches!(action, "create" | "copy" | "select")
        || name.trim().is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\0'])
    {
        return Err(io::Error::other(USAGE));
    }
    let _lock = State::lock()?;
    let mut state = State::load()?;
    let profiles = available(&state)?;
    if action == "select" {
        let dir = profiles
            .get(name)
            .ok_or_else(|| io::Error::other("unknown profile"))?;
        validate_profile(&state, dir)?;
        return state.select(name);
    }
    if profiles.contains_key(name) {
        return Err(io::Error::other("profile already exists"));
    }
    let root = &state.configs()[0];
    let parent = root.join("profiles");
    ensure_dir(&parent)?;
    let stage = root.join(format!(".meow-profile-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| {
        if action == "create" {
            write_clean(&stage, &mods::discover(&working_state()?, false)?)?;
        } else {
            let active = state
                .profile()
                .and_then(|id| profiles.get(id))
                .ok_or_else(|| io::Error::other("no active profile to copy"))?;
            if stage.canonicalize()?.starts_with(active.canonicalize()?) {
                return Err(io::Error::other("cannot copy a profile into itself"));
            }
            copy_dir(active, &stage)?;
            validate_profile(&state, &stage)?;
        }
        rename_new(&stage, &parent.join(name))
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&stage);
        return Err(error);
    }
    if select {
        state.select(name)?;
    }
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(&target)?;
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        } else {
            return Err(io::Error::other(format!(
                "cannot copy link or special file: {}",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

pub(super) fn archives(state: &State, cards: &Cards) -> io::Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut archived = BTreeMap::<String, Vec<PathBuf>>::new();
    for root in state.configs() {
        for kind in ["profiles", "themes"] {
            let parent = root.join(kind);
            if !parent.try_exists()? || parent.is_symlink() {
                continue;
            }
            for dir in fs::read_dir(parent)? {
                let dir = dir?;
                if !dir.file_type()?.is_dir() {
                    continue;
                }
                for entry in fs::read_dir(dir.path())? {
                    let entry = entry?;
                    let path = entry.path();
                    if entry.file_type()?.is_file()
                        && path.extension().is_some_and(|ext| ext == "json")
                        && let Some(id) = path.file_stem().and_then(|s| s.to_str())
                        && id != "core"
                        && !cards.contains_key(id)
                    {
                        archived.entry(id.to_owned()).or_default().push(path);
                    }
                }
            }
        }
    }
    for files in archived.values_mut() {
        files.sort();
        files.dedup();
    }
    Ok(archived)
}
