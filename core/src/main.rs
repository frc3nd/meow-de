mod core;
mod tui;

use std::{io, process::ExitCode};

fn dispatch() -> io::Result<()> {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| io::Error::other("expected UTF-8 arguments"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => tui::run(),
        ["--start"] => core::start_background(),
        ["--start", "-f"] => core::run(core::Mode::Tui),
        ["--start", "-fl"] => core::run(core::Mode::Logs),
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
