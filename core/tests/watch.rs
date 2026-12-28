use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

struct TestCore {
    home: PathBuf,
    child: Child,
}

impl Drop for TestCore {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn launch(name: &str, setup: impl FnOnce(&Path)) -> TestCore {
    let home = std::env::temp_dir().join(format!("meow-de-{name}-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    setup(&home);
    let child = Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .spawn()
        .unwrap();
    TestCore { home, child }
}

fn wait_for(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(Instant::now() < deadline, "directory recovery timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn ctl(home: &Path, action: &str, target: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .args(["--stat", action, target])
        .output()
        .unwrap()
}

#[test]
fn discovers_renames_and_tracks_module_defaults() {
    let core = launch("cards", |_| {});
    let state = core.home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some());
    let root = core.home.join(".local/share/meow-de/modules/group");
    let download = root.join("download");
    let module = root.join("demo.bar");
    let config = core.home.join(".config/meow-de");
    let profile = config.join("profiles/default");
    let settings = profile.join("demo.bar.json");
    let theme = config.join("themes/default/demo.bar.json");
    let mut card = json!({
        "id":"demo.bar", "version":{"module":"0.0.1","core":"1.0"},
        "config":{"profile":{"height":30},"theme":{"color":"blue"}}
    });
    fs::create_dir_all(&download).unwrap();
    fs::write(download.join("module.json"), card.to_string()).unwrap();
    wait_for(|| read(&theme).is_some());
    let core_file = profile.join("core.json");
    assert_eq!(
        read(&core_file).unwrap()["modules"]["demo.bar"],
        json!({"enable":false})
    );
    assert!(!download.exists());
    assert_eq!(read(&settings), Some(json!({"height":30})));
    assert_eq!(read(&theme), Some(json!({"color":"blue"})));
    assert_eq!(
        read(&state).unwrap()["module_id"]["demo.bar"],
        json!({
            "path":module,"version":"0.0.1","status":"inactive","pid":null
        })
    );
    fs::write(&settings, r#"{"height":42}"#).unwrap();
    card["version"]["module"] = json!("0.0.2");
    card["config"]["theme"]["color"] = json!("red");
    fs::write(module.join("module.json"), card.to_string()).unwrap();
    wait_for(|| read(&state).unwrap()["module_id"]["demo.bar"]["version"] == "0.0.2");
    assert_eq!(read(&settings), Some(json!({"height":42})));
    assert_eq!(read(&theme), Some(json!({"color":"blue"})));
    fs::write(
        &core_file,
        json!({
            "theme":"dark","debounce":20,"extra":42,
            "modules":{"demo.bar":{"enable":true,"other":17}}
        })
        .to_string(),
    )
    .unwrap();
    let dark = config.join("themes/dark/demo.bar.json");
    wait_for(|| read(&dark) == Some(json!({"color":"red"})));
    fs::remove_file(&dark).unwrap();
    wait_for(|| read(&dark).is_some());
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("module.json"), r#"{"id":"other","version":"1"}"#).unwrap();
    wait_for(|| read(&core_file).unwrap()["modules"]["other"]["enable"] == false);
    let updated = read(&core_file).unwrap();
    assert_eq!(
        updated["modules"]["demo.bar"],
        json!({"enable":true,"other":17})
    );
    assert_eq!(updated["extra"], 42);
    fs::remove_dir_all(other).unwrap();
    fs::remove_dir_all(&module).unwrap();
    wait_for(|| read(&state).unwrap()["module_id"] == json!({}));
    assert!(settings.is_file() && dark.is_file());
    assert_eq!(
        read(&core_file).unwrap()["modules"]["demo.bar"]["enable"],
        true
    );
}

#[test]
fn startup_scan_skips_invalid_cards_and_never_replaces_directories() {
    let core = launch("collision", |home| {
        let root = home.join(".local/share/meow-de/modules");
        fs::create_dir_all(root.join("taken")).unwrap();
        for (dir, id) in [
            ("incoming", "taken"),
            ("escape", "../outside"),
            ("sample", "valid"),
        ] {
            fs::create_dir(root.join(dir)).unwrap();
            fs::write(
                root.join(dir).join("module.json"),
                json!({"id":id,"version":"1","config":{"profile":{}}}).to_string(),
            )
            .unwrap();
        }
    });
    let root = core.home.join(".local/share/meow-de/modules");
    let config = core.home.join(".config/meow-de");
    wait_for(|| config.join("profiles/default/valid.json").is_file());
    assert!(!config.join("themes/default/valid.json").exists());
    assert!(root.join("incoming/module.json").is_file());
    assert!(root.join("escape/module.json").is_file());
    assert!(root.join("taken").read_dir().unwrap().next().is_none());
    assert_eq!(
        read(&core.home.join(".local/state/meow-de/state.json")).unwrap()["module_id"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn changes_working_paths_without_restarting() {
    let core = launch("ctl", |_| {});
    let home = &core.home;
    let state = home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some());
    let targets = ["modules:~/custom modules", "configs:~/custom", "logs:~/log"];
    for target in targets {
        assert!(ctl(home, "add", target).status.success());
    }
    let config = home.join("custom");
    let modules = home.join("custom modules");
    let logs = home.join("log");
    wait_for(|| config.join("themes").is_dir());
    fs::remove_dir(&modules).unwrap();
    fs::remove_dir(&logs).unwrap();
    wait_for(|| modules.is_dir() && logs.is_dir());
    for target in targets {
        assert!(ctl(home, "remove", target).status.success());
    }
    assert!(ctl(home, "add", "configs:~/barrier").status.success());
    wait_for(|| home.join("barrier/profiles").is_dir());
    fs::remove_dir_all(&config).unwrap();
    fs::remove_dir(&modules).unwrap();
    fs::remove_dir(&logs).unwrap();
    let primary = home.join(".local/share/meow-de/modules");
    fs::remove_dir(&primary).unwrap();
    wait_for(|| primary.is_dir());
    assert!(!config.exists() && !modules.exists() && !logs.exists());
}

#[test]
fn offline_edits_preserve_priority_and_reject_invalid_updates() {
    let core = launch("offline", |home| {
        let file = home.join(".local/state/meow-de/state.json");
        assert!(ctl(home, "add", "modules:~/a:b").status.success());
        let same = format!("modules:{}/a:b/", home.display());
        assert!(ctl(home, "add", &same).status.success());
        assert_eq!(
            read(&file).unwrap()["paths"]["modules"],
            json!(["default", "~/a:b"])
        );
        assert!(ctl(home, "remove", "modules:default").status.success());
        for (action, target) in [
            ("remove", "modules:~/a:b"),
            ("remove", "modules:default"),
            ("add", "configs:relative"),
            ("add", "unknown:~/test"),
        ] {
            assert!(!ctl(home, action, target).status.success());
        }
        assert_eq!(read(&file).unwrap()["paths"]["modules"], json!(["~/a:b"]));
    });
    wait_for(|| {
        core.home
            .join(".config/meow-de/profiles/default/core.json")
            .is_file()
    });
    assert!(!core.home.join(".local/share/meow-de/modules").exists());
}

#[test]
fn restores_xdg_roots_and_live_profile_settings() {
    let core = launch("default", |_| {});
    let config = core.home.join(".config/meow-de");
    let data = core.home.join(".local/share/meow-de");
    let state = core.home.join(".local/state/meow-de");
    let settings = config.join("profiles/default/core.json");
    let file = state.join("state.json");
    wait_for(|| read(&file).is_some());
    assert_eq!(read(&file).unwrap()["profile"], "default");
    assert_eq!(read(&settings).unwrap()["debounce"], 100);
    let edited = json!({"theme":"blue","debounce":20,"extra":42});
    fs::write(&settings, edited.to_string()).unwrap();
    wait_for(|| config.join("themes/blue").is_dir());
    for root in [&config, &data, &state] {
        fs::remove_dir_all(root).unwrap();
    }
    wait_for(|| {
        read(&settings).as_ref() == Some(&edited)
            && read(&file).is_some()
            && config.join("themes/blue").is_dir()
            && data.join("modules").is_dir()
            && state.join("logs").is_dir()
    });
    fs::write(&settings, r#"{"theme":"after-restore"}"#).unwrap();
    wait_for(|| config.join("themes/after-restore").is_dir());
    assert_eq!(fs::read_dir(state.join("logs")).unwrap().count(), 0);
}

#[test]
fn uses_selected_profile_from_secondary_root() {
    let core = launch("custom", |home| {
        let state = home.join(".local/state/meow-de");
        fs::create_dir_all(&state).unwrap();
        fs::write(
            state.join("state.json"),
            json!({
                "profile":"work",
                "paths":{"configs":["default","~/custom"],"modules":["~/modules","default"]}
            })
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(home.join(".config/meow-de/profiles/first")).unwrap();
        let work = home.join("custom/profiles/work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("core.json"), r#"{"theme":"dark"}"#).unwrap();
    });
    let config = core.home.join(".config/meow-de");
    wait_for(|| config.join("themes/dark").is_dir());
    assert!(!config.join("profiles/default").exists());
    let modules = core.home.join("modules");
    let secondary = core.home.join(".local/share/meow-de/modules");
    fs::remove_dir(&modules).unwrap();
    fs::remove_dir(&secondary).unwrap();
    wait_for(|| modules.is_dir() && secondary.is_dir());
}
