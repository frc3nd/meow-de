use super::{
    conf, mods,
    stat::{self, State},
    wtch::replace_file,
};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};

#[derive(Default, Deserialize, Serialize)]
struct Inbox {
    last_id: u64,
    items: Vec<Notice>,
}

#[derive(Deserialize, Serialize)]
struct Notice {
    id: u64,
    source: String,
    text: String,
    confirmation: bool,
    answer: Option<bool>,
    archive: Option<Archive>,
}

#[derive(Deserialize, Serialize)]
struct Archive {
    module: String,
    files: Vec<PathBuf>,
}

impl Inbox {
    fn load() -> io::Result<Self> {
        match fs::read(stat::state_dir()?.join("notifications.json")) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn save(&self) -> io::Result<()> {
        replace_file(
            &stat::state_dir()?.join("notifications.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }

    fn push(&mut self, source: &str, text: &str, confirmation: bool, archive: Option<Archive>) {
        self.last_id += 1;
        self.items.push(Notice {
            id: self.last_id,
            source: source.into(),
            text: text.into(),
            confirmation,
            answer: None,
            archive,
        });
    }
}

pub(super) fn post(source: &str, text: &str, confirmation: bool) -> io::Result<u64> {
    if source.trim().is_empty() || text.trim().is_empty() {
        return Err(io::Error::other("expected a source and notification text"));
    }
    let mut inbox = Inbox::load()?;
    inbox.push(source, text, confirmation, None);
    inbox.save()?;
    Ok(inbox.last_id)
}

pub(super) fn sync_archives(state: &State, cards: &mods::Cards) -> io::Result<()> {
    let mut archives = conf::archives(state, cards)?;
    let mut inbox = Inbox::load()?;
    let count = inbox.items.len();
    inbox.items.retain(|notice| {
        let Some(archive) = &notice.archive else {
            return true;
        };
        if archives.get(&archive.module) == Some(&archive.files) {
            archives.remove(&archive.module);
            true
        } else {
            false
        }
    });
    if archives.is_empty() && count == inbox.items.len() {
        return Ok(());
    }
    for (module, files) in archives {
        let text = format!("Archived settings for {module}. Move these files to trash?");
        inbox.push("core", &text, true, Some(Archive { module, files }));
    }
    inbox.save()
}

pub(super) fn answer(id: u64, yes: bool) -> io::Result<()> {
    let mut inbox = Inbox::load()?;
    let notice = inbox
        .items
        .iter_mut()
        .find(|notice| notice.id == id && notice.answer.is_none())
        .ok_or_else(|| io::Error::other("no pending notification with that ID"))?;
    if yes && let Some(archive) = &notice.archive {
        let state = conf::working_state()?;
        let cards = mods::discover(&state, false)?;
        let current = conf::archives(&state, &cards)?;
        if current.get(&archive.module) != Some(&archive.files) {
            return Err(io::Error::other(
                "module or settings changed; refresh the inbox",
            ));
        }
        for file in &archive.files {
            stat::trash(file)?;
        }
    }
    notice.answer = Some(yes);
    inbox.save()
}

pub(super) fn display() -> io::Result<String> {
    let mut output = String::new();
    for item in Inbox::load()?
        .items
        .into_iter()
        .filter(|item| item.answer.is_none())
    {
        let action = if item.confirmation {
            "yes/no"
        } else {
            "yes to dismiss"
        };
        output.push_str(&format!(
            "#{} [{:?}] {:?} ({action})\n",
            item.id, item.source, item.text
        ));
        if let Some(archive) = item.archive {
            for file in archive.files {
                output.push_str(&format!("  {file:?}\n"));
            }
        }
    }
    Ok(output)
}
