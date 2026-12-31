//! Flowmap's Tauri shell: a thin wrapper that exposes flowmap-core to the webview
//! (design: Process split). Rust owns the truth; the webview owns presentation.
//!
//! The webview's commands are in `commands`; this module holds the app's state, the
//! analysis jobs they run, and the watcher that re-runs them.

mod commands;
mod editor;
mod find;
mod grouping;
mod project;
mod start;
mod store;
mod teach;
mod updates;
mod upkeep;

use flowmap_core::FileChanges;
use flowmap_core::diagnostics::Diagnostics;
use flowmap_core::flow::Model;
use flowmap_core::view::{Tree, View};
use flowmap_core::{Level, Options, Tier};
use project::{Project, UseCaseSummary};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use store::{SavedView, Store};
use tauri::async_runtime::Mutex as AsyncMutex;
use tauri::{AppHandle, Emitter, Manager};

/// A lock on the app's state, also after a command panicked while holding it: one failed
/// command should not make every later one fail. What it left behind is replaced by the
/// next analysis, which the user can start by saving or reopening.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct App {
    project: Mutex<Option<Project>>,
    analysis: Mutex<Option<Analysis>>,
    /// The use case on screen, for re-analysis when its sources change.
    case: Mutex<Option<String>>,
    /// Bumped by every analysis; a run whose number is no longer current is dropped
    /// (design: Concurrency).
    generation: AtomicU64,
    /// Bumped each time the analysis on screen is replaced (`show`): a start drafted from an earlier one is refused.
    shown: AtomicU64,
    /// Watches the use case's source folder; replaced with each analysis.
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// Personal view state; `None` if the app data folder could not be opened.
    store: Mutex<Option<Store>>,
    /// The Tier 2 compiler, kept between re-analyses and told which files changed, so a
    /// save does not start it again (design: Performance targets).
    compiler: Mutex<Option<Compiler>>,
    /// The folder open now, with or without use cases, for suggesting them.
    root: Mutex<Option<PathBuf>>,
    /// The use cases suggested for it last, by id.
    suggestions: Mutex<Vec<flowmap_core::suggest::Suggestion>>,
    /// The suggestion being tried before it is added (design: Teaching Flowmap).
    trying: Mutex<Option<find::Trying>>,
    /// Bumped by each fresh try, `stop_trying` and opening a folder: a try that finishes after is not kept.
    try_generation: AtomicU64,
    /// Set to stop the ranking under way; each ranking gets a new one.
    ranking: Mutex<Arc<AtomicBool>>,
    /// The system view, until a file in the project or its use cases change.
    system: Mutex<Cache<View>>,
    /// Every use case walked once, kept as the system view is: their unknown calls and catalog hits
    /// (design: Teaching Flowmap) and what the system view joins (design: System view).
    across: Mutex<Cache<Arc<Across>>>,
    /// Held while `across` is worked out, so overlapping `key_reach`, `catalog_entries` and `system_view` calls run every use case once.
    across_running: AsyncMutex<()>,
    /// The use case at an earlier commit, and now at the same tier, for comparing them
    /// (design: Comparing commits).
    earlier: Mutex<Option<Earlier>>,
    /// What the last upkeep check found, by use case, for a repair to name a candidate by its place.
    health: Mutex<upkeep::Checks>,
    /// The newer release the last check found, for Install to download.
    update: Mutex<Option<tauri_plugin_updater::Update>>,
    /// The last read of the settings failed, so reading the ones in use again is news.
    settings_failed: AtomicBool,
    /// Bumped each time the settings in use are replaced, or a change is left to a use case
    /// opening (`rerun`), so an analysis that read the old ones runs again (`analyze`).
    settings_epoch: AtomicU64,
    /// The generation of the `analyze` opening a use case now, if any. The watcher leaves a
    /// change to it rather than run the use case on screen (`rerun`); it is taken and cleared
    /// under this lock with the generation and the settings epoch, so neither side misses the other.
    /// The use case it opens goes with it: removing another one leaves it be (`reread`).
    analyzing: Mutex<Option<(u64, String)>>,
    /// The diagram on screen is older than the code: the last run found a file that does not parse and kept it.
    kept_stale: AtomicBool,
}

struct Earlier {
    rev: String,
    case: String,
    then: Analysis,
    /// Now at Tier 1, as `then` is, made again when the use case is analyzed again.
    now: Option<(u64, Analysis)>,
}

struct Compiler {
    tsc: PathBuf,
    tsconfig: PathBuf,
    session: Box<dyn flowmap_core::Session>,
}

impl App {
    /// Puts `analysis` on screen under a new `shown` number, so a start drafted from the one before is no longer it, and
    /// with it `case` when another use case is opened. Both under the analysis lock, which a start holds while it reads
    /// them: it never pairs the new analysis with the old use case, nor its number with the analysis before.
    fn show(&self, analysis: Analysis, case: Option<String>) {
        let mut guard = lock(&self.analysis);
        if let Some(case) = case {
            *lock(&self.case) = Some(case);
        }
        self.shown.fetch_add(1, Ordering::SeqCst);
        self.kept_stale.store(false, Ordering::SeqCst);
        *guard = Some(analysis);
    }

    /// Runs `f` on the store, ignoring failures: view state is a convenience.
    fn with_store<T>(&self, f: impl FnOnce(&Store) -> rusqlite::Result<T>) -> Option<T> {
        lock(&self.store).as_ref().and_then(|s| f(s).ok())
    }

    /// Drops the system view and the unknown calls across use cases: a file, the settings or a
    /// name changed, so work already under way stores nothing either. `system` is held until both
    /// are forgotten: a system view built between the two would read the old walk across use
    /// cases and keep it under the new epoch. Nothing takes `system` while holding `across`.
    fn forget_caches(&self) {
        let mut system = lock(&self.system);
        lock(&self.across).forget();
        system.forget();
    }

    fn root(&self) -> Option<String> {
        let p = lock(&self.project);
        p.as_ref().map(|p| p.root.to_string_lossy().into_owned())
    }
}

/// A value worked out from the project, kept until something changes it. Its epoch goes up with
/// every `forget`, so a value whose work started before a forget is dropped, not kept stale.
struct Cache<T> {
    epoch: u64,
    value: Option<T>,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self { epoch: 0, value: None }
    }
}

impl<T: Clone> Cache<T> {
    /// The value kept, or the epoch to `put` the one worked out now with.
    fn get(&self) -> Result<T, u64> {
        self.value.clone().ok_or(self.epoch)
    }

    /// The epoch now, for work that starts before reading the value.
    const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Keeps `value` if nothing was forgotten since `epoch`; whether it was kept.
    fn put(&mut self, epoch: u64, value: T) -> bool {
        let current = epoch == self.epoch;
        if current {
            self.value = Some(value);
        }
        current
    }

    fn forget(&mut self) {
        self.value = None;
        self.epoch += 1;
    }
}

/// The value `cache` keeps, else the one `work` makes, kept for the next caller. `gate` lets one
/// caller work at a time: one arriving while the work runs waits, then takes the value it kept.
async fn cached<T: Clone, F: Future<Output = Res<T>>>(cache: &Mutex<Cache<T>>, gate: &AsyncMutex<()>, work: impl FnOnce() -> F) -> Res<T> {
    let kept = lock(cache).get();
    if let Ok(v) = kept {
        return Ok(v);
    }
    let _working = gate.lock().await;
    let kept = lock(cache).get();
    let started = match kept {
        Ok(v) => return Ok(v),
        Err(epoch) => epoch,
    };
    let v = work().await?;
    lock(cache).put(started, v.clone());
    Ok(v)
}

/// What `cached` gives, with the epoch it is kept at. When a forget drops it before it is kept,
/// it is worked out again (three tries): work a change made old is not handed out.
async fn kept<T: Clone + Send, F: Future<Output = Res<T>> + Send>(
    cache: &Mutex<Cache<T>>,
    gate: &AsyncMutex<()>,
    work: impl Fn() -> F + Send + Sync,
) -> Res<(T, u64)> {
    for _ in 0..3 {
        cached(cache, gate, &work).await?;
        let c = lock(cache);
        if let Ok(v) = c.get() {
            return Ok((v, c.epoch()));
        }
    }
    Err(SUPERSEDED.into())
}

/// What one walk of every use case gives the views across them: what each run says about the
/// catalog (`teach::Facts`), whether each ran (design: Teaching Flowmap), and each use case's part
/// of the system view (design: System view).
#[derive(Default)]
struct Across {
    facts: Vec<teach::Facts>,
    complete: bool,
    cases: Vec<flowmap_core::system::Case>,
}

/// An `analyze` opening a use case: clears `App::analyzing` when it ends, however it ends,
/// unless a newer one took it.
struct Opening<'a> {
    state: &'a App,
    generation: u64,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let mut analyzing = lock(&self.state.analyzing);
        if analyzing.as_ref().is_some_and(|(g, _)| *g == self.generation) {
            *analyzing = None;
        }
    }
}

/// What one analysis needs, read from the project.
struct Job {
    src: PathBuf,
    /// `src` as the use case names it, relative to the project.
    source: String,
    tsconfig: Option<PathBuf>,
    entry: flowmap_core::Entry,
    name: String,
    catalog: flowmap_core::catalog::Catalog,
    names: flowmap_core::flow::Names,
    /// The project's groups as seen from `src` (`Groups::for_source`).
    groups: flowmap_core::groups::Groups,
    /// The use case as read when the job was made; none for a suggestion.
    like: Option<project::UseCase>,
}

impl Job {
    /// `model`'s boxes, with the job's groups between their parents and the children they hold.
    fn tree(&self, model: &Model) -> Tree {
        Tree::grouped(&model.trace_at(Level::Function), &self.name, self.groups.clone())
    }
}

struct Analysis {
    model: Model,
    tree: Tree,
    tier: u8,
    /// The folder analyzed (`Job::src`): a start beside it is written only to the project holding it.
    src: PathBuf,
    /// The use case as read for this analysis (`Job::like`): a start beside it takes its folder.
    like: Option<project::UseCase>,
}

impl Analysis {
    /// Draws the same analysis with the project's `groups` (rebased to its use case's folder): only the tree is
    /// made again, since groups never change what the analysis found. False for an analysis of no use case.
    fn regroup(&mut self, groups: &flowmap_core::groups::Groups) -> bool {
        let Some(case) = &self.like else {
            return false;
        };
        let system = self.tree.nodes.get(flowmap_core::view::SYSTEM).map(|n| n.label.clone()).unwrap_or_default();
        self.tree = Tree::grouped(&self.model.trace_at(Level::Function), &system, groups.for_source(&case.source));
        true
    }
}

#[derive(Clone, Serialize, ts_rs::TS)]
struct Opened {
    name: String,
    cases: Vec<UseCaseSummary>,
    /// Why there are no use cases, when there are none.
    problem: Option<String>,
    /// The use case shown last time this project was open.
    last_case: Option<String>,
}

#[derive(Serialize, ts_rs::TS)]
struct Analyzed {
    tier: u8,
    millis: u32,
    open: Vec<String>,
    view: View,
    /// Camera and selection from last time, for the webview to restore.
    saved: Option<SavedView>,
    /// Files, syntax errors, imports and stage times, for the diagnostics panel.
    diagnostics: Diagnostics,
}

type Res<T> = Result<T, String>;

/// The pinned native tsc: packed with the app (`npm run bundle`), else the repo's dev copy.
fn tsc(app: &AppHandle) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "tsc.exe" } else { "tsc" };
    let bundled = app.path().resource_dir().ok().map(|d| d.join("tsc").join(exe)).filter(|p| p.is_file());
    bundled.or_else(|| flowmap_core::tsgo::dev_binary(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")))
}

fn opened(state: &App, root: &std::path::Path) -> Opened {
    // A use case of the last project still opening is superseded: it stores nothing here, and
    // this project's watcher does not wait for it.
    supersede(state);
    // The last project's watcher and use case go with it: a batch it collected is not this one's.
    *lock(&state.watcher) = None;
    *lock(&state.case) = None;
    state.settings_failed.store(false, Ordering::SeqCst);
    *lock(&state.analysis) = None;
    *lock(&state.root) = root.canonicalize().ok();
    lock(&state.suggestions).clear();
    find::stop(&state.trying, &state.try_generation);
    lock(&state.ranking).store(true, Ordering::SeqCst);
    lock(&state.health).clear();
    match Project::open(root) {
        Ok(p) => {
            let key = p.root.to_string_lossy().into_owned();
            state.with_store(|s| s.opened(&key));
            let last_case = state.with_store(|s| s.last_case(&key)).flatten().filter(|c| p.cases.contains_key(c));
            let o = Opened { name: p.name.clone(), cases: p.summaries(), problem: None, last_case };
            replace_project(state, Some(p));
            o
        }
        Err(e) => {
            replace_project(state, None);
            Opened {
                name: root.file_name().map_or_else(|| "folder".into(), |n| n.to_string_lossy().into_owned()),
                cases: Vec::new(),
                problem: Some(e.to_string()),
                last_case: None,
            }
        }
    }
}

/// Puts `project` in place of the last one, then forgets what was made from that one. A run
/// or system view begun before, which may have read the last project, is superseded: it is not kept.
fn replace_project(state: &App, project: Option<Project>) {
    *lock(&state.project) = project;
    supersede(state);
    forget_derived(state);
}

/// Begins a new generation with no use case opening: every run begun before stores nothing.
/// Under the lock `analyze` checks the generation by.
fn supersede(state: &App) {
    let mut analyzing = lock(&state.analyzing);
    state.generation.fetch_add(1, Ordering::SeqCst);
    *analyzing = None;
}

/// Puts `compiler` in the slot (`None` clears it) when the run that took generation `ours` is
/// still the newest. Else a newer run owns the slot: it is left alone and the run is superseded.
fn store_compiler(state: &App, ours: u64, compiler: Option<Compiler>) -> Res<()> {
    let mut slot = lock(&state.compiler);
    if !keeps_compiler(ours, state.generation.load(Ordering::SeqCst)) {
        return Err(SUPERSEDED.into());
    }
    *slot = compiler;
    drop(slot);
    Ok(())
}

/// Opens the folder at `root` and watches it, so settings made or edited by hand are read
/// before any use case runs: a folder without them, or without use cases, too.
fn open_watching(app: &AppHandle, state: &App, root: &std::path::Path) -> Opened {
    let o = opened(state, root);
    let at = lock(&state.root).clone();
    if let Some(at) = at {
        watch(app, state, &at);
    }
    o
}

fn job(state: &App, case: &str) -> Res<Job> {
    let guard = lock(&state.project);
    let p = guard.as_ref().ok_or("no project is open")?;
    let c = p.cases.get(case).ok_or("no such use case")?;
    let src = p.inside(&c.source).map_err(|e| e.to_string())?;
    let tsconfig = match &c.tsconfig {
        Some(t) => Some(p.inside(t).map_err(|e| e.to_string())?),
        None => None,
    };
    let name = src.file_name().map_or_else(|| p.name.clone(), |n| n.to_string_lossy().into_owned());
    let job = Job {
        src,
        source: c.source.clone(),
        tsconfig,
        entry: c.entry.clone(),
        name,
        catalog: p.catalog.clone(),
        names: p.names.get(case).cloned().unwrap_or_default(),
        groups: p.groups.for_source(&c.source),
        like: Some(c.clone()),
    };
    drop(guard);
    Ok(job)
}

/// Runs one analysis; Tier 2 when the compiler and a tsconfig are at hand, else Tier 1.
/// `kept` is a compiler from an earlier run, told about `changes` first; the one to keep
/// for the next run comes back.
fn run_job(
    job: Job,
    tsc: Option<&std::path::Path>,
    kept: Option<Compiler>,
    changes: &FileChanges,
) -> (Res<(Analysis, u8)>, Option<Compiler>) {
    let tier = if tsc.is_some() && job.tsconfig.is_some() { Tier::Two } else { Tier::One };
    let opts = Options {
        tsconfig: job.tsconfig.clone(),
        tsc: tsc.map(std::path::Path::to_path_buf),
        catalog: job.catalog,
        names: job.names,
        ..Options::new(tier, Level::Function)
    };
    // The kept compiler if it is for this project, updated; else the analysis starts a new
    // one alongside parsing. A changed tsconfig or package.json can change how every
    // import resolves, so it starts afresh (design: Live updates).
    let target = match (tier, &tsc, &job.tsconfig) {
        (Tier::Two, Some(tsc), Some(tsconfig)) => Some((tsc.to_path_buf(), tsconfig.clone())),
        _ => None,
    };
    let mut slot = target.as_ref().and_then(|(tsc, tsconfig)| {
        kept.filter(|c| &c.tsc == tsc && &c.tsconfig == tsconfig && !c.session.needs_restart(changes))
            .and_then(|mut c| (changes.is_empty() || c.session.apply(changes).is_ok()).then_some(c))
            .map(|c| c.session)
    });
    let model = flowmap_core::analyze_keeping(&job.src, &job.entry, &opts, &mut slot);
    let compiler = target.zip(slot).map(|((tsc, tsconfig), session)| Compiler { tsc, tsconfig, session });
    let model = match model {
        Ok(m) => m,
        // A compiler that failed is dropped; after any other failure (code mid-edit, a
        // site that moved) it is still good for the next save.
        Err(e @ flowmap_core::AnalyzeError::Tier2(_)) => return (Err(e.to_string()), None),
        Err(e) => return (Err(e.to_string()), compiler),
    };
    let tree = Tree::grouped(&model.trace_at(Level::Function), &job.name, job.groups);
    let tier = if tier == Tier::Two { 2 } else { 1 };
    (Ok((Analysis { model, tree, tier, src: job.src, like: job.like }, tier)), compiler)
}

fn millis(started: std::time::Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// Sent to the webview when a source change was re-analyzed.
#[derive(Clone, Serialize, ts_rs::TS)]
struct Updated {
    tier: u8,
    millis: u32,
    /// Why the re-analysis failed; the previous analysis stays on screen.
    problem: Option<String>,
    /// The new run's diagnostics, when it ran. With a broken file in them, the diagram on
    /// screen is the last good one (design: Edge cases).
    diagnostics: Option<Diagnostics>,
    /// The diagram on screen is older than the code: a file does not parse.
    stale: bool,
}

/// Watches the project at `root` and re-analyzes the use case on screen when a source file
/// or one of its `.flowmap/*.toml` settings changes, once the changes have been quiet for a moment. Each folder is watched on its
/// own, skipping dependencies and build output: a recursive watch on Linux would take one
/// inotify watch per folder of `node_modules` (11,000 on excalidraw, against 150).
fn watch(app: &AppHandle, state: &App, root: &std::path::Path) {
    use notify::Watcher;
    let (tx, rx) = std::sync::mpsc::channel::<notify::Event>();
    let (mut dirs, ignores) = folders(root);
    // Settings live in a hidden folder, which `folders` skips (design: Teaching Flowmap).
    let settings = root.join(".flowmap");
    if std::fs::symlink_metadata(&settings).is_ok_and(|m| m.is_dir()) {
        dirs.push(settings);
    }
    let kept = ignores;
    let at = root.to_path_buf();
    let handler = move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && ev.paths.iter().any(|p| wanted(&kept, &at, p))
        {
            drop(tx.send(ev));
        }
    };
    let Ok(mut watcher) = notify::recommended_watcher(handler) else {
        return;
    };
    // All at once: on macOS each single `watch` stops and restarts the FSEvents stream
    // with every path so far, which took seconds on a project of 450 folders.
    {
        let mut paths = watcher.paths_mut();
        for dir in &dirs {
            drop(paths.add(dir, notify::RecursiveMode::NonRecursive));
        }
        drop(paths.commit());
    }
    // Replacing the watcher drops the old one, whose channel then closes its thread.
    *lock(&state.watcher) = Some(watcher);
    let app = app.clone();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let mut changes = FileChanges::default();
            let mut settings = note(&app, &root, &mut changes, first);
            while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
                settings |= note(&app, &root, &mut changes, ev);
            }
            let after = if settings { reread(&app, &root) } else { AfterSettings::Nothing };
            // A batch the last project's watcher collected touches none of this one's state.
            let state = app.state::<App>();
            if !changes.is_empty() || after != AfterSettings::Nothing {
                // Any change can change any use case: the system view is made again. Forgotten under the
                // root lock, so a folder opened meanwhile keeps its own.
                let open = lock(&state.root);
                if !same_root(open.as_deref(), &root) {
                    continue;
                }
                state.forget_caches();
                drop(open);
                // Upkeep checks again on any source change, whatever is on screen: the System
                // view re-analyzes nothing, so no `flowmap://updated` follows.
                if !changes.is_empty() {
                    drop(app.emit("flowmap://sources", ()));
                }
                redraw_after(&app, &root, after, &changes);
            }
        }
    });
}

/// Whether a watcher event's path matters: a source file, or a folder that may hold some.
fn watched(p: &std::path::Path) -> bool {
    flowmap_core::watches(p) || p.extension().is_none()
}

/// Whether the watcher of the project at `root` passes on an event at `p`: a watched path
/// no `.gitignore` ignores, or the project's settings and their folder, even when ignored.
fn wanted(ignores: &[ignore::gitignore::Gitignore], root: &std::path::Path, p: &std::path::Path) -> bool {
    (watched(p) && !ignored(ignores, p)) || project::is_config(root, p) || *p == root.join(".flowmap")
}

/// Whether a batch the watcher of `batch` collected is for the folder open now.
fn same_root(open: Option<&std::path::Path>, batch: &std::path::Path) -> bool {
    open == Some(batch)
}

/// `root` and the folders under it, without skipped folders, folders a `.gitignore`
/// ignores, or symlinks; and the `.gitignore` files found on the way (design: Live
/// updates, Filter). A `.gitignore` is read as data: a plain file of at most 1 MB.
fn folders(root: &std::path::Path) -> (Vec<PathBuf>, Vec<ignore::gitignore::Gitignore>) {
    let mut out = vec![root.to_path_buf()];
    let mut ignores = Vec::new();
    let mut i = 0;
    while let Some(dir) = out.get(i).cloned() {
        let file = dir.join(".gitignore");
        if std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= 1 << 20) {
            let mut b = ignore::gitignore::GitignoreBuilder::new(&dir);
            if b.add(&file).is_none()
                && let Ok(gi) = b.build()
            {
                ignores.push(gi);
            }
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let name = e.file_name();
                let keep = e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink())
                    && !name.to_str().is_none_or(flowmap_core::skipped_dir)
                    && !ignored(&ignores, &e.path());
                if keep {
                    out.push(e.path());
                }
            }
        }
        i += 1;
    }
    (out, ignores)
}

/// Whether a `.gitignore` in a folder above `p` ignores it.
fn ignored(ignores: &[ignore::gitignore::Gitignore], p: &std::path::Path) -> bool {
    let is_dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    ignores.iter().any(|gi| p.starts_with(gi.path()) && gi.matched_path_or_any_parents(p, is_dir).is_ignore())
}

/// Whether a watcher event at `p` touches the project's settings: a `.flowmap/*.toml` file, or
/// the `.flowmap/` folder itself, whatever the event (made, renamed into place or away, removed).
fn settings_event(root: &std::path::Path, p: &std::path::Path) -> bool {
    project::is_config(root, p) || p == root.join(".flowmap")
}

/// Adds a watcher event's source files to `changes`, as the compiler names them: real
/// paths, without symlinks in the folders above. A new folder is watched too, and the
/// source files already in it count as created. True when the event touches the
/// project's settings, including a `.flowmap/` folder made, renamed or removed while the project is open.
fn note(app: &AppHandle, root: &std::path::Path, changes: &mut FileChanges, ev: notify::Event) -> bool {
    use notify::{EventKind, Watcher};
    let mut settings = ev.paths.iter().any(|p| settings_event(root, p));
    let mut paths = Vec::new();
    for p in ev.paths {
        let is_dir = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
        let skipped = p.file_name().and_then(|n| n.to_str()).is_none_or(flowmap_core::skipped_dir);
        // The watcher in the slot is another project's once that one is open.
        let ours = || same_root(lock(&app.state::<App>().root).as_deref(), root);
        // Made or renamed into place: either way it comes with no watch of its own yet.
        if is_dir && p == root.join(".flowmap") {
            if ours()
                && let Some(w) = lock(&app.state::<App>().watcher).as_mut()
            {
                drop(w.watch(&p, notify::RecursiveMode::NonRecursive));
            }
            // What was written before the watch began.
            settings |= std::fs::read_dir(&p).into_iter().flatten().flatten().any(|f| project::is_config(root, &f.path()));
        } else if is_dir && matches!(ev.kind, EventKind::Create(_)) && !skipped {
            let dirs = folders(&p).0;
            let state = app.state::<App>();
            let mut guard = lock(&state.watcher);
            if ours()
                && let Some(w) = guard.as_mut()
            {
                for dir in &dirs {
                    drop(w.watch(dir, notify::RecursiveMode::NonRecursive));
                }
            }
            drop(guard);
            for dir in &dirs {
                for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    paths.push((f.path(), true));
                }
            }
        } else {
            paths.push((p, false));
        }
    }
    for (p, inside_new) in paths.into_iter().filter(|(p, _)| flowmap_core::watches(p)) {
        let real = std::fs::canonicalize(&p).unwrap_or_else(|_| {
            let dir = p.parent().and_then(|d| std::fs::canonicalize(d).ok());
            match (dir, p.file_name()) {
                (Some(d), Some(n)) => d.join(n),
                _ => p.clone(),
            }
        });
        let list = match ev.kind {
            _ if inside_new => &mut changes.created,
            EventKind::Create(_) => &mut changes.created,
            EventKind::Remove(_) => &mut changes.deleted,
            _ => &mut changes.changed,
        };
        if !list.contains(&real) {
            list.push(real);
        }
    }
    settings
}

/// What reading the settings again found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reread {
    /// They differ from those in use.
    Changed,
    /// Only their groups differ from those in use.
    Regrouped,
    /// They are those in use.
    Same,
    /// A file does not read.
    Failed,
}

/// Whether the webview hears of the settings, and the use case runs again: when they changed,
/// or when they read again after a failure, so the webview's error clears.
const fn tell(now: Reread, failed_before: bool) -> bool {
    match now {
        Reread::Changed | Reread::Regrouped => true,
        Reread::Same => failed_before,
        Reread::Failed => false,
    }
}

/// The use case on screen, unless the settings no longer have it.
pub(crate) fn still_shown(case: Option<String>, has: impl Fn(&str) -> bool) -> Option<String> {
    case.filter(|c| has(c))
}

/// What the watcher does after a change.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Rerun {
    /// Nothing is on screen to run again.
    Skip,
    /// A use case is opening: it runs again by itself (`analyze` sees the epoch move), and
    /// running the one on screen before it would supersede it.
    Defer,
    /// Run this use case again.
    Case(String),
}

/// What to run again after a change, `shown` being the use case on screen and `in_flight`
/// whether `analyze` is opening one.
fn rerun(shown: Option<String>, in_flight: bool) -> Rerun {
    if in_flight { Rerun::Defer } else { shown.map_or(Rerun::Skip, Rerun::Case) }
}

/// Whether a run that took generation `ours` keeps its compiler, `now` being the newest
/// generation: a newer run owns the slot.
const fn keeps_compiler(ours: u64, now: u64) -> bool {
    ours == now
}

/// Whether a system view made from generation `g0` and settings epoch `e0` is still current
/// at `g1` and `e1`: no other run began and the settings were not replaced.
const fn fresh(g0: u64, g1: u64, e0: u64, e1: u64) -> bool {
    g0 == g1 && e0 == e1
}

/// What an opening use case does after a run that began at settings epoch `then`, the epoch
/// being `now` and `tries` runs done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Settled {
    /// The settings it read are those in use: show it.
    Done,
    /// They were replaced meanwhile: run again.
    Again,
    /// They kept changing: say so rather than show a result from old ones.
    GaveUp,
}

/// How many times `analyze` runs a use case whose settings keep changing while it runs.
const SETTINGS_RETRIES: u32 = 3;

const fn settled(then: u64, now: u64, tries: u32) -> Settled {
    if then == now {
        Settled::Done
    } else if tries >= SETTINGS_RETRIES {
        Settled::GaveUp
    } else {
        Settled::Again
    }
}

/// What an opening use case does with a run's result once `settled` has been asked.
#[derive(PartialEq, Eq, Debug)]
enum Step<T> {
    /// Show it.
    Show(T),
    /// Run again.
    Again,
    /// Say why it is not shown.
    Fail(String),
}

/// A run that failed on settings replaced meanwhile runs again too: the new ones may fix it.
fn step<T>(result: Res<T>, settled: Settled) -> Step<T> {
    match (settled, result) {
        (Settled::Again, _) => Step::Again,
        (Settled::GaveUp, _) => Step::Fail(GAVE_UP.into()),
        (Settled::Done, Ok(done)) => Step::Show(done),
        (Settled::Done, Err(e)) => Step::Fail(e),
    }
}

/// Why an opening use case is not shown when its settings kept changing.
const GAVE_UP: &str = "the project kept changing while this use case opened; open it again";

/// The error of a run a newer one replaced; the webview drops it without a word (`isSuperseded`).
const SUPERSEDED: &str = "superseded by a newer analysis";

/// Forgets what was made from the settings in use: what names label (`forget_named`) and the upkeep
/// checks (a check under way is not kept: the webview checks again).
fn forget_derived(state: &App) {
    forget_named(state);
    lock(&state.health).clear();
}

/// Forgets what names label: the caches across use cases (`forget_caches`) and the use case at an
/// earlier commit (reused by commit and use case alone). The upkeep checks read entries, not names.
fn forget_named(state: &App) {
    state.forget_caches();
    *lock(&state.earlier) = None;
}

/// What the watcher does once the settings were read again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AfterSettings {
    /// Nothing the settings hold changed.
    Nothing,
    /// The use case on screen runs again.
    Rerun,
    /// Only the groups changed: the analysis on screen is drawn again with them (`regroup`).
    Regroup,
}

/// What follows reading the settings again, `now` being what the read found.
const fn after_settings(now: Reread, failed_before: bool) -> AfterSettings {
    match (tell(now, failed_before), now) {
        (false, _) => AfterSettings::Nothing,
        (true, Reread::Regrouped) => AfterSettings::Regroup,
        (true, _) => AfterSettings::Rerun,
    }
}

/// Reads the project's settings again after a `.flowmap/*.toml` file changed, and says what
/// follows (`after_settings`): when they changed, they are replaced and the webview told. A file
/// that does not read keeps the settings in use, and the webview is told why. Nothing is done
/// when another folder was opened since the batch began.
fn reread(app: &AppHandle, root: &std::path::Path) -> AfterSettings {
    let state = app.state::<App>();
    let read = Project::open(root);
    let open = lock(&state.root);
    if !same_root(open.as_deref(), root) {
        return AfterSettings::Nothing;
    }
    let mut guard = lock(&state.project);
    let now = match &read {
        Err(_) => Reread::Failed,
        Ok(fresh) if guard.as_ref().is_some_and(|p| p.same_settings(fresh)) => Reread::Same,
        Ok(fresh) if guard.as_ref().is_some_and(|p| p.analyzes_alike(fresh)) => Reread::Regrouped,
        Ok(_) => Reread::Changed,
    };
    let failed_before = state.settings_failed.swap(now == Reread::Failed, Ordering::SeqCst);
    let fresh = match read {
        Ok(fresh) => fresh,
        Err(e) => {
            let problem = Some(format!("{e}; still using the settings read before"));
            drop(app.emit("flowmap://updated", Updated { tier: 0, millis: 0, problem, diagnostics: None, stale: false }));
            return AfterSettings::Nothing;
        }
    };
    let after = after_settings(now, failed_before);
    if after == AfterSettings::Nothing {
        return after;
    }
    if matches!(now, Reread::Changed | Reread::Regrouped) {
        *guard = Some(fresh);
        state.settings_epoch.fetch_add(1, Ordering::SeqCst);
    }
    let Some(p) = guard.as_ref() else {
        return AfterSettings::Nothing;
    };
    // A use case removed or renamed by hand is not run again; the webview picks another.
    let mut case = lock(&state.case);
    *case = still_shown(case.take(), |c| p.cases.contains_key(c));
    let opened = Opened { name: p.name.clone(), cases: p.summaries(), problem: None, last_case: case.clone() };
    drop(case);
    drop(guard);
    // The system view, the per-key reach and the earlier commit were made with the old settings.
    forget_derived(&state);
    drop(app.emit("flowmap://project", opened));
    drop(open);
    after
}

/// Redraws the use case on screen after `changes` and settings read again as `after`: when only the groups
/// changed, the analysis on screen is drawn again with them (`regroup`), else it runs again. Gives back what
/// `reanalyze` does.
pub(crate) fn redraw_after(app: &AppHandle, root: &std::path::Path, after: AfterSettings, changes: &FileChanges) -> bool {
    if after == AfterSettings::Regroup && changes.is_empty() && regroup(app, root) {
        return true;
    }
    reanalyze(app, root, changes)
}

/// Draws the analysis on screen again with the project's groups, which are all that changed, and tells the
/// webview to redraw. False when the use case should run instead: no analysis of a use case is on screen, or
/// the one on screen is a last good diagram kept over a file that does not parse (a run says so again).
fn regroup(app: &AppHandle, root: &std::path::Path) -> bool {
    let state = app.state::<App>();
    let started = std::time::Instant::now();
    let open = lock(&state.root);
    if !same_root(open.as_deref(), root) {
        return true;
    }
    if state.kept_stale.load(Ordering::SeqCst) {
        return false;
    }
    let Some(groups) = lock(&state.project).as_ref().map(|p| p.groups.clone()) else {
        return false;
    };
    let mut guard = lock(&state.analysis);
    let Some(analysis) = guard.as_mut() else {
        return false;
    };
    if !analysis.regroup(&groups) {
        return false;
    }
    let updated = Updated {
        tier: analysis.tier,
        millis: millis(started),
        problem: None,
        diagnostics: Some(analysis.model.diagnostics.clone()),
        stale: false,
    };
    drop(guard);
    drop(app.emit("flowmap://updated", updated));
    drop(open);
    true
}

/// Re-runs the use case on screen and sends `flowmap://updated`. Gives back whether an update will
/// redraw the diagram: this run's, when it stored a fresh analysis, or another's, when a use case
/// opening will run instead or a newer run took over. False when nothing runs, or this run failed
/// or kept the last good diagram: the caller then draws what it had.
fn reanalyze(app: &AppHandle, root: &std::path::Path, changes: &FileChanges) -> bool {
    let state = app.state::<App>();
    // The root checked, and the generation taken, under one lock: another folder opened since the
    // batch began has nothing of this run's, not even a newer generation to lose to it.
    let (case, generation, kept) = {
        let open = lock(&state.root);
        if !same_root(open.as_deref(), root) {
            return false;
        }
        let analyzing = lock(&state.analyzing);
        let shown = lock(&state.case).clone();
        let case = match rerun(shown, analyzing.is_some()) {
            Rerun::Skip => return false,
            Rerun::Defer => {
                state.settings_epoch.fetch_add(1, Ordering::SeqCst);
                return true;
            }
            Rerun::Case(case) => case,
        };
        let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Taken before the root lock goes: a folder opened next keeps the compiler it stores.
        let kept = lock(&state.compiler).take();
        drop(analyzing);
        drop(open);
        (case, generation, kept)
    };
    let started = std::time::Instant::now();
    let result = match job(&state, &case) {
        Ok(j) => {
            let (result, compiler) = run_job(j, tsc(app).as_deref(), kept, changes);
            // A newer run owns the slot: this one's compiler is dropped, and the check below drops its result.
            drop(store_compiler(&state, generation, compiler));
            result
        }
        Err(e) => Err(e),
    };
    // A newer run draws instead; another folder opened meanwhile has nothing to do with this run.
    let open = lock(&state.root);
    if state.generation.load(Ordering::SeqCst) != generation || !same_root(open.as_deref(), root) {
        return true;
    }
    let mut stored = false;
    let updated = match result {
        // A file mid-edit: keep the last good diagram, say where (design: Edge cases).
        Ok((analysis, tier)) if !analysis.model.diagnostics.broken.is_empty() && lock(&state.analysis).is_some() => {
            let d = analysis.model.diagnostics;
            let problem =
                d.broken.first().map(|b| format!("{}:{} does not parse ({}); showing the last good diagram", b.file, b.line, b.message));
            state.kept_stale.store(true, Ordering::SeqCst);
            Updated { tier, millis: millis(started), problem, diagnostics: Some(d), stale: true }
        }
        Ok((analysis, tier)) => {
            let d = analysis.model.diagnostics.clone();
            state.show(analysis, None);
            stored = true;
            Updated { tier, millis: millis(started), problem: None, stale: !d.broken.is_empty(), diagnostics: Some(d) }
        }
        Err(e) => Updated { tier: 0, millis: millis(started), problem: Some(e), diagnostics: None, stale: false },
    };
    drop(app.emit("flowmap://updated", updated));
    drop(open);
    stored
}

#[derive(Serialize, ts_rs::TS)]
struct Shown {
    open: Vec<String>,
    view: View,
}

/// The view after a rename, and the datum's label now, to keep tracing it.
#[derive(Serialize, ts_rs::TS)]
struct Renamed {
    shown: Shown,
    label: Option<String>,
}

/// A use case just started (design: Teaching Flowmap): its id, and the project as it reads now.
#[derive(Serialize, ts_rs::TS)]
struct Started {
    id: String,
    opened: Opened,
}

/// How many temporary names `write_atomic` tries before it gives up.
const TEMP_TRIES: u32 = 16;

/// Writes through a temporary file beside `path` and a rename, so a symlink at `path`
/// is replaced, never written through (design: Security). The temporary file is made new
/// (`create_new`: a path already there, a link too, is refused, never followed), under
/// another name when one is taken.
pub(crate) fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let pid = std::process::id();
    let mut taken = None;
    for n in 0..TEMP_TRIES {
        let tmp = if n == 0 { dir.join(format!(".{name}.flowmap-{pid}")) } else { dir.join(format!(".{name}.flowmap-{pid}-{n}")) };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => {
                taken = Some((tmp, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let Some((tmp, mut file)) = taken else {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("no free temporary name beside {name}")));
    };
    let written = file.write_all(text.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    written.and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        drop(std::fs::remove_file(&tmp));
    })
}

/// A use case the code seems to have (spec: Rule 6.13), for the webview to offer.
#[derive(Serialize, ts_rs::TS)]
struct SuggestedUseCase {
    id: String,
    title: String,
    entry: String,
    actor: String,
    site: Option<String>,
    /// `file:line` of what was found.
    at: String,
    /// The workspace package it is in, for grouping.
    package: Option<String>,
    /// The use case already added for it, by id: the row opens it rather than adding it.
    added: Option<String>,
}

/// One suggestion ranked (design: Teaching Flowmap): what it reaches, or why it did not run,
/// and how many of the `total` are done.
#[derive(Clone, Serialize, ts_rs::TS)]
struct Ranked {
    id: String,
    rank: Option<find::Rank>,
    error: Option<String>,
    #[ts(type = "number")]
    done: usize,
    #[ts(type = "number")]
    total: usize,
}

fn places(model: &Model, tree: &Tree, target: &CodeTarget, open: Vec<String>) -> Vec<String> {
    match target {
        CodeTarget::Box { id } => model.code_of(id).into_iter().collect(),
        CodeTarget::Line { asker, answerer } => {
            let set: BTreeSet<String> = open.into_iter().collect();
            let fold = |b: &str| tree.fold(b, &set);
            let mut v = model.calls_between(&fold, asker, answerer);
            // A line from an actor to the entry: the entry where it is written.
            if v.is_empty() && asker.starts_with("actor:") {
                v.extend(model.code_of(answerer));
            }
            v
        }
    }
}

/// A box, or the line between two boxes, to find in the code.
#[derive(Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum CodeTarget {
    Box { id: String },
    Line { asker: String, answerer: String },
}

#[derive(Serialize, ts_rs::TS)]
struct EditorChoice {
    chosen: String,
    /// Id and name of each.
    known: Vec<(String, String)>,
}

/// # Errors
///
/// If Tauri cannot start the app.
#[allow(clippy::exit, reason = "Tauri's event loop exits the process; whether the lint sees it varies by platform")]
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App::default())
        .setup(|app| {
            // In-app updates: the webview reaches them only through Flowmap's commands (`updates`).
            app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
            if let Ok(dir) = app.path().app_data_dir() {
                let store = Store::open(&dir.join("views.sqlite")).ok();
                *lock(&app.state::<App>().store) = store;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::startup,
            commands::open_project,
            commands::analyze,
            commands::toggle,
            commands::refresh,
            commands::save_view,
            commands::export_view,
            commands::datum_path,
            commands::rename,
            commands::suggest_use_cases,
            commands::add_use_cases,
            commands::draft_use_case,
            commands::start_use_case,
            commands::rename_use_case,
            commands::remove_use_case,
            commands::check_use_cases,
            commands::try_repair,
            commands::repoint_use_case,
            commands::decline_key_site,
            commands::try_suggestion,
            commands::stop_trying,
            commands::rank_suggestions,
            commands::stop_ranking,
            commands::system_view,
            commands::search,
            commands::reveal,
            commands::commits,
            commands::compare,
            commands::unknown_calls,
            commands::entry_toml,
            commands::preview_entry,
            commands::key_reach,
            commands::catalog_entries,
            commands::group_problems,
            commands::group_draft,
            commands::save_group,
            commands::remove_group,
            commands::remove_entry,
            commands::replace_entry,
            commands::provenance,
            commands::save_entry,
            commands::code_places,
            commands::open_code,
            commands::editors,
            commands::set_editor,
            commands::update_settings,
            commands::set_update_check,
            commands::check_update,
            commands::install_update
        ])
        .run(tauri::generate_context!())
}

#[cfg(test)]
mod bindings {
    //! `ui/src/bindings.ts` is generated from the Rust types the commands return, so the
    //! two sides cannot drift. `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings` rewrites it.
    use super::*;
    use flowmap_core::view as v;
    use ts_rs::{Config, TS};

    fn generate() -> String {
        let cfg = Config::default();
        let decls = [
            v::BoxKind::decl(&cfg),
            v::Verb::decl(&cfg),
            v::VisibleBox::decl(&cfg),
            v::Exchange::decl(&cfg),
            v::Note::decl(&cfg),
            v::Gap::decl(&cfg),
            v::Name::decl(&cfg),
            View::decl(&cfg),
            v::Path::decl(&cfg),
            v::HitKind::decl(&cfg),
            flowmap_core::compare::Change::decl(&cfg),
            flowmap_core::compare::BoxChange::decl(&cfg),
            flowmap_core::compare::ExchangeChange::decl(&cfg),
            flowmap_core::compare::Comparison::decl(&cfg),
            flowmap_core::unknown::Key::decl(&cfg),
            flowmap_core::unknown::Start::decl(&cfg),
            flowmap_core::unknown::UnknownCall::decl(&cfg),
            flowmap_core::catalog::Teach::decl(&cfg),
            teach::Preview::decl(&cfg),
            teach::Reach::decl(&cfg),
            flowmap_core::catalog::Hit::decl(&cfg),
            project::CatalogRow::decl(&cfg),
            teach::CatalogUse::decl(&cfg),
            teach::CatalogList::decl(&cfg),
            teach::Provenance::decl(&cfg),
            flowmap_core::history::Commit::decl(&cfg),
            CodeTarget::decl(&cfg),
            EditorChoice::decl(&cfg),
            v::Hit::decl(&cfg),
            UseCaseSummary::decl(&cfg),
            Opened::decl(&cfg),
            Analyzed::decl(&cfg),
            Shown::decl(&cfg),
            Renamed::decl(&cfg),
            start::StartFrom::decl(&cfg),
            flowmap_core::check::Health::decl(&cfg),
            flowmap_core::check::Candidate::decl(&cfg),
            upkeep::Repoint::decl(&cfg),
            start::Draft::decl(&cfg),
            Started::decl(&cfg),
            SuggestedUseCase::decl(&cfg),
            find::Rank::decl(&cfg),
            find::Toggle::decl(&cfg),
            Ranked::decl(&cfg),
            Updated::decl(&cfg),
            Diagnostics::decl(&cfg),
            flowmap_core::groups::GroupProblem::decl(&cfg),
            grouping::GroupDraft::decl(&cfg),
            grouping::DraftChild::decl(&cfg),
            grouping::DraftGroup::decl(&cfg),
            grouping::GroupEdit::decl(&cfg),
            flowmap_core::diagnostics::Broken::decl(&cfg),
            flowmap_core::diagnostics::Unresolved::decl(&cfg),
            flowmap_core::diagnostics::Stage::decl(&cfg),
            SavedView::decl(&cfg),
            flowmap_core::export::Placed::decl(&cfg),
            flowmap_core::export::Point::decl(&cfg),
            flowmap_core::export::Rect::decl(&cfg),
            flowmap_core::export::Line::decl(&cfg),
            updates::UpdateSettings::decl(&cfg),
            updates::UpdateOffer::decl(&cfg),
            updates::UpdateProgress::decl(&cfg),
        ];
        let mut out = String::from(
            "// Generated from the Rust types by `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings`.\n\
             // Do not edit by hand.\n",
        );
        for d in decls {
            out.push_str("\nexport ");
            out.push_str(&d);
            out.push('\n');
        }
        out
    }

    #[test]
    fn bindings_are_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src/bindings.ts");
        let want = generate();
        if std::env::var_os("FLOWMAP_BLESS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(have == want, "ui/src/bindings.ts is out of date: run FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings");
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn the_watcher_skips_what_gitignore_ignores() {
        let root = std::env::temp_dir().join(format!("flowmap-gi-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        for d in ["src/gen", "src/app", "out", "node_modules/x"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join(".gitignore"), "/out\n*.log\n").unwrap();
        std::fs::write(root.join("src/.gitignore"), "gen/\n").unwrap();
        let (dirs, ignores) = folders(&root);
        let rel: Vec<String> = dirs.iter().map(|d| d.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert!(rel.contains(&"src/app".to_owned()), "{rel:?}");
        assert!(!rel.iter().any(|r| r == "out" || r == "src/gen" || r.starts_with("node_modules")), "{rel:?}");
        assert!(ignored(&ignores, &root.join("src/app/debug.log")));
        assert!(ignored(&ignores, &root.join("src/gen/a.ts")));
        assert!(!ignored(&ignores, &root.join("src/app/a.ts")));
        drop(std::fs::remove_dir_all(&root));
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{AsyncMutex, AtomicU64, Cache, Mutex, Ordering, cached, kept, lock};

    #[test]
    fn a_value_worked_out_before_a_forget_is_dropped() {
        let mut c: Cache<u8> = Cache::default();
        let started = c.get().unwrap_err();
        c.forget();
        assert!(!c.put(started, 1));
        assert_eq!(c.get(), Err(1));
        assert!(c.put(1, 2));
        assert_eq!(c.get(), Ok(2));
        c.forget();
        assert_eq!(c.get(), Err(2));
    }

    #[test]
    fn work_a_forget_made_old_while_it_ran_is_done_again() {
        let (cache, gate, runs) = (Mutex::new(Cache::<u64>::default()), AsyncMutex::new(()), AtomicU64::new(0));
        let work = || async {
            let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
            if run == 1 {
                lock(&cache).forget();
            }
            Ok(run)
        };
        let got = tauri::async_runtime::block_on(kept(&cache, &gate, work));
        assert_eq!(got, Ok((2, 1)), "the value made before the forget was handed out");
        assert_eq!(lock(&cache).get(), Ok(2));
    }

    #[test]
    fn a_caller_arriving_while_the_work_runs_waits_for_it_and_takes_its_value() {
        let shared = std::sync::Arc::new((Mutex::new(Cache::<u32>::default()), AsyncMutex::new(()), AtomicU64::new(0)));
        let call = || {
            let s = std::sync::Arc::clone(&shared);
            tauri::async_runtime::spawn(async move {
                cached(&s.0, &s.1, || async {
                    s.2.fetch_add(1, Ordering::SeqCst);
                    let slow = || std::thread::sleep(std::time::Duration::from_millis(150));
                    tauri::async_runtime::spawn_blocking(slow).await.map_err(|e| e.to_string())?;
                    Ok(7)
                })
                .await
            })
        };
        let (a, b) = (call(), call());
        let (a, b) = tauri::async_runtime::block_on(async { (a.await.unwrap(), b.await.unwrap()) });
        assert_eq!((a, b), (Ok(7), Ok(7)));
        assert_eq!(shared.2.load(Ordering::SeqCst), 1, "the second caller ran the work again");
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn opening_a_folder_supersedes_a_use_case_still_opening() {
        let root = std::env::temp_dir().join(format!("flowmap-reopen-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).unwrap();
        let state = App::default();
        let old = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&state.analyzing) = Some((old, "a".into()));
        drop(opened(&state, &root));
        // The old folder's open sees a newer generation, and the new folder's watcher runs at once.
        assert!(!keeps_compiler(old, state.generation.load(Ordering::SeqCst)));
        assert_eq!(*lock(&state.analyzing), None);
        drop(std::fs::remove_dir_all(&root));
    }

    #[test]
    fn a_batch_counts_only_for_the_project_open_now() {
        assert!(same_root(Some(Path::new("/p/a")), Path::new("/p/a")));
        assert!(!same_root(Some(Path::new("/p/b")), Path::new("/p/a")));
        assert!(!same_root(None, Path::new("/p/a")));
    }

    #[test]
    fn same_settings_after_a_failed_read_are_told_once() {
        assert!(tell(Reread::Changed, false));
        assert!(tell(Reread::Changed, true));
        assert!(!tell(Reread::Same, false));
        assert!(tell(Reread::Same, true));
        assert!(!tell(Reread::Failed, false));
        assert!(!tell(Reread::Failed, true));
    }

    #[test]
    fn only_groups_changing_draws_again_without_running() {
        assert_eq!(after_settings(Reread::Regrouped, false), AfterSettings::Regroup);
        assert_eq!(after_settings(Reread::Regrouped, true), AfterSettings::Regroup);
        assert_eq!(after_settings(Reread::Changed, false), AfterSettings::Rerun);
        assert_eq!(after_settings(Reread::Same, true), AfterSettings::Rerun);
        assert_eq!(after_settings(Reread::Same, false), AfterSettings::Nothing);
        assert_eq!(after_settings(Reread::Failed, true), AfterSettings::Nothing);
    }

    #[test]
    fn regrouping_an_analysis_draws_it_as_a_fresh_run_with_the_groups_would() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/groups/project");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSave", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&fixture.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        let groups = flowmap_core::groups::Groups::parse(&std::fs::read_to_string(fixture.join("groups.toml")).unwrap()).unwrap();
        let like: project::UseCase = serde_json::from_str(r#"{"source": "src", "entry": "app.ts#onSave", "actor": "Host"}"#).unwrap();
        let mut a = Analysis { model, tree: tree.clone(), tier: 1, src: fixture.join("src"), like: Some(like) };
        let before = a.model.trace_at(Level::Function).canonical();
        assert!(a.regroup(&groups));
        let fresh = Tree::grouped(&a.model.trace_at(Level::Function), "src", groups.for_source("src"));
        for open in [BTreeSet::new(), [".".to_owned()].into(), fresh.nodes.keys().cloned().collect()] {
            assert_eq!(flowmap_core::view::view(&a.model, &a.tree, &open), flowmap_core::view::view(&a.model, &fresh, &open));
        }
        assert!(a.tree.nodes.contains_key("group:.|persistence"));
        assert_eq!(a.model.trace_at(Level::Function).canonical(), before, "the analysis itself is kept");
        // With no groups left, the folders are the boxes again.
        assert!(a.regroup(&flowmap_core::groups::Groups::default()));
        assert_eq!(
            flowmap_core::view::view(&a.model, &a.tree, &[".".to_owned()].into()),
            flowmap_core::view::view(&a.model, &tree, &[".".to_owned()].into())
        );
        // A suggestion being tried has no use case to rebase the groups to: it runs instead.
        a.like = None;
        assert!(!a.regroup(&groups));
    }

    #[test]
    fn a_use_case_gone_from_the_settings_is_no_longer_shown() {
        let cases: BTreeSet<&str> = ["a", "b"].into_iter().collect();
        assert_eq!(still_shown(Some("a".into()), |c| cases.contains(c)), Some("a".into()));
        assert_eq!(still_shown(Some("gone".into()), |c| cases.contains(c)), None);
        assert_eq!(still_shown(None, |c| cases.contains(c)), None);
    }

    #[test]
    fn new_settings_forget_the_caches_and_the_earlier_commit() {
        let state = App::default();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        assert!(lock(&state.system).put(0, flowmap_core::view::view(&model, &tree, &BTreeSet::new())));
        assert!(lock(&state.across).put(0, Arc::new(Across { facts: Vec::new(), complete: true, cases: Vec::new() })));
        *lock(&state.earlier) =
            Some(Earlier { rev: "abcd".into(), case: "c".into(), then: Analysis { model, tree, tier: 1, src, like: None }, now: None });
        let health = flowmap_core::check::Health {
            id: "c".into(),
            entry: "app.ts#onSubmit".into(),
            site: None,
            problem: Some("app.ts is not in the folder".into()),
            candidates: Vec::new(),
            key_site: None,
        };
        let seq = lock(&state.health).begin();
        assert!(lock(&state.health).finish(seq, "/p", Some("/p"), vec![health]));
        let under_way = lock(&state.health).begin();
        forget_derived(&state);
        assert_eq!(lock(&state.system).get().map(drop), Err(1));
        assert_eq!(lock(&state.across).get().map(drop), Err(1));
        assert!(lock(&state.earlier).is_none());
        assert!(lock(&state.health).of(Some("/p"), "c").is_none());
        assert!(!lock(&state.health).finish(under_way, "/p", Some("/p"), Vec::new()));
    }

    #[test]
    fn a_new_name_forgets_the_caches_but_keeps_the_upkeep_checks() {
        let state = App::default();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        assert!(lock(&state.system).put(0, flowmap_core::view::view(&model, &tree, &BTreeSet::new())));
        assert!(lock(&state.across).put(0, Arc::new(Across { facts: Vec::new(), complete: true, cases: Vec::new() })));
        *lock(&state.earlier) =
            Some(Earlier { rev: "abcd".into(), case: "c".into(), then: Analysis { model, tree, tier: 1, src, like: None }, now: None });
        let health = flowmap_core::check::Health {
            id: "c".into(),
            entry: "app.ts#onSubmit".into(),
            site: None,
            problem: Some("app.ts is not in the folder".into()),
            candidates: Vec::new(),
            key_site: None,
        };
        let seq = lock(&state.health).begin();
        assert!(lock(&state.health).finish(seq, "/p", Some("/p"), vec![health]));
        forget_named(&state);
        assert_eq!(lock(&state.system).get().map(drop), Err(1));
        assert_eq!(lock(&state.across).get().map(drop), Err(1));
        assert!(lock(&state.earlier).is_none());
        assert!(lock(&state.health).of(Some("/p"), "c").is_some());
    }

    #[test]
    fn a_change_while_a_use_case_opens_is_left_to_it() {
        assert_eq!(rerun(Some("a".into()), true), Rerun::Defer);
        assert_eq!(rerun(None, true), Rerun::Defer);
        assert_eq!(rerun(Some("a".into()), false), Rerun::Case("a".into()));
        assert_eq!(rerun(None, false), Rerun::Skip);
    }

    #[test]
    fn a_run_keeps_its_compiler_only_while_it_is_the_newest() {
        assert!(keeps_compiler(3, 3));
        assert!(!keeps_compiler(3, 4));
    }

    #[test]
    fn only_the_newest_run_stores_a_compiler() {
        let state = App::default();
        let old = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(store_compiler(&state, old, None), Ok(()));
        supersede(&state);
        assert_eq!(store_compiler(&state, old, None), Err(SUPERSEDED.into()));
    }

    #[test]
    fn a_system_view_begun_before_the_project_is_replaced_is_not_kept() {
        let state = App::default();
        // As `system_view` begins: it reads the last project from here on.
        let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let epoch = state.settings_epoch.load(Ordering::SeqCst);
        assert!(lock(&state.system).put(0, flowmap_core::system::system(&[])));
        assert!(lock(&state.across).put(0, Arc::new(Across::default())));
        replace_project(&state, None);
        assert_eq!(lock(&state.system).get().map(drop), Err(1));
        // The reach and the system cases were worked out from the last project too.
        assert_eq!(lock(&state.across).get().map(drop), Err(1));
        // A walk of every use case begun before stores nothing.
        assert!(!lock(&state.across).put(0, Arc::new(Across::default())));
        assert!(!fresh(generation, state.generation.load(Ordering::SeqCst), epoch, state.settings_epoch.load(Ordering::SeqCst)));
    }

    #[test]
    fn a_system_view_is_kept_only_when_nothing_newer_began() {
        assert!(fresh(5, 5, 1, 1));
        assert!(!fresh(5, 6, 1, 1));
        assert!(!fresh(5, 5, 1, 2));
        assert!(!fresh(5, 6, 1, 2));
    }

    #[test]
    fn a_use_case_whose_settings_keep_changing_gives_up() {
        assert_eq!(settled(1, 1, 1), Settled::Done);
        assert_eq!(settled(1, 2, 1), Settled::Again);
        assert_eq!(settled(1, 2, 2), Settled::Again);
        assert_eq!(settled(1, 2, 3), Settled::GaveUp);
        assert_eq!(settled(1, 1, 3), Settled::Done);
    }

    #[test]
    fn a_run_that_failed_on_replaced_settings_runs_again() {
        assert_eq!(step::<u8>(Err("broken entry".into()), Settled::Again), Step::Again);
        assert_eq!(step::<u8>(Err("broken entry".into()), Settled::Done), Step::Fail("broken entry".into()));
        assert_eq!(step::<u8>(Err("broken entry".into()), Settled::GaveUp), Step::Fail(GAVE_UP.into()));
        assert_eq!(step(Ok(1), Settled::Done), Step::Show(1));
        assert_eq!(step(Ok(1), Settled::Again), Step::Again);
        assert_eq!(step(Ok(1), Settled::GaveUp), Step::Fail(GAVE_UP.into()));
    }

    #[test]
    fn the_settings_folder_itself_is_a_settings_event() {
        let root = Path::new("/p/a");
        assert!(settings_event(root, &root.join(".flowmap")));
        assert!(settings_event(root, &root.join(".flowmap/catalog.toml")));
        assert!(!settings_event(root, &root.join(".flowmap/notes.txt")));
        assert!(!settings_event(root, &root.join("src")));
        assert!(!settings_event(root, Path::new("/p/b/.flowmap")));
    }

    #[cfg(unix)]
    #[test]
    fn write_atomic_never_writes_through_a_link_at_its_temporary_path() {
        let root = std::env::temp_dir().join(format!("flowmap-atomic-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(root.join("project")).unwrap();
        let outside = root.join("outside.txt");
        std::fs::write(&outside, "keep").unwrap();
        let target = root.join("project/catalog.toml");
        let first_tmp = root.join(format!("project/.catalog.toml.flowmap-{}", std::process::id()));
        std::os::unix::fs::symlink(&outside, &first_tmp).unwrap();
        write_atomic(&target, "new text").unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new text");
        assert!(!std::fs::symlink_metadata(&target).unwrap().file_type().is_symlink());
        drop(std::fs::remove_dir_all(&root));
    }

    #[test]
    fn the_settings_folder_is_watched_even_when_gitignored() {
        let root = std::env::temp_dir().join(format!("flowmap-wanted-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(root.join(".flowmap")).unwrap();
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::fs::write(root.join(".gitignore"), ".flowmap/\n/out\n").unwrap();
        let (_, ignores) = folders(&root);
        assert!(wanted(&ignores, &root, &root.join(".flowmap")));
        assert!(wanted(&ignores, &root, &root.join(".flowmap/catalog.toml")));
        assert!(!wanted(&ignores, &root, &root.join("out")));
        assert!(wanted(&ignores, &root, &root.join("a.ts")));
        drop(std::fs::remove_dir_all(&root));
    }
}
