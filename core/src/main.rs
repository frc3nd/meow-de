mod core;
mod tui;

use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

fn dispatch() -> io::Result<()> {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| io::Error::other("expected UTF-8 arguments"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut args: Vec<_> = args.iter().map(String::as_str).collect();
    if let Some(i) = args.iter().position(|arg| *arg == "--state-file") {
        core::state_file(
            args.get(i + 1)
                .ok_or_else(|| io::Error::other(core::USAGE))?,
        )?;
        args.drain(i..=i + 1);
    }
    match args.as_slice() {
        [] => tui::run(),
        ["--version" | "-v"] => {
            println!("meow-de {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["core", "--start"] | ["--start"] => core::start_background(),
        ["core", "--start", "-f" | "--follow", options @ ..] | ["--start", "-fl", options @ ..] => {
            core::follow(options)
        }
        ["core", "--logs", options @ ..] => core::show_logs(options),
        ["core", "--modules", args @ ..] => core::modules(args),
        ["core", "--start", "-t"] => core::run(core::Mode::Tui),
        ["core", "--status"] => core::status(),
        ["core", "--stop"] => core::stop(false),
        ["core", "--stop", "-f" | "--force"] => core::stop(true),
        ["core", "--restart"] => {
            core::stop(false)?;
            core::start_background()
        }
        ["core", "--reload"] => core::reload(),
        ["core", "--state"] => core::show_state(None),
        ["core", "--state", "-p"] => core::show_state(Some("")),
        ["core", "--state", "-p", category] => core::show_state(Some(category)),
        ["core", "--state", "trash", target] if io::stdin().is_terminal() => {
            eprint!("Move {target:?} and all its contents to trash? [y/N] ");
            io::stderr().flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                core::edit_paths("trash", target, true)?;
            }
            Ok(())
        }
        ["core", "--state", action, target] => core::edit_paths(action, target, false),
        ["core", "--state", "trash", target, "--confirm"] => {
            core::edit_paths("trash", target, true)
        }
        ["--start", "-f"] => core::run(core::Mode::Tui),
        ["--daemon-child"] => {
            core::run(core::Mode::Daemon).inspect_err(|error| println!("{error}"))
        }
        ["--help" | "-h"] => {
            println!("{}", core::USAGE);
            Ok(())
        }
        ["--stat", action, target] => core::edit_paths(action, target, false),
        ["--stat", "trash", target, "--confirm"] => core::edit_paths("trash", target, true),
        ["--stat", "remove", target, "--trash"] => core::edit_paths("trash", target, true),
        ["--conf", ..] => Err(io::Error::other("--conf is not implemented yet")),
        ["--ntfy", action @ ("send" | "ask"), source, text] => {
            println!("{}", core::notify(source, text, *action == "ask")?);
            Ok(())
        }
        ["--ntfy", "answer", id, reply @ ("yes" | "no")] => core::answer(
            id.parse().map_err(|_| io::Error::other(core::USAGE))?,
            *reply == "yes",
        ),
        ["--profile", action, name] => core::edit_profile(action, name, false),
        ["--profile", action @ ("create" | "copy"), name, "--select"] => {
            core::edit_profile(action, name, true)
        }
        _ => Err(io::Error::other(core::USAGE)),
    }
}

fn main() -> ExitCode {
    match dispatch() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("meow-de: {error}");
            ExitCode::FAILURE
        }
    }
}
