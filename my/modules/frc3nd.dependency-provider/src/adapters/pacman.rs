use std::io;

pub fn is_installed(_package: &str) -> io::Result<bool> {
    Err(not_implemented())
}

pub fn search(_requirement: &str) -> io::Result<Vec<String>> {
    Err(not_implemented())
}

pub fn reverse_dependencies(_package: &str) -> io::Result<Vec<String>> {
    Err(not_implemented())
}

pub fn plan_install(_packages: &[String]) -> io::Result<Vec<String>> {
    Err(not_implemented())
}

pub fn install(_packages: &[String]) -> io::Result<()> {
    Err(not_implemented())
}

fn not_implemented() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "pacman adapter is not implemented",
    )
}
