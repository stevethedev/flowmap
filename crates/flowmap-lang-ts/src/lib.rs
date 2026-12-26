//! Flowmap's TypeScript and JavaScript frontend: reads a workspace with oxc (Tier 1) and the native
//! TypeScript compiler (Tier 2) without executing anything in it, and reports what one use case does
//! as a [`flowmap_model::model::Model`] (spec: `docs/analyzer-spec.md`).

pub mod check;
pub mod flow;
pub mod suggest;
pub mod tsgo;
mod workspace;
pub use workspace::Sources;

pub use flowmap_model::{AnalyzeError, Entry, Level, Tier, Trace};
use flowmap_model::{arena, catalog, diagnostics, model, unknown};

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use flowmap_model::health::Health;
use flowmap_model::lang::{Done, Files, Kept, Language, Session, Settings};
use flowmap_model::suggestion::Suggestion;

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

/// The TypeScript and JavaScript frontend, with what Tier 2 needs: the pinned compiler and the project's
/// tsconfig. Without them it analyzes at Tier 1 only.
#[derive(Clone, Debug, Default)]
pub struct TypeScript {
    /// The pinned native TypeScript compiler (`tsgo::dev_binary`, or the app's bundled one).
    pub tsc: Option<PathBuf>,
    /// The project's tsconfig.
    pub tsconfig: Option<PathBuf>,
}

impl TypeScript {
    /// The analysis options for `settings`, with this frontend's compiler and tsconfig.
    #[must_use]
    pub fn options(&self, settings: &Settings) -> Options {
        Options {
            tier: settings.tier,
            level: settings.level,
            tsconfig: self.tsconfig.clone(),
            tsc: self.tsc.clone(),
            catalog: settings.catalog.clone(),
            names: settings.names.clone(),
        }
    }
}

impl Language for TypeScript {
    fn id(&self) -> &'static str {
        "typescript"
    }

    fn keeps(&self, rel: &str) -> Kept {
        if !workspace::is_kept(rel) {
            Kept::No
        } else if rel.rsplit('/').next() == Some("package.json") {
            Kept::Optional
        } else {
            Kept::Source
        }
    }

    fn enters(&self, name: &str) -> bool {
        name != "node_modules" && !name.starts_with('.')
    }

    fn watches(&self, path: &Path) -> bool {
        tsgo::is_source(path)
    }

    fn skipped_dir(&self, name: &str) -> bool {
        tsgo::skipped_dir(name)
    }

    fn analyze(
        &self,
        src: &Path,
        entry: &Entry,
        settings: &Settings,
        session: &mut Option<Box<dyn Session>>,
    ) -> Result<model::Model, AnalyzeError> {
        let opts = self.options(settings);
        // A session of another language's is not this one's compiler: it is left alone.
        let kept = session.as_mut().and_then(|s| s.as_any_mut().downcast_mut::<tsgo::Tsgo>());
        let (model, opened) = stages(src, entry, &opts, kept);
        if let Some(t) = opened {
            *session = Some(Box::new(t));
        }
        model
    }

    fn analyze_files(&self, root: &Path, files: &Files, entry: &Entry, settings: &Settings) -> Result<model::Model, AnalyzeError> {
        analyze_sources(&Sources::from_files(root, files.as_slice().to_vec()), root, entry, &self.options(settings))
    }

    fn analyze_each(
        &self,
        src: &Path,
        cases: &[(Entry, model::Names)],
        catalog: &catalog::Catalog,
        stop: &AtomicBool,
        done: &Done<'_>,
    ) -> Result<(), AnalyzeError> {
        analyze_each(src, cases, catalog, stop, done)
    }

    fn suggest(&self, src: &Path, catalog: &catalog::Catalog) -> Result<Vec<Suggestion>, AnalyzeError> {
        suggest::suggest_with(src, catalog)
    }

    fn check(&self, src: &Path, cases: &[(String, Entry)], catalog: &catalog::Catalog) -> Result<Vec<Health>, AnalyzeError> {
        check::check(src, cases, catalog)
    }
}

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
    let go = AtomicBool::new(false);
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
    stop: &AtomicBool,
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
