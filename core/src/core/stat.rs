use super::wtch::{ensure_dir, replace_file};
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
    #[serde(default = "default_logs")]
    logs: Vec<String>,
}

fn default_logs() -> Vec<String> {
    vec!["default".into()]
}

fn workspace() -> io::Result<Option<&'static Path>> {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cwd = env::current_dir()?;
    Ok(core
        .parent()
        .filter(|root| (cwd == *root || cwd == core) && core.join("Cargo.toml").is_file()))
}

fn state_dir() -> io::Result<PathBuf> {
    match workspace()? {
        Some(root) => Ok(root.join("core/target")),
        None => xdg("XDG_STATE_HOME", ".local/state"),
    }
}

fn initial_state() -> io::Result<Value> {
    let Some(root) = workspace()? else {
        return Ok(serde_json::json!({
            "profile": "default",
            "paths": {"modules":["default"], "configs":["default"], "logs":["default"]},
            "module_id": {}
        }));
    };
    let mut template: Value = serde_json::from_slice(include_bytes!("../../state.json"))?;
    for kind in ["modules", "configs", "logs"] {
        let paths = template["paths"][kind]
            .as_array_mut()
            .ok_or_else(|| invalid(format!("missing paths.{kind}")))?;
        for path in paths {
            if let Some(relative) = path.as_str().and_then(|s| s.strip_prefix("./")) {
                *path = serde_json::to_value(root.join(relative))?;
            }
        }
    }
    // The checkout may contain different modules than the example snapshot.
    template["module_id"] = serde_json::json!({});
    Ok(template)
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
        let document: Value = match fs::read(&file) {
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
        let paths: Paths = serde_json::from_value(document["paths"].clone())
            .map_err(|error| invalid(format!("{}: {error}", file.display())))?;
        Ok(Self {
            revision: revision(&file)?,
            file,
            document,
            logs: resolve("logs", paths.logs)?,
            configs: resolve("configs", paths.configs)?,
            modules: resolve("modules", paths.modules)?,
        })
    }

    pub(super) fn profile(&self) -> Option<&str> {
        self.document["profile"].as_str()
    }

    pub(super) fn update_modules(&mut self, modules: Value) -> io::Result<()> {
        if self.document["module_id"] == modules {
            return Ok(());
        }
        let _lock = Self::lock()?;
        if self.changed()? {
            return Err(io::Error::other(
                "state changed during module scan; retrying",
            ));
        }
        let previous = self.document["module_id"].take();
        self.document["module_id"] = modules;
        if let Err(error) = self.save() {
            self.document["module_id"] = previous;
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

pub const USAGE: &str = "usage: meow-de --stat {add|remove} {modules|configs|logs}:dir";

pub fn edit_paths(action: &str, target: &str) -> io::Result<()> {
    let (category, dir) = target.split_once(':').unwrap_or_default();
    if !matches!(action, "add" | "remove")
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
    if category == "logs" && state.document["paths"].get("logs").is_none() {
        state.document["paths"]["logs"] = serde_json::json!(["default"]);
    }
    let entries = state.document["paths"][category]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("invalid path list"))?;
    let index = paths.iter().position(|existing| *existing == path);
    if action == "add" {
        if index.is_some() {
            return Ok(());
        }
        ensure_dir(&path)?;
        entries.push(Value::from(dir));
    } else {
        let index = index.ok_or_else(|| io::Error::other("path is not registered"))?;
        if paths.len() == 1 {
            return Err(io::Error::other("cannot remove the last working directory"));
        }
        entries.remove(index);
    }
    state.save()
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
