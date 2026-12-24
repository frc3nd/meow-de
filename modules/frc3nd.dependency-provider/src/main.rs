mod core;
mod distribution;

use std::io;

fn main() -> io::Result<()> {
    let system = match core::distribution() {
        Some(system) => system,
        None => distribution::detect()?,
    };

    println!("{}", serde_json::to_string(&system)?);
    Ok(())
}
