use super::{
    USAGE,
    wtch::{ensure_dir, replace_file},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    env, fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Paths {
    modules: Vec<String>,
    configs: Vec<String>,
    logs: Vec<String>,
}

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

fn workspace() -> io::Result<Option<&'static Path>> {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cwd = env::current_dir()?;
    Ok(core
        .parent()
        .filter(|root| (cwd == *root || cwd == core) && core.join("Cargo.toml").is_file()))
}

pub(super) fn state_dir() -> io::Result<PathBuf> {
    match workspace()? {
        Some(root) => Ok(root.join("core/target")),
        None => xdg("XDG_STATE_HOME", ".local/state"),
    }
}

fn initial_state() -> io::Result<Value> {
    if workspace()?.is_none() {
        return Ok(serde_json::json!({
            "paths": {"modules":["default"], "configs":["default"], "logs":["default"]}
        }));
    }
    let mut template: Value = serde_json::from_slice(include_bytes!("../../state.json"))?;
    template
        .as_object_mut()
        .unwrap()
        .retain(|_, value| !is_module(value));
    Ok(template)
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
            if !matches!(id.as_str(), "paths" | "profile" | "module_id") && is_module(value) {
                fields.entry(id).or_insert_with(|| value.clone());
            }
        }
        changed = true;
    }
    if let Some(root) = workspace()? {
        for kind in ["configs", "modules", "logs"] {
            if let Some(list) = fields["paths"][kind].as_array_mut() {
                for entry in list {
                    if entry
                        .as_str()
                        .is_some_and(|s| Path::new(s) == root.join("my").join(kind))
                    {
                        *entry = Value::String(format!("./my/{kind}"));
                        changed = true;
                    }
                }
            }
        }
    }
    Ok(changed)
}

pub struct State {
    file: PathBuf,
    revision: Option<(u64, i64, i64)>,
    document: Value,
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

    pub(super) fn missing(&self) -> io::Result<bool> {
        Ok(!self.file.try_exists()?)
    }

    pub(super) fn load() -> io::Result<Self> {
        let file = state_dir()?.join("state.json");
        let mut document: Value = match fs::read(&file) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|error| invalid(format!("{}: {error}", file.display())))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => initial_state()?,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", file.display()),
                ));
            }
        };
        let repaired = fill_missing_paths(&mut document)? | migrate(&mut document)?;
        let paths: Paths = serde_json::from_value(document["paths"].clone())
            .map_err(|error| invalid(format!("{}: {error}", file.display())))?;
        let mut state = Self {
            revision: revision(&file)?,
            file,
            document,
            logs: resolve("logs", paths.logs)?,
            configs: resolve("configs", paths.configs)?,
            modules: resolve("modules", paths.modules)?,
        };
        if repaired {
            state.save()?;
        }
        Ok(state)
    }

    pub(super) fn profile(&self) -> Option<&str> {
        self.document["profile"].as_str()
    }

    pub(super) fn extend_paths(
        &mut self,
        paths: &std::collections::BTreeMap<String, Vec<String>>,
    ) -> io::Result<()> {
        for (kind, roots) in [
            ("modules", &mut self.modules),
            ("configs", &mut self.configs),
            ("logs", &mut self.logs),
        ] {
            if let Some(entries) = paths.get(kind) {
                for entry in entries.iter().filter(|s| !s.is_empty()) {
                    let path = resolve_one(kind, entry)?;
                    if !roots.contains(&path) {
                        roots.push(path);
                    }
                }
            }
        }
        Ok(())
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
        if let Some(root) = workspace()? {
            for record in records.values_mut() {
                if let Some(relative) = record["path"]
                    .as_str()
                    .and_then(|s| Path::new(s).strip_prefix(root).ok())
                {
                    record["path"] = serde_json::to_value(Path::new(".").join(relative))?;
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
        if self.changed()? {
            return Err(io::Error::other(
                "state changed during module scan; retrying",
            ));
        }
        let previous = std::mem::replace(&mut self.document, next);
        if let Err(error) = self.save() {
            self.document = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn select(&mut self, name: &str) -> io::Result<()> {
        if self.profile() == Some(name) && self.revision.is_some() {
            return Ok(());
        }
        self.document["profile"] = Value::from(name);
        self.save()
    }

    pub(super) fn save(&mut self) -> io::Result<()> {
        if self.profile().is_none_or(str::is_empty) {
            let (name, _) = super::conf::choose_profile(self)?;
            self.document["profile"] = Value::String(name);
        }
        ensure_dir(self.file.parent().unwrap())?;
        replace_file(&self.file, &serde_json::to_vec_pretty(&self.document)?)?;
        self.revision = revision(&self.file)?;
        Ok(())
    }

    pub(super) fn logs(&self) -> &[PathBuf] {
        &self.logs
    }

    pub(super) fn configs(&self) -> &[PathBuf] {
        &self.configs
    }

    pub(super) fn modules(&self) -> &[PathBuf] {
        &self.modules
    }
}

fn revision(file: &Path) -> io::Result<Option<(u64, i64, i64)>> {
    match fs::metadata(file) {
        Ok(m) => Ok(Some((m.ino(), m.ctime(), m.ctime_nsec()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn edit_paths(action: &str, target: &str, confirmed: bool) -> io::Result<()> {
    let (category, dir) = target.split_once(':').unwrap_or_default();
    if !matches!(action, "add" | "remove" | "trash")
        || !matches!(category, "modules" | "configs" | "logs")
        || dir.is_empty()
    {
        return Err(io::Error::other(USAGE));
    }
    let path = resolve_one(category, dir)?;
    let _lock = State::lock()?;
    let mut state = State::load()?;
    let paths = match category {
        "modules" => &state.modules,
        "configs" => &state.configs,
        "logs" => &state.logs,
        _ => return Err(io::Error::other(USAGE)),
    };
    let index = paths.iter().position(|existing| *existing == path);
    if action == "add" {
        if index.is_some() {
            return Ok(());
        }
        ensure_dir(&path)?;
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
        for root in self.modules.iter().chain(&self.logs).chain(&self.configs) {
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
    } else if let Some(relative) = entry.strip_prefix("./")
        && let Some(root) = workspace()?
    {
        Ok(root.join(relative))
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
