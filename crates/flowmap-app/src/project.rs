//! A project: the folder the person opened and its use cases, read from
//! `.flowmap/use-cases.toml`. The folder is untrusted: every path in the file must name
//! something inside it, and nothing from it is executed.

use flowmap_core::Entry;
use flowmap_core::catalog::Catalog;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const CONFIG: &str = ".flowmap/use-cases.toml";
/// The project's additions to the built-in catalog, if any (spec: Rule 6).
pub const CATALOG: &str = ".flowmap/catalog.toml";
const MAX_CONFIG: u64 = 256 * 1024;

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

impl Project {
    pub fn open(root: &Path) -> Result<Project, ProjectError> {
        let root = root
            .canonicalize()
            .map_err(|e| ProjectError::Io(format!("{}: {e}", root.display())))?;
        let config = root.join(CONFIG);
        let text = read_config(&config)?.ok_or(ProjectError::NoConfig)?;
        let cases: BTreeMap<String, UseCase> =
            toml::from_str(&text).map_err(|e| ProjectError::Config(format!("{CONFIG}: {e}")))?;
        let catalog = match read_config(&root.join(CATALOG))? {
            Some(t) => Catalog::builtin().with(
                Catalog::parse(&t).map_err(|e| ProjectError::Config(format!("{CATALOG}: {e}")))?,
            ),
            None => Catalog::builtin(),
        };
        let name = root
            .file_name()
            .map_or("project".into(), |n| n.to_string_lossy().into_owned());
        let p = Project {
            root,
            name,
            cases,
            catalog,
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
        let dir = std::env::temp_dir().join(format!("flowmap-app-test-{}", std::process::id()));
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
}
