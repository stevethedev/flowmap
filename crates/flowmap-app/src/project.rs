//! A project: the folder the person opened and its use cases, read from
//! `.flowmap/use-cases.toml`. The folder is untrusted: every path in the file must name
//! something inside it, and nothing from it is executed.

use flowmap_core::Entry;
use flowmap_core::catalog::Catalog;
use flowmap_core::flow::Names;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const CONFIG: &str = ".flowmap/use-cases.toml";
/// The project's additions to the built-in catalog, if any (spec: Rule 6).
pub const CATALOG: &str = ".flowmap/catalog.toml";
/// Names given to data in the app, one table per use case (spec: Rule 2.11). Flowmap
/// writes this file; it holds only `"box=local" = "name"` pairs.
pub const NAMES: &str = ".flowmap/names.toml";
const MAX_CONFIG: u64 = 256 * 1024;
/// The `.flowmap/` file format this Flowmap reads. A file may say `version = 1` at the top;
/// a newer version is refused rather than misread (design: Config).
pub const FORMAT: i64 = 1;

/// One use case, as written in `use-cases.toml`:
///
/// ```toml
/// [export-png]
/// title = "Export as PNG"
/// source = "packages/excalidraw"
/// tsconfig = "tsconfig.json"
/// entry = "components/ImageExportDialog.tsx#ImageExportModal"
/// actor = "User"
/// event = "Click"
/// site = "components/ImageExportDialog.tsx:438"
/// ```
/// Unknown keys are refused by the flattened entry.
#[derive(Clone, Debug, Deserialize)]
pub struct UseCase {
    #[serde(default)]
    pub title: Option<String>,
    /// The analyzed folder, relative to the project.
    #[serde(default = "here")]
    pub source: String,
    /// For Tier 2, relative to the project.
    #[serde(default)]
    pub tsconfig: Option<String>,
    #[serde(flatten)]
    pub entry: Entry,
}

fn here() -> String {
    ".".into()
}

#[derive(Clone, Debug, Serialize, ts_rs::TS)]
pub struct UseCaseSummary {
    pub id: String,
    pub title: String,
    pub entry: String,
    pub actor: String,
}

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub cases: BTreeMap<String, UseCase>,
    /// The built-in catalog with the project's entries added.
    pub catalog: Catalog,
    /// Each use case's names from `names.toml`.
    pub names: BTreeMap<String, Names>,
}

#[derive(Debug)]
pub enum ProjectError {
    NoConfig,
    Io(String),
    Config(String),
    Outside(String),
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProjectError::NoConfig => write!(f, "no {CONFIG} in this folder"),
            ProjectError::Io(e) => write!(f, "{e}"),
            ProjectError::Config(e) => write!(f, "{e}"),
            ProjectError::Outside(p) => write!(f, "{CONFIG}: `{p}` is not inside the project"),
        }
    }
}

/// A config file's text: `None` when it is absent. It must be a plain file (a symlink
/// could point anywhere) of at most 256 KB.
fn read_config(path: &Path) -> Result<Option<String>, ProjectError> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Err(ProjectError::Config(format!(
            "{}: must be a plain file",
            path.display()
        )));
    }
    if meta.len() > MAX_CONFIG {
        return Err(ProjectError::Config(format!(
            "{}: larger than 256 KB",
            path.display()
        )));
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(|e| ProjectError::Io(e.to_string()))
}

/// Adds a use case table to `use-cases.toml`, creating `.flowmap/` and the file if needed.
/// The new table goes after what is there, so the person's comments and order stay; the
/// file is written through a temporary file and a rename. `.flowmap` may not be a link.
pub fn append_use_case(root: &Path, id: &str, table: &str) -> Result<(), ProjectError> {
    let root = root
        .canonicalize()
        .map_err(|e| ProjectError::Io(format!("{}: {e}", root.display())))?;
    let dir = root.join(".flowmap");
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(ProjectError::Config(
                ".flowmap: must be a plain folder".into(),
            ));
        }
        Err(_) => {
            std::fs::create_dir(&dir).map_err(|e| ProjectError::Io(format!(".flowmap: {e}")))?
        }
    }
    let path = root.join(CONFIG);
    let mut text = read_config(&path)?.unwrap_or_default();
    if !text.is_empty() {
        let existing: toml::Table =
            toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        if existing.contains_key(id) {
            return Err(ProjectError::Config(format!(
                "{CONFIG}: `{id}` is already a use case"
            )));
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    } else {
        text.push_str(&format!("version = {FORMAT}\n\n"));
    }
    text.push_str(table);
    // What is written must still read back.
    toml::from_str::<toml::Table>(&text)
        .map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
    crate::write_atomic(&path, &text).map_err(|e| ProjectError::Io(format!("{CONFIG}: {e}")))
}

/// Reads `names.toml`: an optional `version`, then a table of names per use case.
fn read_names(text: &str) -> Result<BTreeMap<String, Names>, ProjectError> {
    let bad = |e: String| ProjectError::Config(format!("{NAMES}: {e}"));
    let mut table: toml::Table = toml::from_str(text).map_err(|e| bad(e.to_string()))?;
    match table.remove("version") {
        None => {}
        Some(toml::Value::Integer(v)) if v == FORMAT => {}
        Some(v) => {
            return Err(bad(format!(
                "version {v} is not one this Flowmap reads ({FORMAT})"
            )));
        }
    }
    let mut out = BTreeMap::new();
    for (case, v) in table {
        let toml::Value::Table(t) = v else {
            return Err(bad(format!("{case} must be a table")));
        };
        out.insert(case, Names::from_table(&t).map_err(bad)?);
    }
    Ok(out)
}

/// `names.toml` as Flowmap writes it: keys quoted, use cases and names in order.
fn write_names(names: &BTreeMap<String, Names>) -> String {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    let mut out = format!(
        "# Names given to data in Flowmap. Each key is box=local: the datum that box calls that.\nversion = {FORMAT}\n"
    );
    for (case, n) in names.iter().filter(|(_, n)| !n.0.is_empty()) {
        out.push_str(&format!("\n[{}]\n", q(case)));
        for (k, v) in &n.0 {
            out.push_str(&format!("{} = {}\n", q(k), q(v)));
        }
    }
    out
}

impl Project {
    pub fn open(root: &Path) -> Result<Project, ProjectError> {
        let root = root
            .canonicalize()
            .map_err(|e| ProjectError::Io(format!("{}: {e}", root.display())))?;
        let config = root.join(CONFIG);
        let text = read_config(&config)?.ok_or(ProjectError::NoConfig)?;
        let mut table: toml::Table =
            toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        match table.remove("version") {
            None => {}
            Some(toml::Value::Integer(v)) if v == FORMAT => {}
            Some(toml::Value::Integer(v)) if v > FORMAT => {
                return Err(ProjectError::Config(format!(
                    "{CONFIG}: version {v} is newer than this Flowmap reads ({FORMAT}); update Flowmap"
                )));
            }
            Some(v) => {
                return Err(ProjectError::Config(format!(
                    "{CONFIG}: version must be {FORMAT}, not {v}"
                )));
            }
        }
        let cases: BTreeMap<String, UseCase> = toml::Value::Table(table)
            .try_into()
            .map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        let catalog = match read_config(&root.join(CATALOG))? {
            Some(t) => Catalog::builtin().with(
                Catalog::parse(&t).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?,
            ),
            None => Catalog::builtin(),
        };
        let names = match read_config(&root.join(NAMES))? {
            Some(t) => read_names(&t)?,
            None => BTreeMap::new(),
        };
        let name = root
            .file_name()
            .map_or("project".into(), |n| n.to_string_lossy().into_owned());
        let p = Project {
            root,
            name,
            cases,
            catalog,
            names,
        };
        for c in p.cases.values() {
            p.inside(&c.source)?;
            if let Some(t) = &c.tsconfig {
                p.inside(t)?;
            }
        }
        Ok(p)
    }

    /// `rel` resolved inside the project, following no way out: no absolute paths, no `..`,
    /// and no symlink that leads elsewhere.
    pub fn inside(&self, rel: &str) -> Result<PathBuf, ProjectError> {
        let outside = || ProjectError::Outside(rel.to_string());
        let path = Path::new(rel);
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(outside());
        }
        let full = self.root.join(path).canonicalize().map_err(|_| outside())?;
        if full.starts_with(&self.root) {
            Ok(full)
        } else {
            Err(outside())
        }
    }

    /// Names the datum known by `key` in `case` (`None` gives it back its code's name),
    /// drops older keys for the same datum (`others`), and saves `names.toml` through a
    /// temporary file and a rename.
    pub fn set_name(
        &mut self,
        case: &str,
        key: &str,
        others: &[String],
        name: Option<&str>,
    ) -> Result<(), ProjectError> {
        let entry = self.names.entry(case.to_string()).or_default();
        for k in others {
            entry.0.remove(k);
        }
        if let Some(n) = name {
            entry.0.insert(key.to_string(), n.to_string());
        }
        // The folder must be the project's own: `.flowmap` itself may not lead elsewhere.
        let dir = self.inside(".flowmap")?;
        crate::write_atomic(&dir.join("names.toml"), &write_names(&self.names))
            .map_err(|e| ProjectError::Io(format!("{NAMES}: {e}")))
    }

    pub fn summaries(&self) -> Vec<UseCaseSummary> {
        self.cases
            .iter()
            .map(|(id, c)| UseCaseSummary {
                id: id.clone(),
                title: c.title.clone().unwrap_or_else(|| id.clone()),
                entry: c.entry.entry.clone(),
                actor: c.entry.actor.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(config: &str) -> (PathBuf, Result<Project, ProjectError>) {
        // One folder per call: the tests run in parallel.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("flowmap-app-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(CONFIG), config).unwrap();
        let p = Project::open(&dir);
        (dir, p)
    }

    #[test]
    fn reads_use_cases_and_refuses_paths_outside() {
        let (dir, p) = project(
            "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\nevent = \"Click\"\n",
        );
        let p = p.unwrap();
        assert_eq!(p.summaries()[0].title, "save");
        assert!(p.inside("src").is_ok());
        assert!(p.inside("../etc").is_err());
        assert!(p.inside("/etc").is_err());
        let _ = std::fs::remove_dir_all(dir);

        let (dir, p) = project("[x]\nsource = \"..\"\nentry = \"a.ts#f\"\nactor = \"Host\"\n");
        assert!(matches!(p, Err(ProjectError::Outside(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_suggested_use_case_is_appended_and_read() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("flowmap-app-append-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let table = "[stage]\nsource = \"src\"\nentry = \"a.ts#S.handle\"\nactor = \"Queue\"\n";
        append_use_case(&dir, "stage", table).unwrap();
        let p = Project::open(&dir).unwrap();
        assert_eq!(p.cases["stage"].entry.actor, "Queue");
        // A second table keeps the first, and the same id twice is refused.
        let more = "[route]\nsource = \"src\"\nentry = \"r.ts#routes\"\nactor = \"Client\"\nsite = \"r.ts:/x\"\n";
        append_use_case(&dir, "route", more).unwrap();
        assert_eq!(Project::open(&dir).unwrap().cases.len(), 2);
        assert!(append_use_case(&dir, "route", more).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_are_saved_and_read_back() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(case);
        let mut p = p.unwrap();
        p.set_name("save", "app.ts#onSave=r", &[], Some("receipt"))
            .unwrap();
        p.set_name("save", "app.ts#onSave=d", &[], Some("draft"))
            .unwrap();
        // Renaming a datum again replaces its older key.
        p.set_name(
            "save",
            "app.ts#onSave=d2",
            &["app.ts#onSave=d".into()],
            Some("doc"),
        )
        .unwrap();
        let again = Project::open(&dir).unwrap();
        let n = &again.names["save"].0;
        assert_eq!(n.len(), 2);
        assert_eq!(n["app.ts#onSave=r"], "receipt");
        assert_eq!(n["app.ts#onSave=d2"], "doc");
        // A name the trace cannot hold is refused when read.
        std::fs::write(dir.join(NAMES), "[save]\n\"a#f=x\" = \"two words\"\n").unwrap();
        assert!(matches!(Project::open(&dir), Err(ProjectError::Config(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_version_key_is_read_and_a_newer_one_refused() {
        let case = "[save]\nsource = \"src\"\nentry = \"app.ts#onSave\"\nactor = \"User\"\n";
        let (dir, p) = project(&format!("version = 1\n{case}"));
        assert_eq!(p.unwrap().cases.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
        let (dir, p) = project(&format!("version = 2\n{case}"));
        assert!(matches!(p, Err(ProjectError::Config(e)) if e.contains("newer")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
