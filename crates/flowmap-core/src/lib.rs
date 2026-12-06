//! Flowmap core: reads a TypeScript workspace without executing anything in it and
//! produces the data flow trace defined in `docs/analyzer-spec.md`.

mod flow;
pub mod trace;
mod workspace;

use serde::Deserialize;
use std::fmt;
use std::path::{Path, PathBuf};

pub use trace::{Tier, Trace};

/// A use case's entry, as written in a fixture's `entry.json` (spec: "How to use this spec").
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `file#function`, relative to the workspace's `src/`.
    pub entry: String,
    /// `Host`, `User` or `Server`.
    pub actor: String,
    /// The datum an event actor gives, e.g. `Click`.
    #[serde(default)]
    pub event: Option<String>,
    /// `file:line` of the handler, when the entry box holds several.
    #[serde(default)]
    pub site: Option<String>,
}

impl Entry {
    pub fn load(path: &Path) -> Result<Entry, AnalyzeError> {
        let text = std::fs::read_to_string(path).map_err(|e| AnalyzeError::Io(path.into(), e))?;
        serde_json::from_str(&text).map_err(|e| AnalyzeError::BadEntry(path.into(), e.to_string()))
    }
}

/// Granularity of the written trace (Rule 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Function,
    File,
    Folder,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        Some(match s {
            "fn" | "function" => Level::Function,
            "file" => Level::File,
            "folder" => Level::Folder,
            _ => return None,
        })
    }

    /// The suffix of this level's golden file: `expected.trace`, `expected.level-file.trace`.
    pub fn golden_name(self) -> &'static str {
        match self {
            Level::Function => "expected.trace",
            Level::File => "expected.level-file.trace",
            Level::Folder => "expected.level-folder.trace",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub tier: Tier,
    pub level: Level,
}

#[derive(Debug)]
pub enum AnalyzeError {
    Io(PathBuf, std::io::Error),
    BadEntry(PathBuf, String),
    /// `entry.json` names a function the workspace does not define.
    EntryNotFound(String),
    /// The analysis stage named here has not been written yet.
    NotImplemented(&'static str),
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalyzeError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            AnalyzeError::BadEntry(p, e) => write!(f, "{}: bad entry.json: {e}", p.display()),
            AnalyzeError::EntryNotFound(e) => write!(f, "entry `{e}` not found"),
            AnalyzeError::NotImplemented(stage) => write!(f, "not implemented yet: {stage}"),
        }
    }
}

impl std::error::Error for AnalyzeError {}

/// Analyzes the workspace rooted at `src` for one use case.
///
/// Pipeline (design doc, "Analysis pipeline"): per-file oxc facts, sidecar resolution
/// (Tier 2 only), framework rules, function summaries, use-case slicing, then exchanges,
/// identity, annotations and balance. Each stage lands with the fixtures that test it.
pub fn analyze(src: &Path, entry: &Entry, opts: &Options) -> Result<Trace, AnalyzeError> {
    if opts.level != Level::Function {
        return Err(AnalyzeError::NotImplemented("closed boxes (Rule 10)"));
    }
    let sources = workspace::Sources::load(src)?;
    let allocs: Vec<oxc_allocator::Allocator> =
        sources.texts.iter().map(|_| Default::default()).collect();
    let programs = workspace::parse(&sources, &allocs);
    let ws = workspace::Workspace::index(&sources, &programs);
    // Tier 2 resolution (stage 2) is not wired yet; both tiers run the Tier 1 facts.
    flow::run(&ws, entry)
}
