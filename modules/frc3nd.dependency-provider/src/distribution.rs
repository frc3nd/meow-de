use serde::{Deserialize, Serialize};
use std::{fs, io};

#[derive(Debug, Deserialize, Serialize)]
pub struct Distribution {
    pub distribution: String,
    #[serde(default)]
    pub family: Vec<String>,
}

impl Distribution {
    pub fn is_valid(&self) -> bool {
        valid_id(&self.distribution) && self.family.iter().all(|id| valid_id(id))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

pub fn detect() -> io::Result<Distribution> {
    for path in ["/etc/os-release", "/usr/lib/os-release"] {
        if let Ok(text) = fs::read_to_string(path)
            && let Some(system) = parse(&text)
        {
            return Ok(system);
        }
    }

    Err(io::Error::other(
        "no valid distribution ID in /etc/os-release or /usr/lib/os-release",
    ))
}

fn parse(text: &str) -> Option<Distribution> {
    let mut distribution = String::new();
    let mut family = Vec::new();

    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']);

        match key.trim() {
            "ID" => distribution = value.to_owned(),
            "ID_LIKE" => family = value.split_whitespace().map(String::from).collect(),
            _ => {}
        }
    }

    let system = Distribution {
        distribution,
        family,
    };
    system.is_valid().then_some(system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_distribution_and_family() {
        let system = parse("ID='linuxmint'\nID_LIKE=\"ubuntu debian\"").unwrap();
        assert_eq!(system.distribution, "linuxmint");
        assert_eq!(system.family, ["ubuntu", "debian"]);
    }

    #[test]
    fn family_is_optional_but_id_is_required() {
        assert!(parse("ID=arch").unwrap().family.is_empty());
        assert!(parse("ID_LIKE=arch").is_none());
    }
}
