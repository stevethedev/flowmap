//! Flowmap's Tauri shell: a thin wrapper that exposes flowmap-core to the webview
//! (design: Process split). Rust owns the truth; the webview owns presentation.
//!
//! Commands take box ids and use-case ids, never paths. The only path comes from the
//! native folder picker, which runs here, not in the webview.

mod editor;
mod project;
mod store;

use flowmap_core::diagnostics::Diagnostics;
use flowmap_core::flow::Model;
use flowmap_core::tsgo::FileChanges;
use flowmap_core::view::{self, Path as DatumPath, Tree, View};
use flowmap_core::{Level, Options, Tier};
use project::{Project, UseCaseSummary};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use store::{SavedView, Store};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
struct App {
    project: Mutex<Option<Project>>,
    analysis: Mutex<Option<Analysis>>,
    /// The use case on screen, for re-analysis when its sources change.
    case: Mutex<Option<String>>,
    /// Bumped by every analysis; a run whose number is no longer current is dropped
    /// (design: Concurrency).
    generation: AtomicU64,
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
    /// The system view, until a file in the project or its use cases change.
    system: Mutex<Option<View>>,
    /// The use case at an earlier commit, and now at the same tier, for comparing them
    /// (design: Comparing commits).
    earlier: Mutex<Option<Earlier>>,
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
    tsgo: flowmap_core::tsgo::Tsgo,
}

impl App {
    /// Runs `f` on the store, ignoring failures: view state is a convenience.
    fn with_store<T>(&self, f: impl FnOnce(&Store) -> rusqlite::Result<T>) -> Option<T> {
        self.store.lock().unwrap().as_ref().and_then(|s| f(s).ok())
    }

    fn root(&self) -> Option<String> {
        let p = self.project.lock().unwrap();
        p.as_ref().map(|p| p.root.to_string_lossy().into_owned())
    }
}

/// What one analysis needs, read from the project.
struct Job {
    src: PathBuf,
    tsconfig: Option<PathBuf>,
    entry: flowmap_core::Entry,
    name: String,
    catalog: flowmap_core::catalog::Catalog,
    names: flowmap_core::flow::Names,
}

struct Analysis {
    model: Model,
    tree: Tree,
    tier: u8,
}

#[derive(Serialize, ts_rs::TS)]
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
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|d| d.join("tsc").join(exe))
        .filter(|p| p.is_file());
    bundled.or_else(|| {
        flowmap_core::tsgo::dev_binary(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
    })
}

fn opened(state: &App, root: &std::path::Path) -> Opened {
    *state.analysis.lock().unwrap() = None;
    *state.root.lock().unwrap() = root.canonicalize().ok();
    state.suggestions.lock().unwrap().clear();
    *state.system.lock().unwrap() = None;
    *state.earlier.lock().unwrap() = None;
    match Project::open(root) {
        Ok(p) => {
            let key = p.root.to_string_lossy().into_owned();
            state.with_store(|s| s.opened(&key));
            let last_case = state
                .with_store(|s| s.last_case(&key))
                .flatten()
                .filter(|c| p.cases.contains_key(c));
            let o = Opened {
                name: p.name.clone(),
                cases: p.summaries(),
                problem: None,
                last_case,
            };
            *state.project.lock().unwrap() = Some(p);
            o
        }
        Err(e) => {
            *state.project.lock().unwrap() = None;
            Opened {
                name: root
                    .file_name()
                    .map_or("folder".into(), |n| n.to_string_lossy().into_owned()),
                cases: Vec::new(),
                problem: Some(e.to_string()),
                last_case: None,
            }
        }
    }
}

/// The folder named on the command line (`flowmap-app <folder>`), else the project
/// open last time, if any.
#[tauri::command]
fn startup(state: State<'_, App>) -> Option<Opened> {
    let root = std::env::args_os().nth(1).map(PathBuf::from).or_else(|| {
        state
            .with_store(Store::last_project)
            .flatten()
            .map(PathBuf::from)
    })?;
    Some(opened(&state, &root))
}

/// Asks for a folder with the native picker and reads its use cases.
#[tauri::command]
async fn open_project(app: AppHandle, state: State<'_, App>) -> Res<Option<Opened>> {
    let Some(picked) = app.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let root = picked.into_path().map_err(|e| e.to_string())?;
    Ok(Some(opened(&state, &root)))
}

fn job(state: &App, case: &str) -> Res<Job> {
    let guard = state.project.lock().unwrap();
    let p = guard.as_ref().ok_or("no project is open")?;
    let c = p.cases.get(case).ok_or("no such use case")?;
    let src = p.inside(&c.source).map_err(|e| e.to_string())?;
    let tsconfig = match &c.tsconfig {
        Some(t) => Some(p.inside(t).map_err(|e| e.to_string())?),
        None => None,
    };
    let name = src
        .file_name()
        .map_or(p.name.clone(), |n| n.to_string_lossy().into_owned());
    Ok(Job {
        src,
        tsconfig,
        entry: c.entry.clone(),
        name,
        catalog: p.catalog.clone(),
        names: p.names.get(case).cloned().unwrap_or_default(),
    })
}

/// Runs one analysis; Tier 2 when the compiler and a tsconfig are at hand, else Tier 1.
/// `kept` is a compiler from an earlier run, told about `changes` first; the one to keep
/// for the next run comes back.
fn run_job(
    job: Job,
    tsc: Option<PathBuf>,
    kept: Option<Compiler>,
    changes: &FileChanges,
) -> (Res<(Analysis, u8)>, Option<Compiler>) {
    let tier = if tsc.is_some() && job.tsconfig.is_some() {
        Tier::Two
    } else {
        Tier::One
    };
    let opts = Options {
        tsconfig: job.tsconfig.clone(),
        tsc: tsc.clone(),
        catalog: job.catalog,
        names: job.names,
        ..Options::new(tier, Level::Function)
    };
    // The kept compiler if it is for this project, updated; else the analysis starts a new
    // one alongside parsing. A changed tsconfig or package.json can change how every
    // import resolves, so it starts afresh (design: Live updates).
    let target = match (tier, &tsc, &job.tsconfig) {
        (Tier::Two, Some(tsc), Some(tsconfig)) => Some((tsc.clone(), tsconfig.clone())),
        _ => None,
    };
    let mut slot = target.as_ref().and_then(|(tsc, tsconfig)| {
        kept.filter(|c| &c.tsc == tsc && &c.tsconfig == tsconfig && !changes.touches_config())
            .and_then(|mut c| (changes.is_empty() || c.tsgo.update(changes).is_ok()).then_some(c))
            .map(|c| c.tsgo)
    });
    let model = flowmap_core::analyze_keeping(&job.src, &job.entry, &opts, &mut slot);
    let compiler = target.zip(slot).map(|((tsc, tsconfig), tsgo)| Compiler {
        tsc,
        tsconfig,
        tsgo,
    });
    let model = match model {
        Ok(m) => m,
        // A compiler that failed is dropped; after any other failure (code mid-edit, a
        // site that moved) it is still good for the next save.
        Err(e @ flowmap_core::AnalyzeError::Tier2(_)) => return (Err(e.to_string()), None),
        Err(e) => return (Err(e.to_string()), compiler),
    };
    let tree = Tree::from_trace(&model.trace_at(Level::Function), &job.name);
    let tier = if tier == Tier::Two { 2 } else { 1 };
    (Ok((Analysis { model, tree, tier }, tier)), compiler)
}

fn millis(started: std::time::Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// Analyzes one use case of the open project and returns its top view. From then on,
/// a change to its sources re-analyzes it (see `watch`).
#[tauri::command]
async fn analyze(app: AppHandle, state: State<'_, App>, case: String) -> Res<Analyzed> {
    let job = job(&state, &case)?;
    let tsc = tsc(&app);
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let started = std::time::Instant::now();
    // Opening a use case starts the compiler afresh: files outside the watched folder
    // may have changed since the last one.
    *state.compiler.lock().unwrap() = None;
    let (result, compiler) = tauri::async_runtime::spawn_blocking(move || {
        run_job(job, tsc, None, &FileChanges::default())
    })
    .await
    .map_err(|e| e.to_string())?;
    *state.compiler.lock().unwrap() = compiler;
    let (analysis, tier) = result?;
    if state.generation.load(Ordering::SeqCst) != generation {
        return Err("superseded by a newer analysis".into());
    }
    // Where this use case was left; else the top level: the actors and the system as
    // one box (design: Core view). Boxes that no longer exist are dropped.
    let root = state.root().unwrap_or_default();
    state.with_store(|s| s.set_last_case(&root, &case));
    let saved = state.with_store(|s| s.view(&root, &case)).flatten();
    let open: BTreeSet<String> = saved
        .iter()
        .flat_map(|v| v.open.iter().cloned())
        .filter(|o| analysis.tree.nodes.contains_key(o))
        .collect();
    let v = view::view(&analysis.model, &analysis.tree, &open);
    let diagnostics = analysis.model.diagnostics.clone();
    *state.analysis.lock().unwrap() = Some(analysis);
    *state.case.lock().unwrap() = Some(case);
    // The whole project: the compiler reads files outside the use case's source folder
    // (other packages, tsconfig), and must hear when they change.
    watch(&app, &state, std::path::Path::new(&root));
    Ok(Analyzed {
        tier,
        millis: millis(started),
        open: open.into_iter().collect(),
        view: v,
        saved,
        diagnostics,
    })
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
/// changes, once the changes have been quiet for a moment. Each folder is watched on its
/// own, skipping dependencies and build output: a recursive watch on Linux would take one
/// inotify watch per folder of `node_modules` (11,000 on excalidraw, against 150).
fn watch(app: &AppHandle, state: &App, root: &std::path::Path) {
    use notify::Watcher;
    let (tx, rx) = std::sync::mpsc::channel::<notify::Event>();
    let (dirs, ignores) = folders(root);
    let ignores = std::sync::Arc::new(ignores);
    let kept = ignores.clone();
    let handler = move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && ev.paths.iter().any(|p| watched(p) && !ignored(&kept, p))
        {
            let _ = tx.send(ev);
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
            let _ = paths.add(dir, notify::RecursiveMode::NonRecursive);
        }
        let _ = paths.commit();
    }
    // Replacing the watcher drops the old one, whose channel then closes its thread.
    *state.watcher.lock().unwrap() = Some(watcher);
    let app = app.clone();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let mut changes = FileChanges::default();
            note(&app, &mut changes, first);
            while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
                note(&app, &mut changes, ev);
            }
            if !changes.is_empty() {
                // Any change can change any use case: the system view is made again.
                *app.state::<App>().system.lock().unwrap() = None;
                reanalyze(&app, &changes);
            }
        }
    });
}

/// Whether a watcher event's path matters: a source file, or a folder that may hold some.
fn watched(p: &std::path::Path) -> bool {
    flowmap_core::tsgo::is_source(p) || p.extension().is_none()
}

/// `root` and the folders under it, without skipped folders, folders a `.gitignore`
/// ignores, or symlinks; and the `.gitignore` files found on the way (design: Live
/// updates, Filter). A `.gitignore` is read as data: a plain file of at most 1 MB.
fn folders(root: &std::path::Path) -> (Vec<PathBuf>, Vec<ignore::gitignore::Gitignore>) {
    let mut out = vec![root.to_path_buf()];
    let mut ignores = Vec::new();
    let mut i = 0;
    while i < out.len() {
        let dir = out[i].clone();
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
                    && !name.to_str().is_none_or(flowmap_core::tsgo::skipped_dir)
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
    ignores
        .iter()
        .any(|gi| p.starts_with(gi.path()) && gi.matched_path_or_any_parents(p, is_dir).is_ignore())
}

/// Adds a watcher event's source files to `changes`, as the compiler names them: real
/// paths, without symlinks in the folders above. A new folder is watched too, and the
/// source files already in it count as created.
fn note(app: &AppHandle, changes: &mut FileChanges, ev: notify::Event) {
    use notify::{EventKind, Watcher};
    let mut paths = Vec::new();
    for p in ev.paths {
        let is_dir = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
        let skipped = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_none_or(flowmap_core::tsgo::skipped_dir);
        if is_dir && matches!(ev.kind, EventKind::Create(_)) && !skipped {
            let state = app.state::<App>();
            let mut guard = state.watcher.lock().unwrap();
            for dir in folders(&p).0 {
                if let Some(w) = guard.as_mut() {
                    let _ = w.watch(&dir, notify::RecursiveMode::NonRecursive);
                }
                for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    paths.push((f.path(), true));
                }
            }
        } else {
            paths.push((p, false));
        }
    }
    for (p, inside_new) in paths
        .into_iter()
        .filter(|(p, _)| flowmap_core::tsgo::is_source(p))
    {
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
}

fn reanalyze(app: &AppHandle, changes: &FileChanges) {
    let state = app.state::<App>();
    let Some(case) = state.case.lock().unwrap().clone() else {
        return;
    };
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let started = std::time::Instant::now();
    let kept = state.compiler.lock().unwrap().take();
    let result = match job(&state, &case) {
        Ok(j) => {
            let (result, compiler) = run_job(j, tsc(app), kept, changes);
            *state.compiler.lock().unwrap() = compiler;
            result
        }
        Err(e) => Err(e),
    };
    if state.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let updated = match result {
        // A file mid-edit: keep the last good diagram, say where (design: Edge cases).
        Ok((analysis, tier))
            if !analysis.model.diagnostics.broken.is_empty()
                && state.analysis.lock().unwrap().is_some() =>
        {
            let d = analysis.model.diagnostics.clone();
            let b = &d.broken[0];
            Updated {
                tier,
                millis: millis(started),
                problem: Some(format!(
                    "{}:{} does not parse ({}); showing the last good diagram",
                    b.file, b.line, b.message
                )),
                diagnostics: Some(d),
                stale: true,
            }
        }
        Ok((analysis, tier)) => {
            let d = analysis.model.diagnostics.clone();
            *state.analysis.lock().unwrap() = Some(analysis);
            Updated {
                tier,
                millis: millis(started),
                problem: None,
                stale: !d.broken.is_empty(),
                diagnostics: Some(d),
            }
        }
        Err(e) => Updated {
            tier: 0,
            millis: millis(started),
            problem: Some(e),
            diagnostics: None,
            stale: false,
        },
    };
    let _ = app.emit("flowmap://updated", updated);
}

/// The view of the current analysis for the webview's open boxes, after an update.
/// Boxes that no longer exist are dropped from the set.
#[tauri::command]
fn refresh(state: State<'_, App>, open: Vec<String>) -> Res<Shown> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let set: BTreeSet<String> = open
        .into_iter()
        .filter(|o| a.tree.nodes.contains_key(o))
        .collect();
    Ok(Shown {
        view: view::view(&a.model, &a.tree, &set),
        open: set.into_iter().collect(),
    })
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

/// The view after opening or closing one box. `open` is the webview's current set.
#[tauri::command]
fn toggle(state: State<'_, App>, open: Vec<String>, id: String, opening: bool) -> Res<Shown> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let mut set: BTreeSet<String> = open
        .into_iter()
        .filter(|o| a.tree.nodes.contains_key(o))
        .collect();
    if opening {
        a.tree.open(&mut set, &id);
    } else {
        a.tree.close(&mut set, &id);
    }
    Ok(Shown {
        view: view::view(&a.model, &a.tree, &set),
        open: set.into_iter().collect(),
    })
}

/// Remembers the view on screen for the current use case. The webview calls it after
/// opening or closing a box and when the camera comes to rest.
#[tauri::command]
fn save_view(state: State<'_, App>, view: SavedView) -> Res<()> {
    let root = state.root().ok_or("no project is open")?;
    let case = state
        .case
        .lock()
        .unwrap()
        .clone()
        .ok_or("nothing is analyzed")?;
    state.with_store(|s| s.save_view(&root, &case, &view));
    Ok(())
}

/// Exports the view on screen (design: Notation and export). Rust asks where to save
/// with the native dialog; the webview sends only the format, its open boxes and, for
/// SVG, where it drew each box and label. Returns the saved file's name, or nothing if
/// the person cancelled.
#[tauri::command]
async fn export_view(
    app: AppHandle,
    state: State<'_, App>,
    format: String,
    open: Vec<String>,
    boxes: Vec<flowmap_core::export::Placed>,
    labels: Vec<flowmap_core::export::LabelAt>,
) -> Res<Option<String>> {
    let (text, case) = {
        let guard = state.analysis.lock().unwrap();
        let a = guard.as_ref().ok_or("nothing is analyzed")?;
        let set: BTreeSet<String> = open
            .into_iter()
            .filter(|o| a.tree.nodes.contains_key(o))
            .collect();
        let v = view::view(&a.model, &a.tree, &set);
        let case = state
            .case
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "view".into());
        let text = match format.as_str() {
            "mermaid" => flowmap_core::export::markdown(&v, &case),
            "svg" => flowmap_core::export::svg(&v, &boxes, &labels),
            "json" => flowmap_core::export::json(&v),
            _ => return Err(format!("unknown export format `{format}`")),
        };
        (text, case)
    };
    let (ext, label) = match format.as_str() {
        "mermaid" => ("md", "Markdown with Mermaid"),
        "svg" => ("svg", "SVG image"),
        _ => ("json", "JSON"),
    };
    let safe: String = case
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let Some(picked) = app
        .dialog()
        .file()
        .set_file_name(format!("{safe}.{ext}"))
        .add_filter(label, &[ext])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    write_atomic(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// Writes through a temporary file beside `path` and a rename, so a symlink at `path`
/// is replaced, never written through (design: Security).
pub(crate) fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.flowmap-{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Names a datum on every line (spec: Rule 2.11), or gives it back its code's name when
/// `name` is empty. The name is saved in `.flowmap/names.toml` under the box and local
/// name that pick it out, so it holds after the code changes. Returns the view again.
#[tauri::command]
fn rename(state: State<'_, App>, open: Vec<String>, datum: String, name: String) -> Res<Renamed> {
    let name = name.trim();
    if !name.is_empty() && !flowmap_core::flow::valid_name(name) {
        return Err(format!(
            "`{name}` can't be a name: use letters, digits, _, $ or ., not starting with a digit"
        ));
    }
    let case = state
        .case
        .lock()
        .unwrap()
        .clone()
        .ok_or("nothing is analyzed")?;
    let mut guard = state.analysis.lock().unwrap();
    let a = guard.as_mut().ok_or("nothing is analyzed")?;
    let (key, others) = a.model.name_key(&datum).ok_or_else(|| {
        format!(
            "`{datum}` has no name of its own in any box, so a new name could not find it again"
        )
    })?;
    let names = {
        let mut p = state.project.lock().unwrap();
        let p = p.as_mut().ok_or("no project is open")?;
        p.set_name(&case, &key, &others, (!name.is_empty()).then_some(name))
            .map_err(|e| e.to_string())?;
        p.names.get(&case).cloned().unwrap_or_default()
    };
    a.model.rename(&names);
    *state.system.lock().unwrap() = None;
    *state.earlier.lock().unwrap() = None;
    let set: BTreeSet<String> = open
        .into_iter()
        .filter(|o| a.tree.nodes.contains_key(o))
        .collect();
    Ok(Renamed {
        label: a.model.label_of(&key),
        shown: Shown {
            view: view::view(&a.model, &a.tree, &set),
            open: set.into_iter().collect(),
        },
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
}

/// Finds use cases in the open folder by reading its code. Nothing is run or analyzed.
#[tauri::command]
async fn suggest_use_cases(state: State<'_, App>) -> Res<Vec<SuggestedUseCase>> {
    let root = state
        .root
        .lock()
        .unwrap()
        .clone()
        .ok_or("no folder is open")?;
    let found = tauri::async_runtime::spawn_blocking(move || flowmap_core::suggest::suggest(&root))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let known: BTreeSet<String> = state
        .project
        .lock()
        .unwrap()
        .as_ref()
        .map(|p| {
            p.cases
                .values()
                .map(|c| format!("{}|{:?}", c.entry.entry, c.entry.site))
                .collect()
        })
        .unwrap_or_default();
    let found: Vec<_> = found
        .into_iter()
        .filter(|s| !known.contains(&format!("{}|{:?}", s.entry.entry, s.entry.site)))
        .collect();
    let out = found
        .iter()
        .map(|s| SuggestedUseCase {
            id: s.id.clone(),
            title: s.title.clone(),
            entry: s.entry.entry.clone(),
            actor: s.entry.actor.clone(),
            site: s.entry.site.clone(),
            at: s.at.clone(),
        })
        .collect();
    *state.suggestions.lock().unwrap() = found;
    Ok(out)
}

/// Adds a suggested use case to `.flowmap/use-cases.toml`, by id, and opens the project
/// again with it.
#[tauri::command]
fn add_use_case(state: State<'_, App>, id: String) -> Res<Opened> {
    let root = state
        .root
        .lock()
        .unwrap()
        .clone()
        .ok_or("no folder is open")?;
    let s = state
        .suggestions
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or("no such suggestion")?;
    project::append_use_case(&root, &s.id, &s.to_toml(".")).map_err(|e| e.to_string())?;
    let o = opened(&state, &root);
    Ok(o)
}

/// The system view (design: System view): every use case analyzed at Tier 1, joined by the
/// actors they share, each use case a box the webview opens as its own diagram. The use case
/// on screen is cleared, so saving the view and re-analysis leave the use cases alone.
#[tauri::command]
async fn system_view(app: AppHandle, state: State<'_, App>) -> Res<Shown> {
    state.generation.fetch_add(1, Ordering::SeqCst);
    *state.case.lock().unwrap() = None;
    if let Some(v) = state.system.lock().unwrap().clone() {
        return Ok(Shown {
            view: v,
            open: Vec::new(),
        });
    }
    let jobs: Vec<(String, String, Job)> = {
        let guard = state.project.lock().unwrap();
        let p = guard.as_ref().ok_or("no project is open")?;
        let summaries = p.summaries();
        drop(guard);
        summaries
            .into_iter()
            .map(|c| job(&state, &c.id).map(|j| (c.id.clone(), c.title.clone(), j)))
            .collect::<Res<_>>()?
    };
    let cases = tauri::async_runtime::spawn_blocking(move || {
        // Use cases that read the same folder share one parse (`analyze_many`).
        let mut by_src: std::collections::BTreeMap<PathBuf, Vec<usize>> = Default::default();
        for (i, (_, _, j)) in jobs.iter().enumerate() {
            by_src.entry(j.src.clone()).or_default().push(i);
        }
        let mut touches: Vec<Vec<flowmap_core::flow::Touch>> =
            jobs.iter().map(|_| Vec::new()).collect();
        for (src, idx) in by_src {
            let catalog = jobs[idx[0]].2.catalog.clone();
            let cases: Vec<_> = idx
                .iter()
                .map(|i| (jobs[*i].2.entry.clone(), jobs[*i].2.names.clone()))
                .collect();
            // One failing use case is shown without its exchanges, not as an error.
            if let Ok(models) = flowmap_core::analyze_many(&src, &cases, &catalog) {
                for (i, m) in idx.iter().zip(models) {
                    if let Ok(m) = m {
                        touches[*i] = m.touches();
                    }
                }
            }
        }
        jobs.into_iter()
            .zip(touches)
            .map(|((id, title, _), touches)| flowmap_core::system::Case { id, title, touches })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    let view = flowmap_core::system::system(&cases);
    *state.system.lock().unwrap() = Some(view.clone());
    // Opened before any use case: watch the project, so a change makes the view again.
    if state.watcher.lock().unwrap().is_none()
        && let Some(root) = state.root()
    {
        watch(&app, &state, std::path::Path::new(&root));
    }
    Ok(Shown {
        view,
        open: Vec::new(),
    })
}

/// Where in the code a box or a line is: a box where it is written, a line each call it
/// stands for, `rel:line` within the use case's source folder.
#[tauri::command]
fn code_places(state: State<'_, App>, target: CodeTarget, open: Vec<String>) -> Res<Vec<String>> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    Ok(places(a, &target, open))
}

fn places(a: &Analysis, target: &CodeTarget, open: Vec<String>) -> Vec<String> {
    match target {
        CodeTarget::Box { id } => a.model.code_of(id).into_iter().collect(),
        CodeTarget::Line { asker, answerer } => {
            let set: BTreeSet<String> = open.into_iter().collect();
            let fold = |b: &str| Tree::fold(b, &set);
            let mut v = a.model.calls_between(&fold, asker, answerer);
            // A line from an actor to the entry: the entry where it is written.
            if v.is_empty() && asker.starts_with("actor:") {
                v.extend(a.model.code_of(answerer));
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

/// Opens the `nth` place of `target` in the chosen editor. The path is found again here,
/// from the analysis, and must be a file inside the source folder reached through no link.
#[tauri::command]
fn open_code(state: State<'_, App>, target: CodeTarget, open: Vec<String>, nth: usize) -> Res<()> {
    let place = {
        let guard = state.analysis.lock().unwrap();
        let a = guard.as_ref().ok_or("nothing is analyzed")?;
        places(a, &target, open)
            .into_iter()
            .nth(nth)
            .ok_or("that is not in the code")?
    };
    let (rel, line) = place.rsplit_once(':').ok_or("no line")?;
    let line: u32 = line.parse().map_err(|_| "no line")?;
    let case = state
        .case
        .lock()
        .unwrap()
        .clone()
        .ok_or("no use case is shown")?;
    let j = job(&state, &case)?;
    let path = editor::inside(&j.src, rel)?;
    let chosen = state
        .with_store(|s| s.setting("editor"))
        .flatten()
        .filter(|e| editor::known(e))
        .unwrap_or_else(|| "vscode".into());
    editor::open(&editor::target(&chosen, &path, line)?)
}

/// The editor code opens in, and the ones Flowmap knows.
#[tauri::command]
fn editors(state: State<'_, App>) -> EditorChoice {
    EditorChoice {
        chosen: state
            .with_store(|s| s.setting("editor"))
            .flatten()
            .filter(|e| editor::known(e))
            .unwrap_or_else(|| "vscode".into()),
        known: editor::EDITORS
            .iter()
            .map(|(id, label)| (id.to_string(), label.to_string()))
            .collect(),
    }
}

#[derive(Serialize, ts_rs::TS)]
struct EditorChoice {
    chosen: String,
    /// Id and name of each.
    known: Vec<(String, String)>,
}

#[tauri::command]
fn set_editor(state: State<'_, App>, editor: String) -> Res<()> {
    if !editor::known(&editor) {
        return Err(format!("unknown editor {editor}"));
    }
    state
        .with_store(|s| s.set_setting("editor", &editor))
        .ok_or_else(|| "the setting could not be saved".to_string())
}

/// The commits of the open folder's repository, newest first, from the one checked out.
#[tauri::command]
fn commits(state: State<'_, App>) -> Res<Vec<flowmap_core::history::Commit>> {
    let root = state.root().ok_or("no project is open")?;
    flowmap_core::history::commits(std::path::Path::new(&root), 40).map_err(|e| e.to_string())
}

/// What differs in the use case on screen since commit `rev`, for the boxes in `open`
/// (design: Comparing commits). Both sides are read at Tier 1, since no compiler reads an
/// earlier commit.
#[tauri::command]
async fn compare(
    state: State<'_, App>,
    rev: String,
    open: Vec<String>,
) -> Res<flowmap_core::compare::Comparison> {
    // A commit id, never a name the repository could define.
    if !(4..=64).contains(&rev.len()) || !rev.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("not a commit id: {rev}"));
    }
    let case = state
        .case
        .lock()
        .unwrap()
        .clone()
        .ok_or("no use case is shown")?;
    let generation = state.generation.load(Ordering::SeqCst);
    let have = {
        let e = state.earlier.lock().unwrap();
        e.as_ref().map(|e| {
            (
                e.rev == rev && e.case == case,
                e.now.as_ref().is_some_and(|(g, _)| *g == generation),
            )
        })
    };
    let (have_then, have_now) = have.unwrap_or((false, false));
    let shown_tier = state.analysis.lock().unwrap().as_ref().map(|a| a.tier);
    let need_now = shown_tier != Some(1) && !(have_then && have_now);
    if !have_then || need_now {
        let j = job(&state, &case)?;
        let rev2 = rev.clone();
        let (then, now) = tauri::async_runtime::spawn_blocking(move || -> Res<_> {
            let opts = Options {
                catalog: j.catalog.clone(),
                names: j.names.clone(),
                ..Options::new(Tier::One, Level::Function)
            };
            let made = |m: Model| Analysis {
                tree: Tree::from_trace(&m.trace_at(Level::Function), &j.name),
                model: m,
                tier: 1,
            };
            let then = if have_then {
                None
            } else {
                let sources =
                    flowmap_core::history::sources_at(&j.src, &rev2).map_err(|e| e.to_string())?;
                let root = j.src.canonicalize().map_err(|e| e.to_string())?;
                let m = flowmap_core::analyze_sources(&sources, &root, &j.entry, &opts)
                    .map_err(|e| format!("This use case cannot be read at that commit: {e}"))?;
                Some(made(m))
            };
            let now = if need_now {
                Some(made(
                    flowmap_core::analyze_model(&j.src, &j.entry, &opts)
                        .map_err(|e| e.to_string())?,
                ))
            } else {
                None
            };
            Ok((then, now))
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut e = state.earlier.lock().unwrap();
        match then {
            Some(then) => {
                *e = Some(Earlier {
                    rev: rev.clone(),
                    case: case.clone(),
                    then,
                    now: now.map(|n| (generation, n)),
                })
            }
            None => {
                if let (Some(e), Some(n)) = (e.as_mut(), now) {
                    e.now = Some((generation, n));
                }
            }
        }
    }
    let e = state.earlier.lock().unwrap();
    let e = e.as_ref().ok_or("the comparison was dropped")?;
    let shown = state.analysis.lock().unwrap();
    let now = match (&e.now, shown.as_ref()) {
        (_, Some(a)) if a.tier == 1 => a,
        (Some((_, n)), _) => n,
        _ => return Err("nothing is analyzed".into()),
    };
    let set: BTreeSet<String> = open
        .into_iter()
        .filter(|o| now.tree.nodes.contains_key(o))
        .collect();
    Ok(flowmap_core::compare::compare(
        &e.then.model,
        &e.then.tree,
        &now.model,
        &now.tree,
        &set,
    ))
}

/// Boxes and data of the current use case whose names hold `query` (design: Search).
#[tauri::command]
fn search(state: State<'_, App>, query: String) -> Res<Vec<view::Hit>> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    Ok(view::search(&a.model, &a.tree, &query, 30))
}

/// The view with every container of box `id` opened as well, so the box shows.
#[tauri::command]
fn reveal(state: State<'_, App>, open: Vec<String>, id: String) -> Res<Shown> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    if !a.tree.nodes.contains_key(&id) {
        return Err(format!("no box {id}"));
    }
    let mut set: BTreeSet<String> = open
        .into_iter()
        .filter(|o| a.tree.nodes.contains_key(o))
        .collect();
    a.tree.reveal(&mut set, &id);
    Ok(Shown {
        view: view::view(&a.model, &a.tree, &set),
        open: set.into_iter().collect(),
    })
}

/// What a datum is made from and what it becomes, in the current view.
#[tauri::command]
fn datum_path(state: State<'_, App>, open: Vec<String>, datum: String) -> Res<DatumPath> {
    let guard = state.analysis.lock().unwrap();
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let set: BTreeSet<String> = open.into_iter().collect();
    let v = view::view(&a.model, &a.tree, &set);
    Ok(view::path(&v, &datum))
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App::default())
        .setup(|app| {
            if let Ok(dir) = app.path().app_data_dir() {
                let store = Store::open(&dir.join("views.sqlite")).ok();
                *app.state::<App>().store.lock().unwrap() = store;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            startup,
            open_project,
            analyze,
            toggle,
            refresh,
            save_view,
            export_view,
            datum_path,
            rename,
            suggest_use_cases,
            add_use_case,
            system_view,
            search,
            reveal,
            commits,
            compare,
            code_places,
            open_code,
            editors,
            set_editor
        ])
        .run(tauri::generate_context!())
        .expect("error while running Flowmap");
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
            v::View::decl(&cfg),
            v::Path::decl(&cfg),
            v::HitKind::decl(&cfg),
            flowmap_core::compare::Change::decl(&cfg),
            flowmap_core::compare::BoxChange::decl(&cfg),
            flowmap_core::compare::ExchangeChange::decl(&cfg),
            flowmap_core::compare::Comparison::decl(&cfg),
            flowmap_core::history::Commit::decl(&cfg),
            CodeTarget::decl(&cfg),
            EditorChoice::decl(&cfg),
            v::Hit::decl(&cfg),
            UseCaseSummary::decl(&cfg),
            Opened::decl(&cfg),
            Analyzed::decl(&cfg),
            Shown::decl(&cfg),
            Renamed::decl(&cfg),
            SuggestedUseCase::decl(&cfg),
            Updated::decl(&cfg),
            flowmap_core::diagnostics::Diagnostics::decl(&cfg),
            flowmap_core::diagnostics::Broken::decl(&cfg),
            flowmap_core::diagnostics::Unresolved::decl(&cfg),
            flowmap_core::diagnostics::Stage::decl(&cfg),
            SavedView::decl(&cfg),
            flowmap_core::export::Placed::decl(&cfg),
            flowmap_core::export::LabelAt::decl(&cfg),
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
        assert!(
            have == want,
            "ui/src/bindings.ts is out of date: run FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings"
        );
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn the_watcher_skips_what_gitignore_ignores() {
        let root = std::env::temp_dir().join(format!("flowmap-gi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["src/gen", "src/app", "out", "node_modules/x"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join(".gitignore"), "/out\n*.log\n").unwrap();
        std::fs::write(root.join("src/.gitignore"), "gen/\n").unwrap();
        let (dirs, ignores) = folders(&root);
        let rel: Vec<String> = dirs
            .iter()
            .map(|d| {
                d.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert!(rel.contains(&"src/app".to_string()), "{rel:?}");
        assert!(
            !rel.iter()
                .any(|r| r == "out" || r == "src/gen" || r.starts_with("node_modules")),
            "{rel:?}"
        );
        assert!(ignored(&ignores, &root.join("src/app/debug.log")));
        assert!(ignored(&ignores, &root.join("src/gen/a.ts")));
        assert!(!ignored(&ignores, &root.join("src/app/a.ts")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
