use super::{
    conf,
    stat::{self, State},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{self, BufRead, BufReader, IsTerminal, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "core.jsonl";

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    fn label(self) -> (&'static str, u8) {
        match self {
            Self::Trace => ("trace", 90),
            Self::Debug => ("debug", 36),
            Self::Info => ("info", 32),
            Self::Warn => ("warn", 33),
            Self::Error => ("error", 31),
            Self::Fatal => ("fatal", 91),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    timestamp: String,
    level: Level,
    source: String,
    event: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    // SAFETY: gmtime_r writes to a caller-owned tm; no shared time buffer.
    let utc = unsafe {
        let mut tm = std::mem::zeroed();
        libc::gmtime_r(&secs, &mut tm);
        tm
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        utc.tm_year + 1900,
        utc.tm_mon + 1,
        utc.tm_mday,
        utc.tm_hour,
        utc.tm_min,
        utc.tm_sec,
        now.subsec_millis()
    )
}

#[derive(Default)]
struct Output {
    source: Option<String>,
    levels: Vec<Level>,
    exclude: Vec<Level>,
    raw: bool,
    color: bool,
    date: bool,
    follow: bool,
    last: Option<usize>,
}

impl Output {
    fn parse(args: &[&str], viewer: bool) -> io::Result<Self> {
        let mut out = Self {
            color: io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
            date: true,
            ..Self::default()
        };
        let mut args = args.iter().copied();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| io::Error::other(format!("{arg} needs a value")))
            };
            match arg {
                "--raw" => out.raw = true,
                "--no-color" => out.color = false,
                "--no-date" | "--no-data" => out.date = false,
                "-f" | "--follow" if viewer => out.follow = true,
                "--last" if viewer => {
                    out.last = Some(
                        value()?
                            .parse()
                            .map_err(|_| io::Error::other("expected --last N"))?,
                    )
                }
                "--level" | "--exclude" => {
                    let list = if arg == "--level" {
                        &mut out.levels
                    } else {
                        &mut out.exclude
                    };
                    for name in value()?.split(',') {
                        list.push(serde_json::from_value(Value::from(name)).map_err(|_| {
                            io::Error::other(format!("unknown log level: {name:?}"))
                        })?);
                    }
                }
                source if viewer && !source.starts_with('-') && out.source.is_none() => {
                    out.source = Some(source.to_owned())
                }
                _ => return Err(io::Error::other(format!("invalid log argument: {arg}"))),
            }
        }
        Ok(out)
    }

    fn accepts(&self, entry: &Entry) -> bool {
        self.source.as_ref().is_none_or(|s| s == &entry.source)
            && (self.levels.is_empty() || self.levels.contains(&entry.level))
            && !self.exclude.contains(&entry.level)
    }

    fn print(&self, entry: &Entry) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        if self.raw {
            return writeln!(stdout, "{}", serde_json::to_string(entry)?);
        }
        let mut stamp = entry.timestamp.as_str();
        if !self.date
            && let Some((_, time)) = stamp.split_once('T')
        {
            stamp = time;
        }
        let (name, color) = entry.level.label();
        let label = if self.color {
            format!("\x1b[{color}m{name:<5}\x1b[0m")
        } else {
            format!("{name:<5}")
        };
        let data = match entry.data.as_ref() {
            Some(data)
                if entry.source == "core"
                    && matches!(entry.event.as_str(), "core.start" | "core.stop")
                    && data["pid"].is_u64() =>
            {
                format!(" | PID {}", data["pid"])
            }
            Some(data) => format!(" {data}"),
            None => String::new(),
        };
        let clean = |s: &str| s.replace(char::is_control, " ");
        writeln!(
            stdout,
            "{} {label} [{}] {}: {}{data}",
            clean(stamp),
            clean(&entry.source),
            clean(&entry.event),
            clean(&entry.message)
        )
    }
}

struct Logger {
    roots: Vec<PathBuf>,
    output: Option<Output>,
    failure: Option<String>,
}

static LOGGER: Mutex<Logger> = Mutex::new(Logger {
    roots: Vec::new(),
    output: None,
    failure: None,
});

pub(super) fn follow(args: &[&str]) -> io::Result<()> {
    let output = Output::parse(args, false)?;
    LOGGER.lock().unwrap().output = Some(output);
    Ok(())
}

pub(super) fn init(state: &State) {
    let mut logger = LOGGER.lock().unwrap();
    logger.roots = state.logs().iter().map(|dir| dir.join(FILE)).collect();
}

// An invalid state or profile can prevent normal log directory preparation.
pub(super) fn startup_failure() {
    let Ok(dir) = stat::default_logs() else {
        return;
    };
    let mut logger = LOGGER.lock().unwrap();
    if logger.roots.is_empty()
        || logger
            .roots
            .iter()
            .all(|p| !p.parent().is_some_and(Path::is_dir))
    {
        logger.roots = vec![dir.join(FILE)];
    }
    if logger.roots.contains(&dir.join(FILE)) {
        let _ = std::fs::create_dir_all(dir);
    }
}

fn append(path: &Path, line: &[u8]) -> io::Result<()> {
    let mut file = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::other("expected a regular log file"));
    }
    file.write_all(line)
}

pub(super) fn log(level: Level, source: &str, event: &str, message: &str, data: Option<Value>) {
    let mut logger = LOGGER.lock().unwrap();
    if logger.roots.is_empty() && logger.output.is_none() {
        return;
    }
    let entry = Entry {
        timestamp: timestamp(),
        level,
        source: source.into(),
        event: event.into(),
        message: message.into(),
        data,
    };
    let mut line = serde_json::to_vec(&entry).unwrap();
    line.push(b'\n');
    let mut failure = None;
    // Open for each event so rotation and a replaced directory take effect immediately.
    for path in &logger.roots {
        match append(path, &line) {
            Ok(()) => break,
            Err(error) => {
                failure.get_or_insert_with(|| format!("{}: {error}", path.display()));
            }
        }
    }
    if failure != logger.failure {
        if let Some(message) = &failure {
            eprintln!("meow-de: cannot append log: {message}");
        }
        logger.failure = failure;
    }
    if let Some(output) = &logger.output {
        if output.accepts(&entry) {
            if output.print(&entry).is_err() {
                logger.output = None;
            }
        } else if source == "core" && event == "core.start" {
            eprintln!("meow-de PID {}", std::process::id());
        }
    }
}

#[derive(Default)]
struct Cursor {
    identity: (u64, u64),
    position: u64,
}

impl Cursor {
    fn read(
        &mut self,
        path: &Path,
        mut emit: impl FnMut(Entry) -> io::Result<()>,
    ) -> io::Result<()> {
        let file = match File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other("expected a regular log file"));
        }
        let identity = (meta.dev(), meta.ino());
        if identity != self.identity || meta.len() < self.position {
            self.identity = identity;
            self.position = 0;
        }
        let mut input = BufReader::new(file);
        input.seek(SeekFrom::Start(self.position))?;
        let mut line = Vec::new();
        while self.position < meta.len() {
            line.clear();
            input.read_until(b'\n', &mut line)?;
            // A writer may still be appending the final record.
            if !line.ends_with(b"\n") {
                break;
            }
            self.position += line.len() as u64;
            match serde_json::from_slice(&line) {
                Ok(entry) => emit(entry)?,
                Err(error) => eprintln!("meow-de: {}: invalid log record: {error}", path.display()),
            }
        }
        Ok(())
    }
}

pub fn show_logs(args: &[&str]) -> io::Result<()> {
    let output = Output::parse(args, true)?;
    match view(output) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn view(output: Output) -> io::Result<()> {
    let mut cursors = BTreeMap::<PathBuf, Cursor>::new();
    let mut last = output.last;
    let mut previous = Vec::new();
    loop {
        // A broken profile must not prevent inspection of the failure that it caused.
        match conf::working_state() {
            Ok(state) => previous = state.logs().to_vec(),
            Err(error) if previous.is_empty() => {
                eprintln!("meow-de: {error}; using base log directories");
                previous = match State::load() {
                    Ok(state) => state.logs().to_vec(),
                    Err(_) => vec![stat::default_logs()?],
                };
            }
            Err(_) => (),
        }
        let mut records = Vec::new();
        for dir in &previous {
            let path = dir.join(FILE);
            let mut tail = VecDeque::new();
            cursors
                .entry(path.clone())
                .or_default()
                .read(&path, |entry| {
                    if output.accepts(&entry) {
                        if previous.len() == 1 && last.is_none() {
                            return output.print(&entry);
                        }
                        tail.push_back(entry);
                        if last.is_some_and(|n| tail.len() > n) {
                            tail.pop_front();
                        }
                    }
                    Ok(())
                })?;
            records.extend(tail);
        }
        records.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        let skip = records
            .len()
            .saturating_sub(last.take().unwrap_or(usize::MAX));
        for entry in &records[skip..] {
            output.print(entry)?;
        }
        if !output.follow {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
