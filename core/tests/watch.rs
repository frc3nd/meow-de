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
        .args(["--start", "-fl"])
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .spawn()
        .unwrap();
    TestCore { home, child }
}

fn wait_for(mut condition: impl FnMut() -> bool) {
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
    command(home, &["--stat", action, target])
}

fn command(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn standalone_tui_and_persistent_questions_do_not_start_core() {
    let home = std::env::temp_dir().join(format!("meow-inbox-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let posted = command(&home, &["--ntfy", "ask", "demo", "Enable feature?"]);
    assert!(posted.status.success());
    let id = String::from_utf8(posted.stdout).unwrap();
    let snapshot = command(&home, &[]);
    let text = String::from_utf8(snapshot.stdout).unwrap();
    assert!(text.contains("stopped") && text.contains("Enable feature?"));
    assert!(!home.join(".local/share/meow-de/modules").exists());
    assert!(
        command(&home, &["--ntfy", "answer", id.trim(), "yes"])
            .status
            .success()
    );
    let inbox = read(&home.join(".local/state/meow-de/notifications.json")).unwrap();
    assert_eq!(inbox["items"][0]["answer"], true);
    assert!(
        !String::from_utf8(command(&home, &[]).stdout)
            .unwrap()
            .contains("Enable feature?")
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn legacy_state_migrates_and_profile_paths_are_live() {
    let core = launch("migrate", |home| {
        let state = home.join(".local/state/meow-de");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("state.json"),json!({
            "profile":"day","paths":{"configs":["default"],"modules":["default"],"logs":["default"]},
            "module_id":{"old":{"path":"/old","status":"inactive","pid":null}}
        }).to_string()).unwrap();
        let profile = home.join(".config/meow-de/profiles/day");
        fs::create_dir_all(&profile).unwrap();
        fs::write(
            profile.join("core.json"),
            r#"{"paths":{"modules":["~/extra"]}}"#,
        )
        .unwrap();
        let dir = home.join("extra/services/download");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("module.json"),
            r#"{"id":"scope.service","version":"1"}"#,
        )
        .unwrap();
    });
    let state = core.home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).unwrap()["scope.service"]["status"] == "inactive");
    let doc = read(&state).unwrap();
    assert!(doc.get("module_id").is_none() && doc.get("old").is_none());
    assert_eq!(
        doc["scope.service"]["path"],
        json!(core.home.join("extra/services/scope.service"))
    );
    assert_eq!(doc["paths"]["modules"], json!(["default"]));
    fs::write(
        core.home.join(".config/meow-de/profiles/day/core.json"),
        r#"{"paths":{"logs":["~/extra-logs"]}}"#,
    )
    .unwrap();
    wait_for(|| {
        core.home.join("extra-logs").is_dir()
            && read(&state).unwrap().get("scope.service").is_none()
    });
    assert!(!command(&core.home, &["--start", "-fl"]).status.success());
}

#[test]
fn archive_confirmation_is_cancelled_when_module_returns() {
    let core = launch("archive", |home| {
        let dir = home.join(".config/meow-de/profiles/day");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("retired.json"), r#"{"custom":true}"#).unwrap();
    });
    let inbox = core.home.join(".local/state/meow-de/notifications.json");
    wait_for(|| read(&inbox).is_some());
    let notice = &read(&inbox).unwrap()["items"][0];
    assert_eq!(notice["archive"]["module"], "retired");
    let id = notice["id"].to_string();
    let dir = core.home.join(".local/share/meow-de/modules/retired");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("module.json"), r#"{"id":"retired","version":"1"}"#).unwrap();
    assert!(
        !command(&core.home, &["--ntfy", "answer", &id, "yes"])
            .status
            .success()
    );
    wait_for(|| read(&inbox).unwrap()["items"] == json!([]));
    assert_eq!(
        read(&core.home.join(".config/meow-de/profiles/day/retired.json")).unwrap()["custom"],
        true
    );
}

#[test]
fn first_start_prefers_existing_named_profile_and_failed_copy_is_not_published() {
    let core = launch("fallback", |home| {
        let profiles = home.join(".config/meow-de/profiles");
        fs::create_dir_all(profiles.join("default")).unwrap();
        fs::create_dir_all(profiles.join("work")).unwrap();
        std::os::unix::fs::symlink(home, profiles.join("work/link")).unwrap();
    });
    let state = core.home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some());
    assert_eq!(read(&state).unwrap()["profile"], "work");
    assert!(
        !command(&core.home, &["--profile", "copy", "broken", "--select"])
            .status
            .success()
    );
    assert!(!core.home.join(".config/meow-de/profiles/broken").exists());
    assert_eq!(read(&state).unwrap()["profile"], "work");
}

#[test]
fn clean_copy_and_live_profile_switch() {
    let core = launch("profiles", |home| {
        let module = home.join(".local/share/meow-de/modules/bar");
        fs::create_dir_all(&module).unwrap();
        fs::write(
            module.join("module.json"),
            r#"{"id":"bar","version":"1","config":{"profile":{"height":30}}}"#,
        )
        .unwrap();
        let src = home.join(".config/meow-de/profiles/work");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(
            src.join("core.json"),
            r#"{"theme":"blue","modules":{"bar":{"enable":true}}}"#,
        )
        .unwrap();
        fs::write(src.join("bar.json"), r#"{"height":42}"#).unwrap();
        fs::write(src.join("nested/extra"), "kept").unwrap();
    });
    let home = &core.home;
    let config = home.join(".config/meow-de");
    let profiles = config.join("profiles");
    let state = home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some());
    assert!(
        command(home, &["--profile", "create", "clean"])
            .status
            .success()
    );
    assert_eq!(
        read(&profiles.join("clean/bar.json")),
        Some(json!({"height":30}))
    );
    assert_eq!(
        read(&profiles.join("clean/core.json")).unwrap()["modules"]["bar"]["enable"],
        false
    );
    assert!(
        command(home, &["--profile", "copy", "backup"])
            .status
            .success()
    );
    assert_eq!(read(&state).unwrap()["profile"], "work");
    assert_eq!(
        read(&profiles.join("backup/bar.json")),
        Some(json!({"height":42}))
    );
    assert_eq!(
        fs::read_to_string(profiles.join("backup/nested/extra")).unwrap(),
        "kept"
    );
    assert!(
        !command(home, &["--profile", "create", "backup"])
            .status
            .success()
    );
    assert!(
        !command(home, &["--profile", "copy", "../escape"])
            .status
            .success()
    );
    assert!(
        command(home, &["--profile", "copy", "live", "--select"])
            .status
            .success()
    );
    assert_eq!(read(&state).unwrap()["profile"], "live");
    fs::remove_file(profiles.join("live/bar.json")).unwrap();
    wait_for(|| read(&profiles.join("live/bar.json")) == Some(json!({"height":30})));
    assert!(
        command(home, &["--profile", "select", "clean"])
            .status
            .success()
    );
    wait_for(|| config.join("themes/default").is_dir());
    assert_eq!(
        read(&profiles.join("work/bar.json")),
        Some(json!({"height":42}))
    );
}

#[test]
fn offline_profile_creation_uses_cards_without_renaming() {
    let core = launch("offline-profile", |home| {
        let module = home.join(".local/share/meow-de/modules/download");
        fs::create_dir_all(&module).unwrap();
        fs::write(
            module.join("module.json"),
            r#"{"id":"clock","version":"1","config":{"profile":{"seconds":true}}}"#,
        )
        .unwrap();
        assert!(
            command(home, &["--profile", "create", "first", "--select"])
                .status
                .success()
        );
        assert!(module.is_dir());
        assert_eq!(
            read(&home.join(".config/meow-de/profiles/first/clock.json")),
            Some(json!({"seconds":true}))
        );
    });
    wait_for(|| {
        core.home
            .join(".local/share/meow-de/modules/clock")
            .is_dir()
    });
}

#[test]
fn shutdown_interrupts_long_intervals() {
    for (signal, name) in [(libc::SIGINT, "int"), (libc::SIGTERM, "term")] {
        let mut core = launch(name, |home| {
            let profile = home.join(".config/meow-de/profiles/work");
            fs::create_dir_all(&profile).unwrap();
            fs::write(profile.join("core.json"), r#"{"debounce":60000}"#).unwrap();
        });
        wait_for(|| core.home.join(".local/state/meow-de/state.json").is_file());
        // SAFETY: this is our live child process and a valid termination signal.
        assert_eq!(unsafe { libc::kill(core.child.id() as i32, signal) }, 0);
        wait_for(|| core.child.try_wait().unwrap().is_some());
        assert!(core.child.wait().unwrap().success());
    }
}

#[test]
fn trash_needs_confirmation_and_rolls_back_on_failure() {
    let core = launch("trash", |_| {});
    let home = &core.home;
    let state = home.join(".local/state/meow-de/state.json");
    wait_for(|| state.exists());
    let target = "logs:~/other";
    assert!(ctl(home, "add", target).status.success());
    let file = home.join("other/important");
    fs::write(&file, "keep").unwrap();
    let before = read(&state);
    let denial = ctl(home, "trash", target);
    assert!(
        !denial.status.success() && String::from_utf8_lossy(&denial.stderr).contains("--confirm")
    );
    let failure = Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .args(["--stat", "trash", target, "--confirm"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert_eq!(read(&state), before);
    assert_eq!(fs::read_to_string(file).unwrap(), "keep");
    assert!(
        !command(home, &["--stat", "trash", "configs:default", "--confirm"])
            .status
            .success()
    );
}

#[test]
fn repairs_missing_paths_and_creates_default_profile() {
    let core = launch("missing-paths", |home| {
        let dir = home.join(".local/state/meow-de");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("state.json"),
            r#"{"profile":"missing","extra":42}"#,
        )
        .unwrap();
    });
    let state = core.home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).unwrap()["profile"] == "default");
    let saved = read(&state).unwrap();
    assert_eq!(saved["extra"], 42);
    for kind in ["modules", "configs", "logs"] {
        assert_eq!(saved["paths"][kind], json!(["default"]));
    }
    assert!(core.home.join(".local/share/meow-de/modules").is_dir());
    assert!(core.home.join(".local/state/meow-de/logs").is_dir());
    assert!(
        core.home
            .join(".config/meow-de/profiles/default/core.json")
            .is_file()
    );
    assert!(core.home.join(".config/meow-de/themes").is_dir());
}

#[test]
fn repairs_only_empty_paths_and_falls_back_to_an_existing_profile() {
    let core = launch("empty-paths", |home| {
        let dir = home.join(".local/state/meow-de");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(home.join(".config/meow-de/profiles/work")).unwrap();
        fs::write(
            dir.join("state.json"),
            json!({
                "profile":"missing",
                "paths":{"configs":[],"modules":["~/custom"],"logs":null}
            })
            .to_string(),
        )
        .unwrap();
    });
    let state = core.home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).unwrap()["profile"] == "work");
    assert_eq!(
        read(&state).unwrap()["paths"],
        json!({
            "configs":["default"],"modules":["~/custom"],"logs":["default"]
        })
    );
    assert!(core.home.join("custom").is_dir());
    assert!(!core.home.join(".config/meow-de/profiles/default").exists());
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
        read(&state).unwrap()["demo.bar"],
        json!({
            "path":module,"status":"inactive","pid":null
        })
    );
    fs::write(&settings, r#"{"height":42}"#).unwrap();
    card["version"]["module"] = json!("0.0.2");
    card["config"]["theme"]["color"] = json!("red");
    fs::write(module.join("module.json"), card.to_string()).unwrap();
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
    assert!(read(&state).unwrap()["demo.bar"].get("version").is_none());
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
    wait_for(|| read(&state).unwrap().get("demo.bar").is_none());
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
    let state = read(&core.home.join(".local/state/meow-de/state.json")).unwrap();
    assert_eq!(state.as_object().unwrap().len(), 3);
    assert_eq!(state["valid"]["status"], "inactive");
    assert!(state.get("module_id").is_none());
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
