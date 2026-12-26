//! Flowmap core: reads a TypeScript workspace without executing anything in it and
//! produces the data flow trace defined in `docs/analyzer-spec.md`.

mod arena;
pub mod catalog;
pub mod check;
pub mod compare;
pub mod diagnostics;
pub mod export;
pub mod flow;
#[cfg(feature = "git")]
pub mod history;
pub mod model;
pub mod suggest;
pub mod system;
pub mod trace;
pub mod tsgo;
pub mod unknown;
pub mod view;
mod workspace;
pub use workspace::Sources;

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
    /// Names given in the app (Rule 2.11).
    pub names: flow::Names,
}

impl Options {
    #[must_use]
    pub fn new(tier: Tier, level: Level) -> Self {
        Self { tier, level, tsconfig: None, tsc: None, catalog: catalog::Catalog::builtin(), names: flow::Names::default() }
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
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::BadEntry(p, e) => write!(f, "{}: bad entry.json: {e}", p.display()),
            Self::EntryNotFound(e) => write!(f, "entry `{e}` not found"),
            Self::SiteNotFound(s) => {
                write!(f, "no handler at site `{s}`: has the code moved?")
            }
            Self::NotImplemented(stage) => write!(f, "not implemented yet: {stage}"),
            Self::Tier2(e) => write!(f, "Tier 2 unavailable: {e}"),
        }
    }
}

impl std::error::Error for AnalyzeError {}

/// Analyzes the workspace rooted at `src` for one use case.
///
/// Pipeline (design doc, "Analysis pipeline"): per-file oxc facts, sidecar resolution
/// (Tier 2 only), framework rules, function summaries, use-case slicing, then exchanges,
/// identity, annotations and balance. Each stage lands with the fixtures that test it.
///
/// # Errors
///
/// As `analyze_model`.
pub fn analyze(src: &Path, entry: &Entry, opts: &Options) -> Result<Trace, AnalyzeError> {
    Ok(analyze_model(src, entry, opts)?.trace_at(opts.level))
}

/// Runs the analysis once; the model writes the trace for any set of open boxes.
///
/// # Errors
///
/// As `analyze_with`.
pub fn analyze_model(src: &Path, entry: &Entry, opts: &Options) -> Result<flow::Model, AnalyzeError> {
    analyze_with(src, entry, opts, None)
}

/// One use case of sources already read, such as the code at an earlier commit (design: Comparing commits).
///
/// Always Tier 1, whatever `opts.tier` says: no compiler reads them. `root` names the folder they are
/// read as being in.
///
/// # Errors
///
/// `AnalyzeError::EntryNotFound` or `AnalyzeError::SiteNotFound` when the entry is not in
/// the sources.
pub fn analyze_sources(sources: &Sources, root: &Path, entry: &Entry, opts: &Options) -> Result<flow::Model, AnalyzeError> {
    let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
    let mut broken = Vec::new();
    let programs = workspace::parse(sources, &allocs, &mut broken);
    let ws = workspace::Workspace::index(sources, &programs, &opts.catalog);
    let mut m = flow::run(&ws, entry, root, None)?;
    m.rename(&opts.names);
    m.diagnostics = diagnose(&ws, broken, Vec::new());
    Ok(m)
}

/// Opens the Tier 2 compiler for `opts`, to keep between analyses (`analyze_with`).
///
/// # Errors
///
/// `AnalyzeError::Tier2` when `opts` names no compiler or tsconfig, or the compiler does not
/// open the project, and `AnalyzeError::Io` when the tsconfig cannot be found.
pub fn open_tsgo(opts: &Options) -> Result<tsgo::Tsgo, AnalyzeError> {
    let tsc = opts.tsc.as_deref().ok_or_else(|| AnalyzeError::Tier2("no tsc binary".into()))?;
    let cfg = opts.tsconfig.as_deref().ok_or_else(|| AnalyzeError::Tier2("no tsconfig".into()))?;
    let cfg = std::fs::canonicalize(cfg).map_err(|e| AnalyzeError::Io(cfg.into(), e))?;
    tsgo::Tsgo::open(tsc, &cfg).map_err(|e| AnalyzeError::Tier2(e.to_string()))
}

/// Files, syntax errors, import resolution and stage times, for the diagnostics panel.
fn diagnose(ws: &workspace::Workspace<'_>, broken: Vec<diagnostics::Broken>, stages: Vec<diagnostics::Stage>) -> diagnostics::Diagnostics {
    let mut d = diagnostics::Diagnostics { files: u32::try_from(ws.files.len()).unwrap_or(u32::MAX), broken, stages, ..Default::default() };
    let mut packages = std::collections::BTreeSet::new();
    for f in &ws.files {
        let mut seen = std::collections::BTreeSet::new();
        for imp in f.imports.values() {
            if !seen.insert(imp.module.as_str()) {
                continue;
            }
            // `./en.json`, `./font.woff2`: assets, not sources.
            let last = imp.module.rsplit('/').next().unwrap_or("");
            let asset =
                last.rsplit_once('.').is_some_and(|(_, ext)| !matches!(ext, "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts"))
                    && !last.starts_with('.');
            if asset && imp.file.is_none() {
                continue;
            }
            if !ws.is_workspace_specifier(&imp.module) {
                packages.insert(imp.module.as_str());
                continue;
            }
            d.imports += 1;
            if imp.file.is_some() {
                d.resolved += 1;
            } else if d.unresolved.len() < 50 {
                d.unresolved.push(diagnostics::Unresolved { file: f.rel.clone(), specifier: imp.module.clone() });
            }
        }
    }
    d.packages = u32::try_from(packages.len()).unwrap_or(u32::MAX);
    d
}

/// Like `analyze_model`, with a compiler kept from an earlier analysis at Tier 2.
///
/// The app updates it with the files that changed instead of starting it again. Its result must equal a
/// fresh analysis (design: Incremental).
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read, `AnalyzeError::Tier2` when the compiler
/// cannot be opened or fails, and the entry errors of `flow::run`.
pub fn analyze_with(src: &Path, entry: &Entry, opts: &Options, kept: Option<&mut tsgo::Tsgo>) -> Result<flow::Model, AnalyzeError> {
    stages(src, entry, opts, kept).0
}

/// Like `analyze_with`, with the compiler in `slot`; at Tier 2 with an empty slot, the
/// compiler this run starts is left in it for the next run.
///
/// # Errors
///
/// As `analyze_with`.
pub fn analyze_keeping(src: &Path, entry: &Entry, opts: &Options, slot: &mut Option<tsgo::Tsgo>) -> Result<flow::Model, AnalyzeError> {
    let (model, opened) = stages(src, entry, opts, slot.as_mut());
    if opened.is_some() {
        *slot = opened;
    }
    model
}

/// Several use cases of one folder at Tier 1, for the system view (design: System view).
///
/// The folder is loaded, parsed and indexed once, and each entry walked on its own. Each result is what
/// `analyze_model` gives for that entry with those names.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read; each entry's own result carries its errors.
///
/// # Panics
///
/// If a walk thread panics.
pub fn analyze_many(
    src: &Path,
    cases: &[(Entry, flow::Names)],
    catalog: &catalog::Catalog,
) -> Result<Vec<Result<flow::Model, AnalyzeError>>, AnalyzeError> {
    let walked: std::sync::Mutex<Vec<(usize, Result<flow::Model, AnalyzeError>)>> = std::sync::Mutex::new(Vec::new());
    let go = std::sync::atomic::AtomicBool::new(false);
    analyze_each(src, cases, catalog, &go, &|i, m| walked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((i, m)))?;
    let mut walked = walked.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    walked.sort_by_key(|(i, _)| *i);
    debug_assert!(walked.iter().map(|(i, _)| *i).eq(0..cases.len()), "each case is in exactly one job");
    Ok(walked.into_iter().map(|(_, m)| m).collect())
}

/// As `analyze_many`, each result handed to `done` as soon as it is walked.
///
/// `done` gets the result's index in `cases`, from whichever thread walked it (design: Teaching
/// Flowmap, ranking use cases). Once `stop` is set, the walks not yet started are skipped.
///
/// # Errors
///
/// `AnalyzeError::Io` when `src` cannot be read.
///
/// # Panics
///
/// If a walk thread panics.
pub fn analyze_each(
    src: &Path,
    cases: &[(Entry, flow::Names)],
    catalog: &catalog::Catalog,
    stop: &std::sync::atomic::AtomicBool,
    done: &(dyn Fn(usize, Result<flow::Model, AnalyzeError>) + Sync),
) -> Result<(), AnalyzeError> {
    type Job<'c> = Vec<(usize, &'c (Entry, flow::Names))>;
    let sources = Sources::load(src)?;
    let root = std::fs::canonicalize(src).map_err(|e| AnalyzeError::Io(src.into(), e))?;
    // The parsed code cannot be shared across threads, so each thread parses its own copy
    // of the shared text and walks its share of the cases: a parse costs less than a walk
    // when there are many. At most four copies, to bound memory.
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(4).min(cases.len().div_ceil(8)).max(1);
    // Use cases that are sites of one entry and actor (a worker's stage events) share one
    // setup: a job is one such group, or one use case on its own. Each case keeps its index.
    let mut groups: arena::Arena<Job<'_>> = arena::Arena::new();
    let mut by_entry: std::collections::HashMap<(&str, &str), usize> = std::collections::HashMap::new();
    for (i, case) in cases.iter().enumerate() {
        let e = &case.0;
        if e.site.is_some() && e.event.is_none() {
            let g = *by_entry.entry((e.entry.as_str(), e.actor.as_str())).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups.at_mut(g).push((i, case));
        } else {
            groups.push(vec![(i, case)]);
        }
    }
    let walk_share = |share: &[&Job<'_>]| {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = workspace::parse(&sources, &allocs, &mut broken);
        let ws = workspace::Workspace::index(&sources, &programs, catalog);
        // Each model says which files did not parse, as a single run's does: a diagram made
        // without them is not trusted. No stage times: the parse is shared.
        let diagnostics = diagnose(&ws, broken, Vec::new());
        for job in share {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let hand_on = |(i, (_, names)): &(usize, &(Entry, flow::Names)), m: Result<flow::Model, AnalyzeError>| {
                done(
                    *i,
                    m.map(|mut m| {
                        m.rename(names);
                        m.diagnostics = diagnostics.clone();
                        m
                    }),
                );
            };
            if let [one @ (_, (entry, _))] = job.as_slice() {
                hand_on(one, flow::run(&ws, entry, &root, None));
            } else {
                // Each site is handed on as it is run, so progress does not wait for the group.
                let entries: Vec<Entry> = job.iter().map(|(_, (e, _))| e.clone()).collect();
                flow::run_sites_each(&ws, &entries, &root, &mut |k, m| {
                    if let Some(case) = job.get(k) {
                        hand_on(case, m);
                    }
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        std::ops::ControlFlow::Break(())
                    } else {
                        std::ops::ControlFlow::Continue(())
                    }
                });
            }
        }
    };
    // Largest jobs first, each to the thread with the least work so far.
    let mut order: Vec<&Job<'_>> = groups.iter().collect();
    order.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let mut shares: Vec<(usize, Vec<&Job<'_>>)> = vec![(0, Vec::new()); threads];
    for g in order {
        if let Some((load, share)) = shares.iter_mut().min_by_key(|(load, _)| *load) {
            // A shared setup costs about as much as a few use cases on their own.
            *load += if g.len() == 1 { 1 } else { 4 + g.len() / 4 };
            share.push(g);
        }
    }
    if threads == 1 {
        for (_, share) in &shares {
            walk_share(share);
        }
    } else {
        std::thread::scope(|scope| {
            // Every thread starts before the first join, so the walks run side by side.
            let handles: Vec<_> = shares.iter().map(|(_, share)| scope.spawn(|| walk_share(share))).collect();
            for h in handles {
                h.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            }
        });
    }
    Ok(())
}

/// The analysis, and the compiler it started when none was kept.
#[expect(clippy::print_stderr, reason = "FLOWMAP_TIMING=1 asks for each stage's time on stderr; it is off by default")]
fn stages(
    src: &Path,
    entry: &Entry,
    opts: &Options,
    kept: Option<&mut tsgo::Tsgo>,
) -> (Result<flow::Model, AnalyzeError>, Option<tsgo::Tsgo>) {
    // FLOWMAP_TIMING=1 prints how long each stage took, to stderr; the diagnostics keep it.
    let timing = std::env::var_os("FLOWMAP_TIMING").is_some();
    let mut t = std::time::Instant::now();
    let laps: std::cell::RefCell<Vec<diagnostics::Stage>> = std::cell::RefCell::default();
    let mut lap = |stage: &str| {
        let ms = t.elapsed().as_millis();
        if timing {
            eprintln!("{stage:>10}: {ms:>5} ms");
        }
        laps.borrow_mut().push(diagnostics::Stage { name: stage.to_owned(), millis: u32::try_from(ms).unwrap_or(u32::MAX) });
        t = std::time::Instant::now();
    };
    // A new compiler takes most of a cold run (about 1 s on excalidraw): it starts while
    // the sources load and parse.
    std::thread::scope(|scope| {
        let opening = (opts.tier == Tier::Two && kept.is_none()).then(|| scope.spawn(|| open_tsgo(opts)));
        let sources = match Sources::load(src) {
            Ok(s) => s,
            Err(e) => return (Err(e), opening.and_then(|h| h.join().ok()?.ok())),
        };
        lap("load");
        let allocs: Vec<oxc_allocator::Allocator> = sources.texts.iter().map(|_| oxc_allocator::Allocator::default()).collect();
        let mut broken = Vec::new();
        let programs = workspace::parse(&sources, &allocs, &mut broken);
        lap("parse");
        let ws = workspace::Workspace::index(&sources, &programs, &opts.catalog);
        lap("index");
        // Stage 2: Tier 2 answers what the walk cannot resolve from the code alone.
        let mut opened = match opening.map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))) {
            Some(Ok(t)) => Some(t),
            Some(Err(e)) => return (Err(e), None),
            None => None,
        };
        let tsgo = match (opts.tier, kept) {
            (Tier::One, _) => None,
            (Tier::Two, Some(t)) => Some(t),
            (Tier::Two, None) => opened.as_mut(),
        };
        lap("tsc open");
        let model =
            std::fs::canonicalize(src).map_err(|e| AnalyzeError::Io(src.into(), e)).and_then(|root| flow::run(&ws, entry, &root, tsgo));
        lap("walk");
        if timing {
            eprintln!("{:>10}: {} files", "sources", sources.texts.len());
        }
        let model = model.map(|mut m| {
            m.rename(&opts.names);
            m.diagnostics = diagnose(&ws, broken, laps.take());
            m
        });
        (model, opened)
    })
}
