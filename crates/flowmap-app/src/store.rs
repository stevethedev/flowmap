//! Personal view state (design: Persistence): which project was open last, and per use
//! case the open boxes, camera and selection. One SQLite file in the app's data folder;
//! nothing here is shared or committed, and deleting it loses only where you were.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What the webview restores for a use case. Camera and selection are the webview's own
/// presentation state, kept as it sent them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, ts_rs::TS)]
pub struct SavedView {
    pub open: Vec<String>,
    /// `{ x, y, zoom }` as JSON, if a camera was saved.
    pub camera: Option<String>,
    /// The selection as JSON, if anything was selected.
    pub selection: Option<String>,
}

pub struct Store {
    db: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    root TEXT PRIMARY KEY,
    last_case TEXT,
    opened_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS views (
    root TEXT NOT NULL,
    use_case TEXT NOT NULL,
    open TEXT NOT NULL,
    camera TEXT,
    selection TEXT,
    PRIMARY KEY (root, use_case)
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

/// Saved JSON stays small: a view larger than this is not stored.
const MAX_JSON: usize = 256 * 1024;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Store> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Store { db })
    }

    #[cfg(test)]
    fn memory() -> Store {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        Store { db }
    }

    /// Records that `root` was opened now, keeping its last use case.
    pub fn opened(&self, root: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO projects (root, opened_at) VALUES (?1, ?2)
             ON CONFLICT(root) DO UPDATE SET opened_at = excluded.opened_at",
            params![root, now()],
        )?;
        Ok(())
    }

    /// The most recently opened project.
    pub fn last_project(&self) -> rusqlite::Result<Option<String>> {
        self.db
            .query_row(
                "SELECT root FROM projects ORDER BY opened_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
    }

    pub fn last_case(&self, root: &str) -> rusqlite::Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT last_case FROM projects WHERE root = ?1",
                [root],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn set_last_case(&self, root: &str, case: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO projects (root, last_case, opened_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(root) DO UPDATE SET last_case = excluded.last_case",
            params![root, case, now()],
        )?;
        Ok(())
    }

    /// A personal setting, such as the editor code opens in.
    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn view(&self, root: &str, case: &str) -> rusqlite::Result<Option<SavedView>> {
        self.db
            .query_row(
                "SELECT open, camera, selection FROM views WHERE root = ?1 AND use_case = ?2",
                [root, case],
                |r| {
                    let open: String = r.get(0)?;
                    Ok(SavedView {
                        open: serde_json::from_str(&open).unwrap_or_default(),
                        camera: r.get(1)?,
                        selection: r.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub fn save_view(&self, root: &str, case: &str, v: &SavedView) -> rusqlite::Result<()> {
        let open = serde_json::to_string(&v.open).unwrap_or_else(|_| "[]".into());
        let size = open.len()
            + v.camera.as_ref().map_or(0, String::len)
            + v.selection.as_ref().map_or(0, String::len);
        if size > MAX_JSON {
            return Ok(());
        }
        self.db.execute(
            "INSERT INTO views (root, use_case, open, camera, selection) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(root, use_case) DO UPDATE SET
               open = excluded.open, camera = excluded.camera, selection = excluded.selection",
            params![root, case, open, v.camera, v.selection],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_projects_and_views() {
        let s = Store::memory();
        assert_eq!(s.last_project().unwrap(), None);
        s.opened("/a").unwrap();
        s.set_last_case("/a", "export").unwrap();
        assert_eq!(s.last_project().unwrap().as_deref(), Some("/a"));
        assert_eq!(s.last_case("/a").unwrap().as_deref(), Some("export"));
        let v = SavedView {
            open: vec![".".into(), "data/".into()],
            camera: Some(r#"{"x":1,"y":2,"zoom":0.5}"#.into()),
            selection: None,
        };
        s.save_view("/a", "export", &v).unwrap();
        assert_eq!(s.view("/a", "export").unwrap(), Some(v));
        assert_eq!(s.view("/a", "other").unwrap(), None);
        // Opening again keeps the last use case.
        s.opened("/a").unwrap();
        assert_eq!(s.last_case("/a").unwrap().as_deref(), Some("export"));
    }
}
