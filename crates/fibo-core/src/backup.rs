//! The dated copies of what only the user can write (spaces, todos, tabs, outcomes, names)
//! that the host leaves in `<runtime>/backups`. Their names are the one thing the window,
//! which lists them when the host cannot start, shares with the host that makes them.
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use std::{io, path::Path};

pub const DIR: &str = "backups";
const STAMP: &str = "%Y-%m-%dT%H%M%SZ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Once a day while the host runs.
    Daily,
    /// Before a host of another build first touches the database.
    Build,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Build => "build",
        }
    }
    /// How many of each are kept: several builds a day must not push the dailies out.
    pub fn kept(self) -> usize {
        match self {
            Self::Daily => 7,
            Self::Build => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub at: Timestamp,
    pub kind: Kind,
}

impl Backup {
    /// `2026-12-23T130501Z-daily.sqlite`: in UTC, so that names sort by time.
    pub fn name(&self) -> String {
        format!("{}-{}.sqlite", self.at.strftime(STAMP), self.kind.word())
    }
    /// None for anything else in the folder: a copy being written, a note.
    pub fn parse(name: &str) -> Option<Self> {
        let (at, kind) = name.strip_suffix(".sqlite")?.rsplit_once('-')?;
        let kind = [Kind::Daily, Kind::Build]
            .into_iter()
            .find(|k| k.word() == kind)?;
        let at = DateTime::strptime(STAMP, at).ok()?;
        let at = at.to_zoned(TimeZone::UTC).ok()?.timestamp();
        let backup = Self { at, kind };
        (backup.name() == name).then_some(backup)
    }
    /// When it was made, in this machine's time.
    pub fn when(&self) -> String {
        let at = self.at.to_zoned(TimeZone::system());
        at.strftime("%Y-%m-%d %H:%M").to_string()
    }
}

/// The finished copies of `root`, newest first. None were made: an empty list.
pub fn list(root: &Path) -> io::Result<Vec<Backup>> {
    let entries = match std::fs::read_dir(root.join(DIR)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut found = vec![];
    for entry in entries {
        found.extend(entry?.file_name().to_str().and_then(Backup::parse));
    }
    found.sort_by_key(|b: &Backup| (std::cmp::Reverse(b.at), b.kind == Kind::Build));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reads_back_and_nothing_else_passes_for_a_copy() {
        let at = Timestamp::from_second(1_766_494_801).unwrap();
        let backup = Backup {
            at,
            kind: Kind::Build,
        };
        assert_eq!(backup.name(), "2025-12-23T130001Z-build.sqlite");
        assert_eq!(Backup::parse(&backup.name()), Some(backup));
        for other in [
            "2025-12-23T130001Z-build.sqlite-wal",
            "2025-12-23T130001Z-build.sqlite.partial",
            "2025-12-23T130001Z-weekly.sqlite",
            "../2025-12-23T130001Z-build.sqlite",
            "build",
        ] {
            assert_eq!(Backup::parse(other), None, "{other}");
        }
    }
}
