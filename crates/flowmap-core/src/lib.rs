//! Flowmap core: reads a TypeScript workspace without executing anything in it and
//! produces the data flow trace defined in `docs/analyzer-spec.md`.

pub mod catalog;
pub mod export;
pub mod flow;
pub mod trace;
pub mod tsgo;
pub mod view;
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

#[derive(Clone, Debug)]
pub struct Options {
    pub tier: Tier,
    pub level: Level,
    /// The project's tsconfig, for Tier 2.
    pub tsconfig: Option<PathBuf>,
    /// The pinned native TypeScript compiler, for Tier 2 (`tsgo::dev_binary`, or the
    /// app's bundled sidecar).
    pub tsc: Option<PathBuf>,
    /// What calls leaving the workspace mean: the built-in catalog, plus a project's.
    pub catalog: catalog::Catalog,
}

impl Options {
    pub fn new(tier: Tier, level: Level) -> Options {
        Options {
            tier,
            level,
            tsconfig: None,
            tsc: None,
            catalog: catalog::Catalog::builtin(),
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
}

impl fmt::Display for AnalyzeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalyzeError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            AnalyzeError::BadEntry(p, e) => write!(f, "{}: bad entry.json: {e}", p.display()),
            AnalyzeError::EntryNotFound(e) => write!(f, "entry `{e}` not found"),
            AnalyzeError::SiteNotFound(s) => {
                write!(f, "no event handler at site `{s}`: has the code moved?")
            }
            AnalyzeError::NotImplemented(stage) => write!(f, "not implemented yet: {stage}"),
            AnalyzeError::Tier2(e) => write!(f, "Tier 2 unavailable: {e}"),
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
    Ok(analyze_model(src, entry, opts)?.trace_at(opts.level))
}

/// Runs the analysis once; the model writes the trace for any set of open boxes.
pub fn analyze_model(
    src: &Path,
    entry: &Entry,
    opts: &Options,
) -> Result<flow::Model, AnalyzeError> {
    analyze_with(src, entry, opts, None)
}

/// Opens the Tier 2 compiler for `opts`, to keep between analyses (`analyze_with`).
pub fn open_tsgo(opts: &Options) -> Result<tsgo::Tsgo, AnalyzeError> {
    let tsc = opts
        .tsc
        .as_deref()
        .ok_or(AnalyzeError::Tier2("no tsc binary".into()))?;
    let cfg = opts
        .tsconfig
        .as_deref()
        .ok_or(AnalyzeError::Tier2("no tsconfig".into()))?;
    let cfg = std::fs::canonicalize(cfg).map_err(|e| AnalyzeError::Io(cfg.into(), e))?;
    tsgo::Tsgo::open(tsc, &cfg).map_err(|e| AnalyzeError::Tier2(e.to_string()))
}

/// Like `analyze_model`, with a compiler kept from an earlier analysis at Tier 2: the app
/// updates it with the files that changed instead of starting it again. Its result must
/// equal a fresh analysis (design: Incremental).
pub fn analyze_with(
    src: &Path,
    entry: &Entry,
    opts: &Options,
    kept: Option<&mut tsgo::Tsgo>,
) -> Result<flow::Model, AnalyzeError> {
    // FLOWMAP_TIMING=1 prints how long each stage took, to stderr.
    let timing = std::env::var_os("FLOWMAP_TIMING").is_some();
    let mut t = std::time::Instant::now();
    let mut lap = |stage: &str| {
        if timing {
            eprintln!("{stage:>10}: {:>5} ms", t.elapsed().as_millis());
        }
        t = std::time::Instant::now();
    };
    let sources = workspace::Sources::load(src)?;
    lap("load");
    let allocs: Vec<oxc_allocator::Allocator> =
        sources.texts.iter().map(|_| Default::default()).collect();
    let programs = workspace::parse(&sources, &allocs);
    lap("parse");
    let ws = workspace::Workspace::index(&sources, &programs, &opts.catalog);
    lap("index");
    // Stage 2: Tier 2 answers what the walk cannot resolve from the code alone.
    let mut opened = None;
    let tsgo = match (opts.tier, kept) {
        (Tier::One, _) => None,
        (Tier::Two, Some(t)) => Some(t),
        (Tier::Two, None) => Some(opened.insert(open_tsgo(opts)?)),
    };
    lap("tsc open");
    let root = std::fs::canonicalize(src).map_err(|e| AnalyzeError::Io(src.into(), e))?;
    let model = flow::run(&ws, entry, &root, tsgo);
    lap("walk");
    if timing {
        eprintln!("{:>10}: {} files", "sources", sources.texts.len());
    }
    model
}
