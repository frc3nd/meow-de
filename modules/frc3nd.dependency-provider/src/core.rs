use crate::distribution::Distribution;
use std::io::{self, BufRead, IsTerminal};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

// Пока ядра нет, его первое сообщение можно передать через pipe.
pub fn distribution() -> Option<Distribution> {
    if io::stdin().is_terminal() {
        return None;
    }

    // Если канал открыт, но ядро молчит, не ждём бесконечно.
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let input = io::stdin().lock();
        let _ = sender.send(read_message(input));
    });

    receiver.recv_timeout(Duration::from_secs(1)).ok().flatten()
}

fn read_message(input: impl BufRead) -> Option<Distribution> {
    let mut line = String::new();
    input.take(4096).read_line(&mut line).ok()?;
    let system: Distribution = serde_json::from_str(&line).ok()?;
    system.is_valid().then_some(system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_first_message() {
        let input = b"{\"distribution\":\"fedora\"}\n{}\n";
        assert_eq!(read_message(&input[..]).unwrap().distribution, "fedora");
    }

    #[test]
    fn falls_back_on_invalid_input() {
        for line in [
            "",
            "broken",
            "{}",
            r#"{"distribution":""}"#,
            r#"{"distribution":"../arch"}"#,
        ] {
            assert!(read_message(line.as_bytes()).is_none());
        }
    }
}
