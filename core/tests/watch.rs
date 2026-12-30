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
        .stdout(std::process::Stdio::null())
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .spawn()
        .unwrap();
    TestCore { home, child }
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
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

fn jsonl(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn foreground_logs_are_filtered_but_disk_retains_the_full_session() {
    let home = std::env::temp_dir().join(format!("meow-raw-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .args([
            "core",
            "--start",
            "-f",
            "--level",
            "info,debug",
            "--exclude",
            "debug",
            "--raw",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut core = TestCore { home, child };
    let home = &core.home;
    let log = home.join(".local/state/meow-de/logs/core.jsonl");
    wait_for(|| fs::read_to_string(&log).is_ok_and(|s| s.contains("modules.scan")));
    assert!(core.child.try_wait().unwrap().is_none());
    let pid = core.child.id();
    assert!(command(home, &["core", "--stop"]).status.success());
    assert!(core.child.wait().unwrap().success());
    let mut output = String::new();
    std::io::Read::read_to_string(&mut core.child.stdout.take().unwrap(), &mut output).unwrap();
    let live = jsonl(output.as_bytes());
    assert_eq!(live.len(), 2);
    assert_eq!(live[0]["event"], "core.start");
    assert_eq!(live[0]["data"]["pid"], pid);
    assert_eq!(live[1]["event"], "core.stop");
    let entries = jsonl(&fs::read(&log).unwrap());
    assert_eq!(entries[0], live[0]);
    assert_eq!(entries.last(), live.last());
    assert!(entries.iter().all(|e| {
        let t = e["timestamp"].as_str().unwrap();
        t.len() == 24 && t.ends_with('Z') && t.contains('T') && e["message"].is_string()
    }));
    assert_eq!(
        entries
            .iter()
            .filter(|e| e["event"] == "config.load")
            .count(),
        1
    );
    assert!(
        entries
            .iter()
            .any(|e| e["level"] == "trace" && e["source"] == "mods")
    );
    let tail = command(home, &["core", "--logs", "core", "--last", "1", "--raw"]);
    assert_eq!(jsonl(&tail.stdout), vec![live[1].clone()]);
    let plain = command(
        home,
        &[
            "core",
            "--logs",
            "--no-color",
            "--no-date",
            "--level",
            "info",
        ],
    );
    let text = String::from_utf8(plain.stdout).unwrap();
    assert!(text.contains(&format!("PID {pid}")));
    assert!(
        !text.contains('\x1b') && !text.contains(&live[0]["timestamp"].as_str().unwrap()[..10])
    );
}

#[test]
fn logs_support_exactly_six_levels_and_ignore_bad_lines() {
    let home = std::env::temp_dir().join(format!("meow-levels-{}", std::process::id()));
    let dir = home.join(".local/state/meow-de/logs");
    fs::create_dir_all(&dir).unwrap();
    let levels = "trace,debug,info,warn,error,fatal";
    let mut records = String::from("invalid record\n");
    for level in levels.split(',') {
        records.push_str(&json!({"timestamp":"2026-12-29T08:34:00.001Z","level":level,"source":"demo.bar","event":"test","message":"example"}).to_string());
        records.push('\n');
    }
    fs::write(dir.join("core.jsonl"), records).unwrap();
    let result = command(
        &home,
        &["core", "--logs", "demo.bar", "--level", levels, "--raw"],
    );
    assert!(result.status.success());
    assert_eq!(jsonl(&result.stdout).len(), 6);
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid log record"));
    for args in [
        vec!["core", "--logs", "--level", "notice"],
        vec!["core", "--logs", "--exclude", "warn,"],
        vec!["core", "--logs", "--last", "-1"],
        vec!["core", "--logs", "--level"],
    ] {
        assert!(!command(&home, &args).status.success());
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn malformed_state_still_allows_fatal_log_inspection() {
    let home = std::env::temp_dir().join(format!("meow-fatal-{}", std::process::id()));
    let dir = home.join(".local/state/meow-de");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("state.json"), "{").unwrap();
    let start = command(&home, &["core", "--start", "-f", "--raw"]);
    assert!(!start.status.success());
    let logs = command(&home, &["core", "--logs", "--raw", "--level", "fatal"]);
    assert!(logs.status.success());
    assert_eq!(jsonl(&logs.stdout)[0]["event"], "core.fatal");
    assert_eq!(logs.stdout, start.stdout);
    assert_eq!(fs::read(dir.join("state.json")).unwrap(), b"{");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn changing_primary_log_directory_redirects_new_events() {
    let core = launch("log-path", |home| {
        fs::create_dir(home.join("custom")).unwrap()
    });
    let home = &core.home;
    let old = home.join(".local/state/meow-de/logs/core.jsonl");
    let new = home.join("custom/core.jsonl");
    wait_for(|| old.exists());
    assert!(
        command(home, &["core", "--state", "set", "logs:~/custom"])
            .status
            .success()
    );
    wait_for(|| fs::read_to_string(&new).is_ok_and(|s| s.contains("logs.change")));
    assert!(command(home, &["core", "--reload"]).status.success());
    wait_for(|| fs::read_to_string(&new).is_ok_and(|s| s.contains("core.reload")));
    let records = command(home, &["core", "--logs", "core", "--raw"]);
    let events = jsonl(&records.stdout);
    assert_eq!(events[0]["event"], "core.start");
    assert_eq!(events.last().unwrap()["event"], "core.reload");
    assert!(!fs::read_to_string(old).unwrap().contains("core.reload"));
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
            r#"{"id":"scope.service","ver":{"core":"0.0.1","modl":"1"},"main":"./main"}"#,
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
        !core.home.join("extra-logs").exists()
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
    fs::write(
        dir.join("module.json"),
        r#"{"id":"retired","ver":{"core":"0.0.1","modl":"1"},"main":"./main"}"#,
    )
    .unwrap();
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
            r#"{"id":"bar","ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"profile":{"height":30}}}"#,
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
            r#"{"id":"clock","ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"profile":{"seconds":true}}}"#,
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
    fs::create_dir(home.join("other")).unwrap();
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
    assert!(!core.home.join("custom").exists());
    assert!(core.home.join(".local/share/meow-de/modules").is_dir());
    assert!(!core.home.join(".config/meow-de/profiles/default").exists());
}

#[test]
fn bus() {
    use dbus::blocking::LocalConnection;
    if std::env::var_os("MEOW_TEST_BUS").is_none() {
        let home = std::env::temp_dir().join(format!("meow-bus-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let dir = home.join(".local/share/meow-de/modules/demo");
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("main");
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let status = Command::new("dbus-run-session")
            .arg("--")
            .arg(exe)
            .args(["--exact", "bus", "--nocapture"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &home)
            .env("MEOW_TEST_BUS", &home)
            .status();
        if home.exists() {
            fs::remove_dir_all(home).unwrap();
        }
        if matches!(&status,Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return;
        }
        assert!(status.unwrap().success());
        return;
    }
    let home = PathBuf::from(std::env::var_os("MEOW_TEST_BUS").unwrap());
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    assert_eq!(dir, home.join(".local/share/meow-de/modules/demo"));
    let mut card = json!({"id":"demo","main":"./main","ver":{"core":"0.0.1","modl":"1"},"accs":{"perm":["log","reload"],"subs":["theme.changed","modules.changed"]}});
    fs::write(dir.join("module.json"), card.to_string()).unwrap();
    let profile = home.join(".config/meow-de/profiles/default");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("core.json"),
        r#"{"debounce":60000,"modules":{"demo":{"enable":true,"permissions":["log"]}}}"#,
    )
    .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .args(["core", "--start", "-f"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut core = TestCore { home, child };
    let conn = LocalConnection::new_session().unwrap();
    let proxy = conn.with_proxy("meow-de.core", "/core", Duration::from_secs(2));
    let api = "meow.core";
    wait_for(|| {
        proxy
            .method_call::<(u32, String), _, _, _>(api, "status", ())
            .is_ok_and(|(pid, _)| pid == core.child.id())
    });
    let (ids,): (Vec<String>,) = proxy.method_call(api, "modules", ()).unwrap();
    assert_eq!(ids, ["demo"]);
    let (xml,): (String,) = proxy
        .method_call("org.freedesktop.DBus.Introspectable", "Introspect", ())
        .unwrap();
    assert!(xml.contains(r#"<method name="modules"><arg type="as" name="ids" direction="out"/>"#));
    assert!(xml.contains(r#"<signal name="event">"#));
    assert!(xml.contains(
        r#"name="meow.core.Events" value="modules.changed,profile.changed,theme.changed""#
    ));
    assert!(xml.contains(r#"<annotation name="meow.core.Permission" value="reload"/>"#));
    for err in [
        proxy
            .method_call::<(), _, _, _>(api, "modules", ("extra",))
            .unwrap_err(),
        proxy
            .method_call::<(), _, _, _>(api, "card", (1u32,))
            .unwrap_err(),
        proxy
            .method_call::<(), _, _, _>(api, "card", ())
            .unwrap_err(),
    ] {
        assert_eq!(err.name(), Some("org.freedesktop.DBus.Error.InvalidArgs"));
    }
    let (data,): (String,) = proxy.method_call(api, "card", ("demo",)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&data).unwrap(), card);
    let log = ("info", "demo.test", "hello");
    let call = |name, args| proxy.method_call::<(), _, _, _>(api, name, args);
    assert!(call("log", log).is_err());
    assert!(
        proxy
            .method_call::<(), _, _, _>(api, "register", ("other",))
            .is_err()
    );
    proxy
        .method_call::<(), _, _, _>(api, "register", ("demo",))
        .unwrap();
    call("log", log).unwrap();
    assert!(proxy.method_call::<(), _, _, _>(api, "reload", ()).is_err());
    let other = LocalConnection::new_session().unwrap();
    assert!(
        other
            .with_proxy("meow-de.core", "/core", Duration::from_secs(2))
            .method_call::<(), _, _, _>(api, "log", log)
            .is_err()
    );
    let file = core.home.join(".local/state/meow-de/logs/core.jsonl");
    assert!(
        jsonl(&fs::read(file).unwrap())
            .iter()
            .any(|e| e["source"] == "demo" && e["event"] == "demo.test")
    );
    conn.add_match_no_cb("type='signal',interface='meow.core',member='ModulesChanged'")
        .unwrap();
    other
        .add_match_no_cb("type='signal',interface='meow.core',member='event'")
        .unwrap();
    let event = |name: &str, data: Value| {
        let msg = conn
            .channel()
            .blocking_pop_message(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(msg.member().as_deref(), Some("event"));
        assert_eq!(msg.destination().unwrap(), conn.unique_name());
        let (key, raw) = msg.read2::<&str, &str>().unwrap();
        assert_eq!(key, name);
        assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), data);
    };
    let changed = || {
        wait_for(|| {
            conn.channel()
                .blocking_pop_message(Duration::from_millis(100))
                .unwrap()
                .is_some_and(|m| m.member().as_deref() == Some("ModulesChanged"))
        })
    };
    fs::write(
        profile.join("core.json"),
        r#"{"debounce":60000,"theme":"blue","modules":{"demo":{"enable":true,"permissions":["log","reload"],"subscriptions":["theme.changed","modules.changed"]}}}"#,
    )
    .unwrap();
    assert!(command(&core.home, &["core", "--reload"]).status.success());
    changed();
    event("theme.changed", json!({"old":"default","new":"blue"}));
    card["desc"] = json!("new");
    card["accs"]["subs"] = json!(["modules.changed", "profile.changed", "theme.changed"]);
    fs::write(dir.join("module.json"), card.to_string()).unwrap();
    proxy.method_call::<(), _, _, _>(api, "reload", ()).unwrap();
    changed();
    event("modules.changed", json!({"ids":["demo"]}));
    let profile = profile.with_file_name("work");
    fs::create_dir(&profile).unwrap();
    fs::write(profile.join("core.json"),r#"{"debounce":60000,"theme":"blue","modules":{"demo":{"enable":true,"permissions":["log","reload"],"subscriptions":["profile.changed"]}}}"#).unwrap();
    assert!(
        command(&core.home, &["--profile", "select", "work"])
            .status
            .success()
    );
    proxy.method_call::<(), _, _, _>(api, "reload", ()).unwrap();
    changed();
    event("profile.changed", json!({"old":"default","new":"work"}));
    fs::write(profile.join("core.json"),r#"{"debounce":60000,"theme":"red","modules":{"demo":{"enable":true,"permissions":["log","reload"]}}}"#).unwrap();
    proxy.method_call::<(), _, _, _>(api, "reload", ()).unwrap();
    changed();
    for client in [&conn, &other] {
        while let Some(msg) = client
            .channel()
            .blocking_pop_message(Duration::from_millis(40))
            .unwrap()
        {
            assert_ne!(msg.member().as_deref(), Some("event"));
        }
    }
    fs::write(
        profile.join("core.json"),
        r#"{"modules":{"demo":{"enable":false}}}"#,
    )
    .unwrap();
    proxy.method_call::<(), _, _, _>(api, "reload", ()).unwrap();
    changed();
    assert!(call("log", log).is_err());
    assert!(command(&core.home, &["core", "--stop"]).status.success());
    assert!(core.child.wait().unwrap().success());
}

#[test]
fn button() {
    let home = std::env::temp_dir().join(format!("meow-button-{}", std::process::id()));
    let dir = home.join(".local/share/meow-de/modules/button");
    fs::create_dir_all(&dir).unwrap();
    let card = json!({"id":"button","ver":{"core":"9","module":"1"},"main":"./Button.qml",
        "name":"button","desc":"animated","accs":{"perm":[],"subscriptions":["click"]},
        "conf":{"prfl":{"desc":42},"them":{}},"host":"demo.shell","custom":{"ver":"x"}});
    fs::write(dir.join("module.json"), card.to_string()).unwrap();
    let run = |args: &[&str]| {
        let out = command(&home, &[&["core", "--modules"][..], args].concat());
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["--scan"]);
    assert!(
        home.join(".config/meow-de/themes/default/button.json")
            .is_file()
    );
    assert!(run(&["--enabled"]).is_empty());
    assert!(run(&[]).contains("animated"));
    assert_eq!(
        serde_json::from_str::<Value>(&run(&["button", "--card"])).unwrap(),
        card
    );
    for (key, val) in [
        ("version.modl", json!("1")),
        ("ver.module", json!("1")),
        ("access.subs.0", json!("click")),
        ("accs.permissions", json!([])),
        ("config.profile.desc", json!(42)),
        ("description", json!("animated")),
        ("custom.ver", json!("x")),
    ] {
        assert_eq!(
            serde_json::from_str::<Value>(&run(&["button", "--card", key])).unwrap(),
            val
        );
    }
    assert!(
        !command(
            &home,
            &["core", "--modules", "button", "--card", "custom.version"]
        )
        .status
        .success()
    );
    run(&["button", "--enable"]);
    assert!(run(&["--enabled"]).contains("button"));
    run(&["button", "--disable"]);
    assert!(run(&["--enabled"]).is_empty());
    let profile = home.join(".config/meow-de/profiles/default/button.json");
    assert_eq!(read(&profile), Some(json!({"desc":42})));
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn invalid() {
    let core = launch("invalid", |home| {
        let root = home.join(".local/share/meow-de/modules");
        for id in ["missing", "double", "broken", "empty"] {
            let dir = root.join(id);
            fs::create_dir_all(&dir).unwrap();
            let mut card = json!({"id":id,"version":{"core":"1","module":"1"},"main":""});
            match id {
                "missing" => {
                    card.as_object_mut().unwrap().remove("main");
                }
                "double" => card["ver"] = card["version"].clone(),
                "broken" => card["version"]["core"] = json!(""),
                _ => (),
            }
            fs::write(dir.join("module.json"), card.to_string()).unwrap();
        }
    });
    let dir = core.home.join(".local/state/meow-de");
    wait_for(|| read(&dir.join("state.json")).is_some_and(|s| s["empty"]["status"] == "inactive"));
    let state = read(&dir.join("state.json")).unwrap();
    for id in ["missing", "double", "broken"] {
        assert!(state.get(id).is_none())
    }
    assert!(
        fs::read_to_string(dir.join("notifications.json"))
            .unwrap()
            .contains("duplicate keys")
    );
    assert!(
        command(&core.home, &["core", "--modules", "--scan"])
            .status
            .success()
    );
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
        "id":"demo.bar", "version":{"module":"0.0.1","core":"1.0"},"main":"./main",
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
    wait_for(|| read(&state).unwrap().get("demo.bar").is_some());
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
    fs::write(
        other.join("module.json"),
        r#"{"id":"other","ver":{"core":"0.0.1","modl":"1"},"main":""}"#,
    )
    .unwrap();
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
                json!({"id":id,"ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"profile":{}}}).to_string(),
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
    wait_for(|| {
        read(&core.home.join(".local/state/meow-de/state.json"))
            .is_some_and(|s| s["valid"]["status"] == "inactive")
    });
    let state = read(&core.home.join(".local/state/meow-de/state.json")).unwrap();
    assert_eq!(state.as_object().unwrap().len(), 4);
    assert_eq!(state["clean"], false);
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
        fs::create_dir(home.join(target.split_once("~/").unwrap().1)).unwrap();
        assert!(ctl(home, "add", target).status.success());
    }
    let config = home.join("custom");
    let modules = home.join("custom modules");
    let logs = home.join("log");
    wait_for(|| config.join("themes").is_dir());
    fs::remove_dir(&modules).unwrap();
    fs::remove_dir(&logs).unwrap();
    fs::create_dir(home.join("barrier")).unwrap();
    assert!(ctl(home, "add", "configs:~/barrier").status.success());
    wait_for(|| home.join("barrier/profiles").is_dir());
    assert!(!modules.exists() && !logs.exists());
    for target in targets {
        assert!(ctl(home, "remove", target).status.success());
    }
    fs::create_dir(home.join("after")).unwrap();
    assert!(ctl(home, "add", "configs:~/after").status.success());
    wait_for(|| home.join("after/profiles").is_dir());
    fs::remove_dir_all(&config).unwrap();
    let primary = home.join(".local/share/meow-de/modules");
    fs::remove_dir(&primary).unwrap();
    wait_for(|| primary.is_dir());
    assert!(!config.exists() && !modules.exists() && !logs.exists());
}

#[test]
fn offline_edits_preserve_priority_and_reject_invalid_updates() {
    let core = launch("offline", |home| {
        fs::create_dir(home.join("a:b")).unwrap();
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
fn deleting_selected_profile_updates_state_and_notifies_once() {
    let core = launch("removed-profile", |_| {});
    let dir = core.home.join(".local/state/meow-de");
    let state = dir.join("state.json");
    let inbox = dir.join("notifications.json");
    let profiles = core.home.join(".config/meow-de/profiles");
    wait_for(|| read(&state).is_some_and(|s| s["clean"] == false));
    let work = profiles.join("work");
    fs::create_dir(&work).unwrap();
    let mut doc = read(&state).unwrap();
    doc["profile"] = json!("work");
    fs::write(&state, doc.to_string()).unwrap();
    wait_for(|| work.join("core.json").is_file());
    fs::remove_dir_all(&work).unwrap();
    wait_for(|| read(&state).is_some_and(|s| s["profile"] == "default") && inbox.is_file());
    assert!(!work.exists());
    let notices = read(&inbox).unwrap();
    let items = notices["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let text = items[0]["text"].as_str().unwrap();
    assert!(text.contains("work") && text.contains("default"));
    assert_eq!(items[0]["source"], "core");

    fs::create_dir(&work).unwrap();
    fs::remove_dir_all(profiles.join("default")).unwrap();
    wait_for(|| read(&state).unwrap()["profile"] == "work" && work.join("core.json").exists());
    wait_for(|| read(&inbox).unwrap()["items"].as_array().unwrap().len() == 2);
    fs::remove_dir_all(&work).unwrap();
    wait_for(|| {
        read(&state).unwrap()["profile"] == "default" && profiles.join("default/core.json").exists()
    });
    wait_for(|| read(&inbox).unwrap()["items"].as_array().unwrap().len() == 3);
    assert!(!work.exists());
}

#[test]
fn deleting_only_core_json_preserves_selected_profile() {
    let core = launch("removed-settings", |home| {
        let profile = home.join(".config/meow-de/profiles/work");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("core.json"), r#"{"theme":"blue"}"#).unwrap();
    });
    let dir = core.home.join(".local/state/meow-de");
    let file = core.home.join(".config/meow-de/profiles/work/core.json");
    wait_for(|| read(&dir.join("state.json")).is_some_and(|s| s["clean"] == false));
    fs::remove_file(&file).unwrap();
    wait_for(|| read(&file).is_some_and(|s| s["theme"] == "blue"));
    assert_eq!(read(&dir.join("state.json")).unwrap()["profile"], "work");
    assert!(!dir.join("notifications.json").exists());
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
    wait_for(|| state.join("logs/core.jsonl").is_file());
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
    fs::remove_dir(&secondary).unwrap();
    wait_for(|| secondary.is_dir());
    assert!(!modules.exists());
}

#[test]
fn xdg_defaults_ignore_project_cwd_and_leave_system_roots_untouched() {
    let home = std::env::temp_dir().join(format!("meow-xdg-{}", std::process::id()));
    let module = home.join("share/meow-de/modules/incoming");
    let profile = home.join("etc/meow-de/profiles/work");
    fs::create_dir_all(&module).unwrap();
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        module.join("module.json"),
        r#"{"id":"sys.demo","ver":{"core":"0.0.1","modl":"1"},"main":"./main"}"#,
    )
    .unwrap();
    fs::write(profile.join("core.json"), r#"{"theme":"blue"}"#).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_meow-de"))
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_DATA_DIRS", home.join("share"))
        .env("XDG_CONFIG_DIRS", home.join("etc"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["core", "--start", "--follow"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let core = TestCore { home, child };
    let file = core.home.join("state/meow-de/state.json");
    wait_for(|| read(&file).is_some_and(|s| s["sys.demo"]["path"] == json!(module)));
    assert!(core.home.join(".config/meow-de/themes/blue").exists());
    assert_eq!(
        read(&profile.join("core.json")).unwrap(),
        json!({"theme":"blue"})
    );
    assert!(!core.home.join("etc/meow-de/themes").exists());
}

#[test]
fn duplicate_start_identifies_paused_owner_and_stop_resumes_it() {
    let mut core = launch("paused", |_| {});
    let home = &core.home;
    let state = home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some_and(|s| s["clean"] == false));
    let pid = core.child.id();
    // SAFETY: this is our own live test child.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGSTOP) }, 0);
    wait_for(|| {
        command(home, &["core", "--status"])
            .stdout
            .starts_with(format!("paused | PID {pid} |").as_bytes())
    });
    for args in [vec!["core", "--start", "-f"], vec!["core", "--start"]] {
        let out = command(home, &args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty(), "{out:?}");
        let message = String::from_utf8(out.stderr).unwrap();
        assert_eq!(message.lines().count(), 1);
        assert!(
            message.contains(&format!("core already running (PID {pid}, paused)")),
            "{message}"
        );
    }
    let stop = command(home, &["core", "--stop"]);
    assert!(stop.status.success(), "{stop:?}");
    assert!(core.child.wait().unwrap().success());
    assert_eq!(read(&state).unwrap()["clean"], true);
}

#[test]
fn control_reloads_without_waiting_for_debounce_then_stops_cleanly() {
    let mut core = launch("control", |home| {
        let profile = home.join(".config/meow-de/profiles/work");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("core.json"), r#"{"debounce":60000}"#).unwrap();
    });
    let home = &core.home;
    let state = home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&state).is_some_and(|s| s["clean"] == false));
    let status = command(home, &["core", "--status"]);
    assert!(status.status.success(), "{status:?}");
    assert!(
        String::from_utf8_lossy(&status.stdout)
            .contains(&format!("running | PID {}", core.child.id()))
    );
    fs::write(
        home.join(".config/meow-de/profiles/work/core.json"),
        r#"{"theme":"blue","debounce":60000}"#,
    )
    .unwrap();
    let reload = command(home, &["core", "--reload"]);
    assert!(reload.status.success(), "{reload:?}");
    wait_for(|| home.join(".config/meow-de/themes/blue").exists());
    assert_eq!(command(home, &["core", "--status"]).stdout, status.stdout);
    let stop = command(home, &["core", "--stop"]);
    assert!(stop.status.success(), "{stop:?}");
    assert!(core.child.wait().unwrap().success());
    assert_eq!(read(&state).unwrap()["clean"], true);
    assert!(
        command(home, &["core", "--status"])
            .stdout
            .starts_with(b"stopped")
    );
    assert!(!command(home, &["core", "--reload"]).status.success());
    assert!(
        !command(home, &["core", "--stop", "--force"])
            .status
            .success()
    );
}

#[test]
fn controls_reject_a_different_state_and_a_tampered_lock() {
    let mut core = launch("wrong-owner", |_| {});
    let home = &core.home;
    let dir = home.join(".local/state/meow-de");
    wait_for(|| read(&dir.join("state.json")).is_some_and(|s| s["clean"] == false));
    let out = command(
        home,
        &[
            "core",
            "--stop",
            "-f",
            "--state-file",
            ".local/state/meow-de/other.json",
        ],
    );
    assert!(!out.status.success());
    let lock = dir.join("core.lock");
    let mut owner = read(&lock).unwrap();
    owner["fd"] = json!(-1);
    fs::write(lock, owner.to_string()).unwrap();
    assert!(!command(home, &["core", "--stop", "-f"]).status.success());
    assert!(core.child.try_wait().unwrap().is_none());
}

#[test]
fn custom_file_survives_daemon_launch_and_tracks_shutdown() {
    let home = std::env::temp_dir().join(format!("meow-file-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let file = home.join("my/session.json");
    let args = ["core", "--start", "--state-file", "./my/session.json"];
    let start = || {
        let out = command(&home, &args);
        assert!(out.status.success(), "{:?}", out);
        let pid = String::from_utf8(out.stdout)
            .unwrap()
            .split_whitespace()
            .last()
            .unwrap()
            .parse::<i32>()
            .unwrap();
        (pid, String::from_utf8(out.stderr).unwrap())
    };
    let (pid, warnings) = start();
    assert!(warnings.contains("unavailable"));
    assert_eq!(read(&file).unwrap()["clean"], false);
    assert!(!home.join(".local/state/meow-de/state.json").exists());
    assert!(!command(&home, &args).status.success());
    let ctl = |action: &str| {
        command(
            &home,
            &["core", action, "--state-file", "./my/session.json"],
        )
    };
    let restarted = ctl("--restart");
    assert!(restarted.status.success(), "{restarted:?}");
    let status = ctl("--status");
    assert!(status.status.success());
    assert!(!String::from_utf8_lossy(&status.stdout).contains(&format!("PID {pid} |")));
    let forced = command(
        &home,
        &[
            "core",
            "--stop",
            "--force",
            "--state-file",
            "./my/session.json",
        ],
    );
    assert!(forced.status.success(), "{forced:?}");
    assert_eq!(read(&file).unwrap()["clean"], false);
    let lock = fs::File::open(home.join("my/core.lock")).unwrap();
    wait_for(|| lock.try_lock().is_ok());
    drop(lock);
    let (pid, warnings) = start();
    assert!(warnings.contains("did not shut down cleanly"));
    // SAFETY: terminate only the new instance launched by this test.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    wait_for(|| read(&file).unwrap()["clean"] == true);
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn profile_chain_inherits_settings_detects_cycles_and_tracks_missing_roots() {
    let core = launch("chain", |home| {
        for root in ["a", "b", "c"] {
            fs::create_dir_all(home.join(root).join("profiles/work")).unwrap();
        }
        for root in ["first", "second", "third"] {
            fs::create_dir_all(home.join(root).join("demo")).unwrap();
            fs::write(
                home.join(root).join("demo/module.json"),
                r#"{"id":"demo","ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"theme":{}}}"#,
            )
            .unwrap();
        }
        fs::write(home.join("a/profiles/work/core.json"),r#"{"theme":"blue","modules":{"demo":{"enable":true}},"paths":{"configs":["~/b"],"modules":["~/first","~/second"]}}"#).unwrap();
        fs::write(
            home.join("b/profiles/work/core.json"),
            r#"{"debounce":25,"paths":{"configs":["~/c"],"modules":["~/third"]}}"#,
        )
        .unwrap();
        fs::write(
            home.join("c/profiles/work/core.json"),
            r#"{"paths":{"configs":["~/a"],"modules":["~/disk"]}}"#,
        )
        .unwrap();
        let dir = home.join(".local/state/meow-de");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("state.json"),
            r#"{"profile":"work","paths":{"configs":["~/a"]}}"#,
        )
        .unwrap();
    });
    let h = &core.home;
    let state = h.join(".local/state/meow-de/state.json");
    wait_for(|| h.join("c/themes/blue/demo.json").is_file());
    let paths = command(h, &["core", "--state", "-p", "modules"]);
    assert!(String::from_utf8_lossy(&paths.stderr).contains("cycle"));
    let list: Vec<PathBuf> = serde_json::from_slice(&paths.stdout).unwrap();
    assert_eq!(
        &list[..3],
        &[h.join("third"), h.join("first"), h.join("second")]
    );
    assert!(
        read(&h.join("c/profiles/work/core.json"))
            .unwrap()
            .get("modules")
            .is_none()
    );
    assert_eq!(read(&state).unwrap()["paths"]["configs"], json!(["~/a"]));
    assert!(!h.join("disk").exists());
    fs::create_dir_all(h.join("disk/demo")).unwrap();
    fs::write(
        h.join("disk/demo/module.json"),
        r#"{"id":"demo","ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"profile":{}}}"#,
    )
    .unwrap();
    wait_for(|| h.join("c/profiles/work/demo.json").exists());
    fs::write(
        h.join("a/profiles/work/core.json"),
        r#"{"theme":"red","paths":{"configs":["~/b"]}}"#,
    )
    .unwrap();
    wait_for(|| h.join("c/themes/red").exists());
}

#[test]
fn pending_scan_merges_manual_changes_and_preserves_invalid_edits() {
    let mut core = launch("merge", |_| {});
    let home = &core.home;
    let file = home.join(".local/state/meow-de/state.json");
    wait_for(|| read(&file).is_some_and(|s| s["clean"] == false));
    let mut edited = read(&file).unwrap();
    let dir = home.join(".local/share/meow-de/modules/demo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("module.json"),
        r#"{"id":"demo","ver":{"core":"0.0.1","modl":"1"},"main":"./main","config":{"profile":{}}}"#,
    )
    .unwrap();
    wait_for(|| {
        home.join(".config/meow-de/profiles/default/demo.json")
            .is_file()
    });
    fs::write(&file, b"{").unwrap();
    let inbox = home.join(".local/state/meow-de/notifications.json");
    wait_for(|| inbox.exists());
    assert_eq!(fs::read(&file).unwrap(), b"{");
    edited["custom"] = json!({"flag":true});
    edited["paths"]["logs"] = json!(["~/offline"]);
    fs::write(&file, edited.to_string()).unwrap();
    wait_for(|| read(&file).unwrap()["demo"]["status"] == "inactive");
    let saved = read(&file).unwrap();
    assert_eq!(saved["custom"], edited["custom"]);
    assert_eq!(saved["paths"], edited["paths"]);
    assert!(!home.join("offline").exists());
    assert!(
        command(home, &["core", "--state", "set", "logs:default"])
            .status
            .success()
    );
    assert_eq!(
        read(&file).unwrap()["paths"]["logs"],
        json!(["default", "~/offline"])
    );
    assert!(core.child.try_wait().unwrap().is_none());
}
