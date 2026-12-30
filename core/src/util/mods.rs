use super::{
    Instance, USAGE, conf, logr, ntfy,
    stat::State,
    wtch::{Event, Watcher, rename_new},
};
use notify::{
    EventKind,
    event::{CreateKind, ModifyKind, RemoveKind},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) type Cards = BTreeMap<String, Card>;

#[derive(Serialize, PartialEq)]
pub(super) struct Card {
    path: PathBuf,
    status: &'static str,
    pid: Option<u32>,
    #[serde(skip)]
    raw: Value,
}

use Kind::*;
enum Kind {
    Required,
    Entry,
    Text,
    Object,
    List,
}

// Only these paths have aliases. Keys inside user data are literal.
const FIELDS: &[(&str, &str, &str, Kind)] = &[
    ("", "id", "id", Required),
    ("", "version", "ver", Object),
    ("version", "core", "core", Required),
    ("version", "module", "modl", Required),
    ("", "main", "main", Entry),
    ("", "config", "conf", Object),
    ("config", "profile", "prfl", Object),
    ("config", "theme", "them", Object),
    ("", "access", "accs", Object),
    ("access", "permissions", "perm", List),
    ("access", "subscriptions", "subs", List),
    ("", "name", "name", Text),
    ("", "description", "desc", Text),
];

impl Card {
    fn parse(raw: Value, path: PathBuf) -> io::Result<Self> {
        let card = Self {
            raw,
            path,
            status: "inactive",
            pid: None,
        };
        for &(parent, key, alias, ref kind) in FIELDS {
            let obj = card.get(parent).unwrap_or(&Value::Null);
            let name = if parent.is_empty() {
                key.to_owned()
            } else {
                format!("{parent}.{key}")
            };
            if key != alias && obj.get(key).is_some() && obj.get(alias).is_some() {
                return Err(io::Error::other(format!(
                    "duplicate keys: {name} and {alias}"
                )));
            }
            if let Some(v) = obj.get(key).or_else(|| obj.get(alias)) {
                let ok = match kind {
                    Required => v.as_str().is_some_and(|s| !s.trim().is_empty()),
                    Entry | Text => v.is_string(),
                    Object => v.is_object(),
                    List => v.is_array(),
                };
                if !ok {
                    return Err(io::Error::other(format!("invalid {name}")));
                }
            } else if matches!(kind, Required | Entry) {
                return Err(io::Error::other(format!("missing {name}")));
            }
        }
        let id = card.text("id");
        if id.starts_with('.')
            || matches!(id, "core" | "profile" | "paths" | "module_id" | "clean")
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        {
            return Err(io::Error::other("invalid module id"));
        }
        Ok(card)
    }

    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        if key.is_empty() {
            return Some(&self.raw);
        }
        if key.starts_with('/') {
            return self.raw.pointer(key);
        }
        let mut obj = &self.raw;
        let mut scope = Some("");
        for part in key.split('.') {
            let alias = FIELDS.iter().find(|(parent, long, short, _)| {
                scope == Some(*parent) && (part == *long || part == *short)
            });
            if let Some((_, long, short, _)) = alias {
                obj = obj.get(*long).or_else(|| obj.get(*short))?;
                scope = Some(*long);
            } else {
                obj = if obj.is_array() {
                    obj.get(part.parse::<usize>().ok()?)?
                } else {
                    obj.get(part)?
                };
                scope = None;
            }
        }
        Some(obj)
    }

    fn text(&self, key: &str) -> &str {
        self.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    pub(super) fn profile(&self) -> Option<&Value> {
        self.get("config.profile")
    }

    pub(super) fn theme(&self) -> Option<&Value> {
        self.get("config.theme")
    }

    pub(super) fn requests(&self, list: &str, key: &str) -> bool {
        self.get(&format!("access.{list}"))
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|v| v == key))
    }

    pub(super) fn binary(&self) -> Option<PathBuf> {
        let main = Path::new(self.text("main"));
        if main.is_absolute() {
            return None;
        }
        let dir = self.path.canonicalize().ok()?;
        let file = dir.join(main).canonicalize().ok()?;
        (file.starts_with(dir) && file.is_file()).then_some(file)
    }

    fn mismatch(&self) -> bool {
        self.text("version.core") != env!("CARGO_PKG_VERSION")
    }

    pub(super) fn title(&self) -> String {
        let mut title = String::new();
        for key in ["name", "desc"] {
            let value = self.text(key);
            if !value.is_empty() {
                title.push_str(&format!("  {value:?}"))
            }
        }
        if self.mismatch() {
            title.push_str(&format!(
                "  [core {:?}, current {}]",
                self.text("ver.core"),
                env!("CARGO_PKG_VERSION")
            ))
        }
        title
    }
}

pub(super) struct Modules {
    watcher: Watcher,
    changed: Arc<AtomicBool>,
    pub cards: Cards,
    issues: std::collections::BTreeSet<String>,
}

pub(super) fn init(state: &State) -> io::Result<Modules> {
    let mut watcher = Watcher::default();
    let changed = Arc::new(AtomicBool::new(true));
    let dirty = changed.clone();
    watcher.listen(state.modules(), move |event| {
        if affects_cards(&event) {
            dirty.store(true, Ordering::Release);
        }
    })?;
    Ok(Modules {
        watcher,
        changed,
        cards: Cards::new(),
        issues: Default::default(),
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

    pub(super) fn refresh(&mut self, state: &mut State) -> io::Result<bool> {
        if !self.changed.swap(false, Ordering::Acquire) {
            return Ok(false);
        }
        let mut issues = std::collections::BTreeSet::new();
        match walk(state, true, |msg| {
            issues.insert(msg);
        }) {
            Ok(cards) => {
                state.update_modules(serde_json::to_value(&cards)?)?;
                for msg in issues.difference(&self.issues) {
                    logr::log(logr::Level::Warn, "mods", "module.invalid", msg, None);
                    let _ = ntfy::post("mods", msg, false);
                }
                self.issues = issues;
                logr::log(
                    logr::Level::Trace,
                    "mods",
                    "modules.scan",
                    "Scanned module directories",
                    Some(serde_json::json!({"count":cards.len()})),
                );
                let changed = self.cards != cards;
                self.cards = cards;
                Ok(changed)
            }
            Err(error) => {
                self.changed.store(true, Ordering::Release);
                Err(error)
            }
        }
    }
}

pub fn modules(args: &[&str]) -> io::Result<()> {
    if args == ["--scan"] && Instance::current()?.is_some() {
        return super::reload();
    }
    let _lock = State::lock()?;
    let mut state = State::load()?;
    let cfg = conf::resolve(&mut state)?;
    if args == ["--scan"] {
        if Instance::current()?.is_some() {
            return super::reload();
        }
        state.prepare()?;
        let cards = discover(&state, true)?;
        let (_watch, mut profile) = conf::init(&mut state, cfg)?;
        profile.refresh()?;
        profile.defaults(&cards, true)?;
        state.update_modules(serde_json::to_value(&cards)?)?;
        state.flush(true)?;
        println!("{} modules", cards.len());
        return Ok(());
    }
    let cards = discover(&state, false)?;
    match args {
        [] | ["--enabled"] => {
            for (id, card) in cards {
                let on = cfg.enabled(&id);
                if on || args.is_empty() {
                    let flag = if on { "enabled" } else { "disabled" };
                    println!("{id}  {flag}{}", card.title());
                }
            }
        }
        [id, "--card", keys @ ..] if keys.len() <= 1 => {
            let card = cards
                .get(*id)
                .ok_or_else(|| io::Error::other(format!("unknown module: {id}")))?;
            let key = keys.first().copied().unwrap_or("");
            let value = card
                .get(key)
                .ok_or_else(|| io::Error::other(format!("unknown field: {key}")))?;
            println!("{}", serde_json::to_string_pretty(value)?);
        }
        [id, action @ ("--enable" | "--disable")] => {
            if !cards.contains_key(*id) {
                return Err(io::Error::other(format!("unknown module: {id}")));
            }
            state.prepare()?;
            let (_watch, mut profile) = conf::init(&mut state, cfg)?;
            profile.toggle(id, *action == "--enable")?;
        }
        _ => return Err(io::Error::other(USAGE)),
    }
    Ok(())
}

pub(super) fn discover(state: &State, rename: bool) -> io::Result<Cards> {
    walk(state, rename, |msg| eprintln!("meow-de: {msg}"))
}

fn walk(state: &State, rename: bool, mut warn: impl FnMut(String)) -> io::Result<Cards> {
    let mut cards = Cards::new();
    for root in state.modules() {
        if !rename && !root.try_exists()? {
            continue;
        }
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
                        if let Err(error) =
                            register(&dir, &file, &mut cards, rename && !state.system(root))
                        {
                            warn(format!("{file:?}: {error}"));
                        }
                    }
                    Ok(_) => (),
                }
            }
        }
    }
    Ok(cards)
}

fn register(dir: &Path, file: &Path, cards: &mut Cards, rename: bool) -> io::Result<()> {
    let mut card = Card::parse(serde_json::from_slice(&fs::read(file)?)?, dir.to_owned())?;
    let id = card.text("id").to_owned();
    if let Some(old) = cards.get(&id) {
        return Err(io::Error::other(format!(
            "duplicate {id}, using {:?}",
            old.path
        )));
    }
    let path = dir.with_file_name(&id);
    if path != dir && rename {
        rename_new(dir, &path)?;
        card.path = path;
    } else if path != dir && path.try_exists()? {
        return Err(io::Error::other(format!("occupied path: {path:?}")));
    }
    cards.insert(id, card);
    Ok(())
}
