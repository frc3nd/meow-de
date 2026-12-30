use crate::core;
use std::io::{self, IsTerminal};

pub fn show(text: &str) {
    if io::stdout().is_terminal() {
        print!("\x1b[2J\x1b[H");
    }
    println!("{text}");
}

fn reply(line: &str) -> io::Result<()> {
    if let [answer @ ("yes" | "no"), id] = line.split_whitespace().collect::<Vec<_>>().as_slice()
        && let Ok(id) = id.parse()
    {
        core::answer(id, *answer == "yes")?;
    }
    Ok(())
}

pub fn follow() {
    if io::stdin().is_terminal() {
        std::thread::spawn(|| {
            for line in io::stdin().lines().map_while(Result::ok) {
                if let Err(error) = reply(&line) {
                    eprintln!("meow-de: {error}");
                }
            }
        });
    }
}

pub fn run() -> io::Result<()> {
    loop {
        show(&core::summary()?);
        if !io::stdin().is_terminal() {
            return Ok(());
        }
        println!("start / stop: core | Enter: refresh | yes ID / no ID: answer | q: quit");
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 || line.trim() == "q" {
            return Ok(());
        }
        let result = match line.trim() {
            "start" => core::start_background(),
            "stop" => core::stop(false),
            _ => reply(&line),
        };
        if let Err(error) = result {
            eprintln!("meow-de: {error}");
        }
    }
}
