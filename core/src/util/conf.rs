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
    layers: Vec<(PathBuf, Vec<u8>)>,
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
    resolve(&mut state)?;
    Ok(state)
}

fn overlay(base: &mut Value, value: Value) {
    if let (Some(target), Value::Object(fields)) = (base.as_object_mut(), &value) {
        for (key, child) in fields {
            overlay(target.entry(key).or_insert(Value::Null), child.clone());
        }
    } else {
        *base = value;
    }
}

pub(super) struct Resolved {
    name: String,
    file: PathBuf,
    layers: Vec<(PathBuf, Vec<u8>)>,
    settings: Settings,
}

pub(super) fn resolve(state: &mut State) -> io::Result<Resolved> {
    state.reset()?;
    let (name, dir) = choose_profile(state)?;
    let mut file = dir.join("core.json");
    let mut layers = Vec::new();
    let mut merged = json!({});
    let mut visited = std::collections::BTreeSet::new();
    while file.try_exists()? {
        visited.insert(file.canonicalize()?);
        let contents = fs::read(&file)?;
        let mut settings = parse_settings(&file, &contents)?;
        let mut layer: Value = serde_json::from_slice(&contents)?;
        if let Some(old) = layer
            .as_object_mut()
            .and_then(|map| map.remove("watch_debounce"))
        {
            layer["debounce"] = old;
        }
        overlay(&mut merged, layer);
        layers.push((file.clone(), contents));
        for entries in settings.paths.values_mut() {
            entries.retain(|p| !p.is_empty());
        }
        let previous = state.configs().to_vec();
        let configs = state.extend_paths(&settings.paths)?;
        let Some(next) = configs
            .iter()
            .map(|root| root.join("profiles").join(&name).join("core.json"))
            .find(|f| f.is_file())
        else {
            break;
        };
        if visited.contains(&next.canonicalize()?) {
            state
                .warnings
                .insert(format!("profile path cycle at {}", next.display()));
            state.restore_configs(previous);
            break;
        }
        file = next;
    }
    if state.system(&file) {
        file = state.configs()[0]
            .join("profiles")
            .join(&name)
            .join("core.json");
    }
    let settings = parse_settings(&file, &serde_json::to_vec(&merged)?)?;
    Ok(Resolved {
        name,
        file,
        layers,
        settings,
    })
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

pub(super) fn init(state: &mut State, resolved: Resolved) -> io::Result<(Watcher, Profile)> {
    let mut watcher = Watcher::default();
    for root in state.configs().iter().filter(|p| !state.system(p)) {
        watcher.require(&root.join("profiles"))?;
        watcher.require(&root.join("themes"))?;
    }
    let Resolved {
        name,
        file,
        mut layers,
        settings,
    } = resolved;
    // The user can delete a profile. Only its container is a required directory.
    ensure_dir(file.parent().unwrap())?;
    let changed = Arc::new(AtomicBool::new(false));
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
            dirty.store(true, Ordering::Release);
        }
    })?;
    let contents = match layers.last() {
        Some((source, bytes)) if source == &file => bytes.clone(),
        // A system profile is a read-only template. Seed the user's copy once.
        Some((_, bytes)) => bytes.clone(),
        None => serde_json::to_vec_pretty(&Settings::default())?,
    };
    restore_file(&file, &contents)?;
    if layers.is_empty() || (layers.len() == 1 && state.system(&layers[0].0)) {
        layers = vec![(file.clone(), contents.clone())];
    }
    let theme_dir = theme_dir(state, &settings.theme)?;
    let profile = Profile {
        layers,
        needs_defaults: true,
        changed,
        file,
        contents,
        settings,
        theme_dir,
    };
    if let Some(selected) = state.profile().filter(|selected| *selected != name) {
        state.warnings.insert(format!(
            "Profile {selected:?} is unavailable. Switched to {name:?}."
        ));
    }
    state.select(&name)?;
    Ok((watcher, profile))
}

impl Profile {
    pub(super) fn enabled(&self, id: &str) -> bool {
        self.settings.enabled(id)
    }

    pub(super) fn theme(&self) -> &str {
        &self.settings.theme
    }

    pub(super) fn allows(&self, id: &str, list: &str, key: &str) -> bool {
        self.settings
            .modules
            .get(id)
            .and_then(|v| v[list].as_array())
            .is_some_and(|list| list.iter().any(|v| v == key))
    }

    pub fn toggle(&mut self, id: &str, on: bool) -> io::Result<()> {
        let mut doc: Value = serde_json::from_slice(&self.contents)?;
        let mut items = self.settings.modules.clone();
        let item = items.entry(id).or_insert_with(|| json!({}));
        if !item.is_object() {
            return Err(io::Error::other("invalid module settings"));
        }
        item["enable"] = json!(on);
        doc["modules"][id]["enable"] = json!(on);
        self.write(doc, items)
    }

    pub(super) fn log(&self) {
        logr::log(
            logr::Level::Debug,
            "conf",
            "config.load",
            "Loading core configuration",
            Some(json!({"path":self.file})),
        );
    }

    fn missing(&self) -> bool {
        !self.file.parent().unwrap().is_dir()
            || self
                .layers
                .iter()
                .any(|(file, _)| !file.parent().unwrap().is_dir())
    }

    pub(super) fn reselect(&self, state: &mut State) -> io::Result<Resolved> {
        let resolved = resolve(state)?;
        if self.missing() && state.profile() == Some(&resolved.name) {
            if self.file == resolved.file && !self.file.parent().unwrap().is_dir() {
                // No replacement exists and we need to recreate the sole default.
                ensure_dir(self.file.parent().unwrap())?;
                restore_file(&self.file, &self.contents)?;
                let restored = resolve(state)?;
                state.warnings.insert(format!(
                    "Profile {:?} was removed. Restored the last settings.",
                    restored.name
                ));
                return Ok(restored);
            }
            state.warnings.insert(format!(
                "A directory of profile {:?} disappeared. Using {}.",
                resolved.name,
                resolved.file.display()
            ));
        }
        Ok(resolved)
    }

    pub(super) fn changed(&mut self, state: &State) -> io::Result<bool> {
        if self.missing() {
            return Ok(true);
        }
        if !self.file.is_file() {
            restore_file(&self.file, &self.contents)?;
            self.needs_defaults = true;
        }
        if !self.changed.swap(false, Ordering::Acquire) {
            return Ok(false);
        }
        self.needs_defaults = true;
        for (file, bytes) in &self.layers {
            if !file.is_file() && !state.system(file) {
                restore_file(file, bytes)?;
            }
        }
        Ok(true)
    }

    pub(super) fn matches(&self, resolved: &Resolved) -> bool {
        self.layers == resolved.layers && self.file == resolved.file
    }

    pub(super) fn needs_defaults(&self) -> bool {
        self.needs_defaults
    }

    pub(super) fn interval(&self) -> Duration {
        Duration::from_millis(self.settings.debounce)
    }

    pub(super) fn refresh(&mut self) -> io::Result<()> {
        if let Some(dir) = &self.theme_dir {
            self.needs_defaults |= !dir.is_dir();
            ensure_dir(dir)?;
        }
        Ok(())
    }

    fn register_modules(&mut self, cards: &Cards) -> io::Result<()> {
        let mut modules = self.settings.modules.clone();
        let mut document: Value = serde_json::from_slice(&self.contents)?;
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
                document["modules"][id]["enable"] = Value::Bool(enable);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        self.write(document, modules)
    }

    fn write(&mut self, document: Value, modules: Map<String, Value>) -> io::Result<()> {
        let contents = serde_json::to_vec_pretty(&document)?;
        if fs::read(&self.file)? != self.contents {
            self.changed.store(true, Ordering::Release);
            return Err(io::Error::other(
                "core.json changed during module discovery; retrying",
            ));
        }
        replace_file(&self.file, &contents)?;
        if let Some((_, bytes)) = self.layers.iter_mut().find(|(file, _)| file == &self.file) {
            bytes.clone_from(&contents);
        }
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
            for (dir, value) in [
                (self.file.parent(), card.profile()),
                (self.theme_dir.as_deref(), card.theme()),
            ] {
                if let (Some(dir), Some(value)) = (dir, value) {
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

impl Resolved {
    pub fn enabled(&self, id: &str) -> bool {
        self.settings.enabled(id)
    }
}

impl Settings {
    fn enabled(&self, id: &str) -> bool {
        self.modules
            .get(id)
            .and_then(|v| v.get("enable").or_else(|| v.get("enabled")))
            .and_then(Value::as_bool)
            .unwrap_or(false)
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
        theme_dir(state, &settings.theme)?;
    }
    Ok(())
}

fn write_clean(dir: &Path, cards: &Cards) -> io::Result<()> {
    let mut settings = Settings::default();
    for (id, card) in cards {
        settings
            .modules
            .insert(id.clone(), json!({"enable": false}));
        if let Some(value) = card.profile() {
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

fn theme_dir(state: &State, name: &str) -> io::Result<Option<PathBuf>> {
    let roots = state.configs();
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
        .find(|dir| !state.system(dir) && dir.is_dir())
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
    for root in state.configs().iter().filter(|p| !state.system(p)) {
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
