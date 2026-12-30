use super::{
    USAGE,
    wtch::{ensure_dir, replace_checked},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

const KINDS: [&str; 3] = ["modules", "configs", "logs"];
static FILE: OnceLock<PathBuf> = OnceLock::new();

fn fill_missing_paths(document: &mut Value) -> io::Result<bool> {
    let document = document
        .as_object_mut()
        .ok_or_else(|| invalid("expected a state object".into()))?;
    let paths = document.entry("paths").or_insert(Value::Null);
    if paths.is_null() {
        *paths = serde_json::json!({});
    }
    let paths = paths
        .as_object_mut()
        .ok_or_else(|| invalid("expected a paths object".into()))?;
    let mut changed = false;
    for kind in ["modules", "configs", "logs"] {
        let list = paths.entry(kind).or_insert(Value::Null);
        if list.is_null() || list.as_array().is_some_and(Vec::is_empty) {
            *list = serde_json::json!(["default"]);
            changed = true;
        }
    }
    Ok(changed)
}

pub fn state_file(file: &str) -> io::Result<()> {
    let path = Path::new(file);
    if file.starts_with('-')
        || path.file_name().is_none()
        || path.ends_with("notifications.json")
        || path.ends_with("core.lock")
        || path.ends_with("core.jsonl")
        || path.is_symlink()
    {
        return Err(invalid(format!("invalid state file: {file}")));
    }
    FILE.set(std::path::absolute(path)?)
        .map_err(|_| io::Error::other(USAGE))
}

pub(super) fn override_file() -> Option<&'static PathBuf> {
    FILE.get()
}

pub(super) fn path() -> io::Result<PathBuf> {
    match FILE.get() {
        Some(file) => Ok(file.clone()),
        None => Ok(state_dir()?.join("state.json")),
    }
}

pub(super) fn state_dir() -> io::Result<PathBuf> {
    match FILE.get() {
        Some(file) => Ok(file.parent().unwrap().to_owned()),
        None => xdg("XDG_STATE_HOME", ".local/state"),
    }
}

pub(super) fn default_logs() -> io::Result<PathBuf> {
    resolve_one("logs", "default")
}

fn initial_state() -> Value {
    let mut state = json!({"clean":true, "paths":{}});
    for kind in KINDS {
        state["paths"][kind] = if FILE.get().is_some() {
            json!([format!("./my/{kind}"), "default"])
        } else {
            json!(["default"])
        };
    }
    state
}

fn is_module(value: &Value) -> bool {
    value["path"].is_string() && value["status"].is_string() && value.get("pid").is_some()
}

fn migrate(document: &mut Value) -> io::Result<bool> {
    let fields = document.as_object_mut().unwrap();
    let mut changed = false;
    if let Some(legacy) = fields.remove("module_id") {
        let records = legacy
            .as_object()
            .ok_or_else(|| invalid("invalid module_id".into()))?;
        for (id, value) in records {
            if !matches!(id.as_str(), "paths" | "profile" | "module_id" | "clean")
                && is_module(value)
            {
                fields.entry(id).or_insert_with(|| value.clone());
            }
        }
        changed = true;
    }
    Ok(changed)
}

#[derive(Clone)]
pub struct State {
    file: PathBuf,
    revision: Option<(u64, i64, i64)>,
    document: Value,
    base: Value,
    dirty: Option<Instant>,
    probes: BTreeMap<PathBuf, bool>,
    system: BTreeSet<PathBuf>,
    pub(super) warnings: BTreeSet<String>,
    logs: Vec<PathBuf>,
    configs: Vec<PathBuf>,
    modules: Vec<PathBuf>,
}

impl State {
    // Lock the parent because state.json is replaced by rename on each edit.
    pub(super) fn lock() -> io::Result<fs::File> {
        let parent = state_dir()?;
        ensure_dir(&parent)?;
        let lock = fs::File::open(parent)?;
        lock.lock()?;
        Ok(lock)
    }

    pub(super) fn changed(&self) -> io::Result<bool> {
        Ok(revision(&self.file)? != self.revision)
    }

    pub(super) fn paths_changed(&self) -> bool {
        self.probes
            .iter()
            .any(|(path, was)| accessible(path) != *was)
    }

    // Only the user's XDG defaults belong to us. A missing custom root may
    // be an unmounted volume, even between two consecutive watcher checks.
    pub(super) fn prepare(&self) -> io::Result<()> {
        for (kind, roots) in [
            ("modules", &self.modules),
            ("configs", &self.configs),
            ("logs", &self.logs),
        ] {
            for root in roots {
                if !root.is_dir() {
                    if *root != resolve_one(kind, "default")? {
                        return Err(io::Error::other(format!("{} unavailable", root.display())));
                    }
                    ensure_dir(root)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn load() -> io::Result<Self> {
        let file = path()?;
        let rev = revision(&file)?;
        let document: Value = match fs::read(&file) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|error| invalid(format!("{}: {error}", file.display())))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => initial_state(),
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", file.display()),
                ));
            }
        };
        let mut state = Self {
            revision: rev,
            file,
            base: document.clone(),
            document,
            dirty: None,
            probes: BTreeMap::new(),
            system: BTreeSet::new(),
            warnings: BTreeSet::new(),
            logs: vec![],
            configs: vec![],
            modules: vec![],
        };
        state.reset()?;
        Ok(state)
    }

    pub(super) fn reset(&mut self) -> io::Result<()> {
        if fill_missing_paths(&mut self.document)? | migrate(&mut self.document)? {
            self.dirty.get_or_insert(Instant::now());
        }
        if let Some(name) = self.document.get("profile").filter(|p| !p.is_null())
            && name
                .as_str()
                .is_none_or(|s| s.contains(['/', '\0']) || matches!(s, "." | ".."))
        {
            return Err(invalid("invalid profile".into()));
        }
        self.probes.clear();
        self.system.clear();
        self.warnings.clear();
        self.modules.clear();
        self.configs.clear();
        self.logs.clear();
        let entries = serde_json::from_value(self.document["paths"].clone())?;
        self.extend_paths(&entries).map(|_| ())
    }

    pub(super) fn profile(&self) -> Option<&str> {
        self.document["profile"].as_str()
    }

    pub(super) fn extend_paths(
        &mut self,
        paths: &BTreeMap<String, Vec<String>>,
    ) -> io::Result<Vec<PathBuf>> {
        let mut configs = Vec::new();
        for (kind, roots) in [
            ("modules", &mut self.modules),
            ("configs", &mut self.configs),
            ("logs", &mut self.logs),
        ] {
            let Some(entries) = paths.get(kind) else {
                continue;
            };
            let mut first = Vec::new();
            for entry in entries {
                if entry == "default" {
                    defaults(kind, &mut first, &mut self.probes, &mut self.system)?;
                    continue;
                }
                let path = resolve_one(kind, entry)?;
                let present = accessible(&path);
                self.probes.insert(path.clone(), present);
                if present {
                    first.push(path.canonicalize()?);
                } else {
                    self.warnings.insert(format!(
                        "paths.{kind}: {} unavailable; skipping",
                        path.display()
                    ));
                }
            }
            if kind == "configs" {
                configs = first.clone();
            }
            first.append(roots);
            if first.is_empty() {
                defaults(kind, &mut first, &mut self.probes, &mut self.system)?;
            }
            let mut seen = BTreeSet::new();
            first.retain(|p| seen.insert(p.clone()));
            *roots = first;
        }
        Ok(configs)
    }

    pub(super) fn system(&self, path: &Path) -> bool {
        self.system.iter().any(|root| path.starts_with(root))
    }

    pub(super) fn records(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.document
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, value)| is_module(value))
    }

    pub(super) fn update_modules(&mut self, mut modules: Value) -> io::Result<()> {
        let records = modules.as_object_mut().unwrap();
        for (id, record) in records.iter_mut() {
            if let Some(old) = self.document[id].as_object() {
                for (key, value) in old {
                    record
                        .as_object_mut()
                        .unwrap()
                        .entry(key)
                        .or_insert_with(|| value.clone());
                }
            }
        }
        let mut next = self.document.clone();
        let fields = next.as_object_mut().unwrap();
        fields.retain(|_, value| !is_module(value));
        fields.append(records);
        if self.document == next {
            return Ok(());
        }
        self.document = next;
        self.dirty.get_or_insert(Instant::now());
        Ok(())
    }

    pub(super) fn select(&mut self, name: &str) -> io::Result<()> {
        if self.profile() == Some(name) && self.revision.is_some() {
            return Ok(());
        }
        self.document["profile"] = Value::from(name);
        self.save()
    }

    pub(super) fn clean(&self) -> bool {
        self.document["clean"] != false
    }

    pub(super) fn mark(&mut self, clean: bool) -> io::Result<()> {
        self.sync()?;
        self.document["clean"] = Value::Bool(clean);
        self.save()
    }

    pub(super) fn interval(&self, debounce: Duration) -> Duration {
        match self.dirty {
            Some(t) if t.elapsed() < Duration::from_secs(3) => {
                debounce.min(Duration::from_secs(3).saturating_sub(t.elapsed()))
            }
            _ => debounce,
        }
    }

    pub(super) fn flush(&mut self, first: bool) -> io::Result<()> {
        if self
            .dirty
            .is_some_and(|t| first || t.elapsed() >= Duration::from_secs(3))
        {
            self.save()?;
        }
        Ok(())
    }

    pub(super) fn sync(&mut self) -> io::Result<()> {
        let rev = revision(&self.file)?;
        if rev == self.revision {
            return Ok(());
        }
        if rev.is_none() {
            self.revision = None;
            self.dirty = Some(Instant::now());
            return Ok(());
        }
        let disk: Value = serde_json::from_slice(&fs::read(&self.file)?)
            .map_err(|e| invalid(format!("{}: {e}", self.file.display())))?;
        if !disk.is_object() {
            return Err(invalid("expected a state object".into()));
        }
        let mut merged = merge(&self.base, &self.document, &disk);
        for (id, record) in self.records() {
            if !merged[id].is_object() {
                merged[id] = record.clone();
            }
            for key in ["pid", "status", "path"] {
                merged[id][key] = record[key].clone();
            }
        }
        if let Some(clean) = self.document.get("clean") {
            merged["clean"] = clean.clone();
        }
        let mut next = self.clone();
        next.document = merged;
        next.base = disk;
        next.revision = rev;
        next.reset()?;
        if next.document != next.base {
            next.dirty.get_or_insert(Instant::now());
        }
        *self = next;
        Ok(())
    }

    pub(super) fn save(&mut self) -> io::Result<()> {
        if self.profile().is_none_or(str::is_empty) {
            let (name, _) = super::conf::choose_profile(self)?;
            self.document["profile"] = Value::String(name);
        }
        ensure_dir(self.file.parent().unwrap())?;
        let data = serde_json::to_vec_pretty(&self.document)?;
        replace_checked(&self.file, &data, || {
            if self.changed()? {
                return Err(io::Error::other("state changed during save; retrying"));
            }
            Ok(())
        })?;
        self.revision = revision(&self.file)?;
        self.base = self.document.clone();
        self.dirty = None;
        Ok(())
    }

    pub(super) fn logs(&self) -> &[PathBuf] {
        &self.logs
    }

    pub(super) fn configs(&self) -> &[PathBuf] {
        &self.configs
    }

    pub(super) fn restore_configs(&mut self, paths: Vec<PathBuf>) {
        self.configs = paths;
    }

    pub(super) fn modules(&self) -> &[PathBuf] {
        &self.modules
    }
}

// Apply local edits only where the editor left the base unchanged.
fn merge(base: &Value, local: &Value, disk: &Value) -> Value {
    if base == disk {
        return local.clone();
    }
    let (Some(current), Some(mut result)) = (local.as_object(), disk.as_object().cloned()) else {
        return disk.clone();
    };
    if let Some(old) = base.as_object() {
        for (k, v) in old {
            if !current.contains_key(k) && result.get(k) == Some(v) {
                result.remove(k);
            }
        }
    }
    for (k, v) in current {
        if result.get(k) == base.get(k) {
            result.insert(k.clone(), v.clone());
        } else if let Some(other) = result.get_mut(k) {
            *other = merge(&base[k], v, other);
        }
    }
    Value::Object(result)
}

fn revision(file: &Path) -> io::Result<Option<(u64, i64, i64)>> {
    match fs::metadata(file) {
        Ok(m) => Ok(Some((m.ino(), m.ctime(), m.ctime_nsec()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn show_state(category: Option<&str>) -> io::Result<()> {
    let _lock = State::lock()?;
    let state = if category.is_some() {
        super::conf::working_state()?
    } else {
        State::load()?
    };
    for warning in &state.warnings {
        eprintln!("meow-de: warning: {warning}");
    }
    let paths = json!({"modules":state.modules,"logs":state.logs,"configs":state.configs});
    let value = match category {
        None => &state.document,
        Some("") => &paths,
        Some(key) => paths.get(key).ok_or_else(|| io::Error::other(USAGE))?,
    };
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub fn edit_paths(action: &str, target: &str, confirmed: bool) -> io::Result<()> {
    let (category, dir) = target.split_once(':').unwrap_or_default();
    if !matches!(action, "set" | "add" | "remove" | "trash")
        || !KINDS.contains(&category)
        || dir.is_empty()
    {
        return Err(io::Error::other(USAGE));
    }
    let path = resolve_one(category, dir)?;
    let _lock = State::lock()?;
    let mut state = State::load()?;
    let paths = resolve(
        category,
        serde_json::from_value(state.document["paths"][category].clone())?,
    )?;
    let index = paths.iter().position(|existing| *existing == path);
    if action == "set" {
        let list = state.document["paths"][category].as_array_mut().unwrap();
        if let Some(i) = index {
            list.remove(i);
        }
        list.insert(0, Value::from(dir));
    } else if action == "add" {
        if index.is_some() {
            return Ok(());
        }
        state.document["paths"][category]
            .as_array_mut()
            .unwrap()
            .push(Value::from(dir));
    } else {
        let index = index.ok_or_else(|| io::Error::other("path is not registered"))?;
        if paths.len() == 1 {
            return Err(io::Error::other("cannot remove the last working directory"));
        }
        if action == "trash" {
            state.check_trash_target(&path, confirmed)?;
        }
        let removed = state.document["paths"][category]
            .as_array_mut()
            .unwrap()
            .remove(index);
        if action == "trash" {
            state.save()?;
            if let Err(error) = trash(&path) {
                state.document["paths"][category]
                    .as_array_mut()
                    .unwrap()
                    .insert(index, removed);
                state.save()?;
                return Err(error);
            }
            return Ok(());
        }
    }
    if matches!(action, "set" | "add") && dir != "default" && !accessible(&path) {
        eprintln!("meow-de: warning: {} unavailable; skipping", path.display());
    }
    state.save()
}

impl State {
    fn check_trash_target(&self, path: &Path, confirmed: bool) -> io::Result<()> {
        let target = path.canonicalize()?;
        if !path.is_dir()
            || path != target
            || home()?.canonicalize()?.starts_with(&target)
            || env::current_dir()?.starts_with(&target)
            || state_dir()?.canonicalize()?.starts_with(&target)
        {
            return Err(io::Error::other(
                "refusing to trash a protected path or symlink",
            ));
        }
        let mut matches = 0;
        let mut roots = Vec::new();
        for kind in KINDS {
            roots.extend(resolve(
                kind,
                serde_json::from_value(self.document["paths"][kind].clone())?,
            )?);
        }
        for root in roots {
            let other = match root.canonicalize() {
                Ok(other) => other,
                Err(error) if error.kind() == io::ErrorKind::NotFound => root.clone(),
                Err(error) => return Err(error),
            };
            if other.starts_with(&target) || target.starts_with(&other) {
                matches += 1;
            }
        }
        if matches != 1 {
            return Err(io::Error::other(
                "directory overlaps another registered path",
            ));
        }
        if !confirmed {
            return Err(io::Error::other(format!(
                "move {} and all its contents to trash? repeat with --confirm",
                target.display()
            )));
        }
        Ok(())
    }
}

pub(super) fn trash(path: &Path) -> io::Result<()> {
    let status = std::process::Command::new("gio")
        .arg("trash")
        .arg(path)
        .status()
        .map_err(|error| io::Error::other(format!("cannot run gio trash: {error}")))?;
    if !status.success() {
        return Err(io::Error::other(format!("gio trash failed: {status}")));
    }
    Ok(())
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn home() -> io::Result<PathBuf> {
    env::home_dir()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("cannot determine home directory"))
}

fn xdg(variable: &str, fallback: &str) -> io::Result<PathBuf> {
    let base = match env::var_os(variable).map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        _ => home()?.join(fallback),
    };
    Ok(base.join("meow-de"))
}

fn resolve(name: &str, entries: Vec<String>) -> io::Result<Vec<PathBuf>> {
    if entries.is_empty() {
        return Err(invalid(format!("state.json: paths.{name} is empty")));
    }
    entries
        .iter()
        .map(|entry| resolve_one(name, entry))
        .collect()
}

fn accessible(path: &Path) -> bool {
    path.is_dir() && fs::read_dir(path).is_ok()
}

fn defaults(
    kind: &str,
    roots: &mut Vec<PathBuf>,
    probes: &mut BTreeMap<PathBuf, bool>,
    system: &mut BTreeSet<PathBuf>,
) -> io::Result<()> {
    let user = resolve_one(kind, "default")?;
    roots.push(user.canonicalize().unwrap_or(user));
    let (variable, fallback, suffix) = match kind {
        "configs" => ("XDG_CONFIG_DIRS", "/etc/xdg", "meow-de"),
        "modules" => (
            "XDG_DATA_DIRS",
            "/usr/local/share:/usr/share",
            "meow-de/modules",
        ),
        _ => return Ok(()),
    };
    let dirs = env::var_os(variable)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.into());
    for dir in env::split_paths(&dirs).filter(|p| p.is_absolute()) {
        let path = dir.join(suffix);
        let present = accessible(&path);
        probes.insert(path.clone(), present);
        if present {
            let path = path.canonicalize()?;
            if !roots.contains(&path) {
                system.insert(path.clone());
                roots.push(path);
            }
        }
    }
    Ok(())
}

fn resolve_one(name: &str, entry: &str) -> io::Result<PathBuf> {
    let path = Path::new(&entry);
    if entry == "default" {
        match name {
            "modules" => Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("modules")),
            "configs" => xdg("XDG_CONFIG_HOME", ".config"),
            "logs" => Ok(xdg("XDG_STATE_HOME", ".local/state")?.join("logs")),
            _ => Err(io::Error::other(USAGE)),
        }
    } else if entry.contains('\0') {
        Err(invalid(format!("state.json: NUL in paths.{name}")))
    } else if let Ok(relative) = path.strip_prefix("~") {
        Ok(home()?.join(relative))
    } else if entry.starts_with("./") {
        Ok(std::path::absolute(path)?)
    } else if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        Err(invalid(format!(
            "state.json: invalid paths.{name} entry {entry:?}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_merge_keeps_independent_changes_and_manual_conflicts() {
        let base = json!({"profile":"work","mods":{"a":1,"b":2},"gone":true});
        let local = json!({"profile":"day","mods":{"a":2,"b":2},"gone":true});
        let disk = json!({"profile":"night","mods":{"a":1,"b":3}});
        assert_eq!(
            merge(&base, &local, &disk),
            json!({"profile":"night","mods":{"a":2,"b":3}})
        );
    }

    #[test]
    fn preserves_search_order() {
        let entries = vec!["~/modules/".into(), "default".into(), "/opt/modules".into()];
        let paths = resolve("modules", entries).unwrap();
        assert_eq!(
            paths,
            [
                home().unwrap().join("modules"),
                xdg("XDG_DATA_HOME", ".local/share")
                    .unwrap()
                    .join("modules"),
                "/opt/modules".into()
            ]
        );
    }

    #[test]
    fn rejects_missing_or_invalid_paths() {
        for entries in [
            vec![],
            vec!["relative".into()],
            vec!["default".into(), "".into()],
        ] {
            assert!(resolve("logs", entries).is_err());
        }
    }
}
