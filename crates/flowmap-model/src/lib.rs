//! What a Flowmap analysis found, in no language's terms, and everything made from it: the trace format,
//! views, exports, comparisons and the system view (design: Languages).
//!
//! A language frontend (TypeScript today: `flowmap-lang-ts`) reads a repository and reports a [`model::Model`];
//! nothing here parses code.

pub mod arena;
pub mod catalog;
pub mod compare;
pub mod diagnostics;
pub mod export;
pub mod groups;
pub mod health;
#[cfg(feature = "git")]
pub mod history;
pub mod lang;
pub mod model;
pub mod suggestion;
pub mod system;
pub mod trace;
pub mod unknown;
pub mod view;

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
    /// The language the code is in, by its id (`typescript`). Left out, the language that reads the entry's
    /// file (design: Languages).
    #[serde(default)]
    pub language: Option<String>,
}

impl Entry {
    /// # Errors
    ///
    /// `AnalyzeError::Io` when `path` cannot be read, and `AnalyzeError::BadEntry` when it is not
    /// an entry.
    pub fn load(path: &Path) -> Result<Self, AnalyzeError> {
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
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "fn" | "function" => Self::Function,
            "file" => Self::File,
            "folder" => Self::Folder,
            _ => return None,
        })
    }

    /// The suffix of this level's golden file: `expected.trace`, `expected.level-file.trace`.
    #[must_use]
    pub const fn golden_name(self) -> &'static str {
        match self {
            Self::Function => "expected.trace",
            Self::File => "expected.level-file.trace",
            Self::Folder => "expected.level-folder.trace",
        }
    }
}

#[derive(Debug)]
pub enum AnalyzeError {
    Io(PathBuf, std::io::Error),
    BadEntry(PathBuf, String),
    /// `entry.json` names a function the workspace does not define.
    EntryNotFound(String),
    /// The entry's `site` names no event handler its render sets up.
    SiteNotFound(String),
    /// The analysis stage named here has not been written yet.
    NotImplemented(&'static str),
    /// A Tier 2 run could not start the TypeScript compiler.
    Tier2(String),
    /// No language reads the entry's file, or the entry names a language Flowmap does not have.
    NoLanguage(String),
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::BadEntry(p, e) => write!(f, "{}: bad entry.json: {e}", p.display()),
            Self::EntryNotFound(e) => write!(f, "entry `{e}` not found"),
            Self::SiteNotFound(s) => {
                write!(f, "no handler at site `{s}`: has the code moved?")
            }
            Self::NotImplemented(stage) => write!(f, "not implemented yet: {stage}"),
            Self::Tier2(e) => write!(f, "Tier 2 unavailable: {e}"),
            Self::NoLanguage(e) => write!(f, "no language reads `{e}`"),
        }
    }
}

impl std::error::Error for AnalyzeError {}
