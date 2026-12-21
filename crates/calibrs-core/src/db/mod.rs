//! SQLite storage.

mod repo;

pub use repo::{BookQuery, NewBook};

use crate::Result;
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use std::path::Path;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/001_init.sql")),
        M::up(include_str!("migrations/002_epub_version.sql")),
        M::up(include_str!("migrations/003_library_organize.sql")),
        M::up(include_str!("migrations/004_cbz_number.sql")),
        M::up(include_str!("migrations/005_reading_position.sql")),
        M::up(include_str!("migrations/006_reading_location.sql")),
        M::up(include_str!("migrations/007_library_hidden.sql")),
    ])
}

/// A handle on the library database. Cheap to open: the GUI opens one for
/// reads and the scanner opens its own for writes (WAL mode).
pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.create_collation("natsort", natord::compare_ignore_case)?;
        migrations().to_latest(&mut conn)?;
        Ok(Db { conn })
    }
}

/// Normalized key used to group series: lowercase, alphanumeric only,
/// leading English/French articles removed.
pub fn sort_key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let stripped = ["the ", "a ", "an ", "le ", "la ", "les ", "l'"]
        .iter()
        .find_map(|a| lower.strip_prefix(a))
        .unwrap_or(&lower);
    stripped.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_valid() {
        migrations().validate().unwrap();
    }

    #[test]
    fn sort_key_normalizes() {
        assert_eq!(sort_key("The One-Piece!"), "onepiece");
        assert_eq!(sort_key("one piece"), "onepiece");
        assert_eq!(sort_key("L'Attaque des Titans"), "attaquedestitans");
    }
}
