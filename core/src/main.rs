mod core;
mod ntfy;
mod tui;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [] => core::run(),
        [flag, action, target] if flag == "--stat" => core::edit_paths(
            action.to_str().unwrap_or_default(),
            target.to_str().unwrap_or_default(),
        ),
        _ => Err(std::io::Error::other(core::USAGE)),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("meow-de: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
