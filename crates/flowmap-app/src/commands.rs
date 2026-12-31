//! The webview's commands: its only way into the analysis. They take use-case and box ids,
//! never paths; the only path comes from the native folder picker, which runs here.
#![allow(
    clippy::unreachable,
    clippy::let_underscore_must_use,
    reason = "#[tauri::command] expands async commands to module-level code using unreachable! and `let _ =`; which of them appears varies by Tauri version and platform"
)]
#![expect(clippy::needless_pass_by_value, reason = "Tauri deserializes command arguments, and injects State, by value")]

use crate::find;
use crate::grouping::{self, GroupDraft, GroupEdit};
use crate::start::{self, Draft, StartFrom};
use crate::store::{SavedView, Store};
use crate::teach::{self, CatalogList, Preview, Provenance, Reach};
use crate::updates::{self, UpdateOffer, UpdateProgress, UpdateSettings};
use crate::upkeep::{self, NOT_OFFERED, Repoint};
use crate::{
    Across, Analysis, Analyzed, App, CodeTarget, Earlier, EditorChoice, Job, Opened, Opening, Ranked, Renamed, Res, SUPERSEDED, Shown,
    Started, Step, SuggestedUseCase, editor, forget_derived, forget_named, fresh, job, lock, millis, open_watching, places, project,
    run_job, settled, step, store_compiler, tsc, watch, write_atomic,
};
use flowmap_core::FileChanges;
use flowmap_core::catalog::Teach;
use flowmap_core::check::Health;
use flowmap_core::flow::Model;
use flowmap_core::unknown::{Key, UnknownCall};
use flowmap_core::view::{self, Path as DatumPath, Tree};
use flowmap_core::{Level, Options, Tier};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::UpdaterExt;

/// The folder named on the command line (`flowmap-app <folder>`), else the project
/// open last time, if any.
#[tauri::command]
pub(crate) fn startup(app: AppHandle, state: State<'_, App>) -> Option<Opened> {
    let root =
        std::env::args_os().nth(1).map(PathBuf::from).or_else(|| state.with_store(Store::last_project).flatten().map(PathBuf::from))?;
    Some(open_watching(&app, &state, &root))
}

/// Asks for a folder with the native picker and reads its use cases.
#[tauri::command]
pub(crate) async fn open_project(app: AppHandle, state: State<'_, App>) -> Res<Option<Opened>> {
    let Some(picked) = app.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let root = picked.into_path().map_err(|e| e.to_string())?;
    Ok(Some(open_watching(&app, &state, &root)))
}

/// Analyzes one use case of the open project and returns its top view. From then on,
/// a change to its sources re-analyzes it (see `watch`).
#[tauri::command]
pub(crate) async fn analyze(app: AppHandle, state: State<'_, App>, case: String) -> Res<Analyzed> {
    let tsc = tsc(&app);
    // Marked as opening under the same lock the watcher reads it by: a change from now on is
    // left to this run (`rerun`), and none before it can supersede it.
    let generation = {
        let mut analyzing = lock(&state.analyzing);
        let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *analyzing = Some((generation, case.clone()));
        generation
    };
    let _opening = Opening { state: &state, generation };
    let started = std::time::Instant::now();
    // Settings or sources changed while it ran (the watcher leaves them to it): run again with
    // the new ones, a few times at most, rather than show the old ones' result.
    let mut tries = 0;
    let ((analysis, tier), mut analyzing) = loop {
        let epoch = state.settings_epoch.load(Ordering::SeqCst);
        let job = job(&state, &case)?;
        let tsc = tsc.clone();
        // Opening a use case starts the compiler afresh: files outside the watched folder
        // may have changed since the last one. A newer analysis may own the slot by now: leave it.
        store_compiler(&state, generation, None)?;
        let (result, compiler) = tauri::async_runtime::spawn_blocking(move || run_job(job, tsc.as_deref(), None, &FileChanges::default()))
            .await
            .map_err(|e| e.to_string())?;
        // A newer analysis owns the compiler slot now: never store into it, nor clear it for a retry.
        store_compiler(&state, generation, compiler)?;
        tries += 1;
        // Checked under the watcher's lock, which is held until the use case is on record: a
        // change the watcher leaves to this run moves the epoch first.
        let analyzing = lock(&state.analyzing);
        if state.generation.load(Ordering::SeqCst) != generation {
            return Err(SUPERSEDED.into());
        }
        match step(result, settled(epoch, state.settings_epoch.load(Ordering::SeqCst), tries)) {
            Step::Show(done) => break (done, analyzing),
            Step::Again => {}
            Step::Fail(e) => return Err(e),
        }
    };
    // Where this use case was left; else the top level: the actors and the system as
    // one box (design: Core view). Boxes that no longer exist are dropped.
    let root = state.root().unwrap_or_default();
    state.with_store(|s| s.set_last_case(&root, &case));
    let saved = state.with_store(|s| s.view(&root, &case)).flatten();
    let open: BTreeSet<String> =
        saved.iter().flat_map(|v| v.open.iter().cloned()).filter(|o| analysis.tree.nodes.contains_key(o)).collect();
    let v = view::view(&analysis.model, &analysis.tree, &open);
    let diagnostics = analysis.model.diagnostics.clone();
    state.show(analysis, Some(case));
    *analyzing = None;
    drop(analyzing);
    // The whole project: the compiler reads files outside the use case's source folder
    // (other packages, tsconfig), and must hear when they change.
    watch(&app, &state, std::path::Path::new(&root));
    Ok(Analyzed { tier, millis: millis(started), open: open.into_iter().collect(), view: v, saved, diagnostics })
}

/// The view of the current analysis for the webview's open boxes, after an update.
/// Boxes that no longer exist are dropped from the set.
#[tauri::command]
pub(crate) fn refresh(state: State<'_, App>, open: Vec<String>) -> Res<Shown> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let set: BTreeSet<String> = open.into_iter().filter(|o| a.tree.nodes.contains_key(o)).collect();
    let view = view::view(&a.model, &a.tree, &set);
    drop(guard);
    Ok(Shown { view, open: set.into_iter().collect() })
}

/// The view after opening or closing one box. `open` is the webview's current set.
#[tauri::command]
pub(crate) fn toggle(state: State<'_, App>, open: Vec<String>, id: String, opening: bool) -> Res<Shown> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let mut set: BTreeSet<String> = open.into_iter().filter(|o| a.tree.nodes.contains_key(o)).collect();
    if opening {
        a.tree.open(&mut set, &id);
    } else {
        a.tree.close(&mut set, &id);
    }
    let view = view::view(&a.model, &a.tree, &set);
    drop(guard);
    Ok(Shown { view, open: set.into_iter().collect() })
}

/// Remembers the view on screen for the current use case. The webview calls it after
/// opening or closing a box and when the camera comes to rest.
#[tauri::command]
pub(crate) fn save_view(state: State<'_, App>, view: SavedView) -> Res<()> {
    let root = state.root().ok_or("no project is open")?;
    let case = lock(&state.case).clone().ok_or("nothing is analyzed")?;
    state.with_store(|s| s.save_view(&root, &case, &view));
    Ok(())
}

/// Exports the view on screen (design: Notation and export). Rust asks where to save
/// with the native dialog; the webview sends only the format, its open boxes and, for
/// SVG, where it drew each box, and each line with its card. Returns the saved file's
/// name, or nothing if the person cancelled.
#[tauri::command]
pub(crate) async fn export_view(
    app: AppHandle,
    state: State<'_, App>,
    format: String,
    open: Vec<String>,
    boxes: Vec<flowmap_core::export::Placed>,
    lines: Vec<flowmap_core::export::Line>,
) -> Res<Option<String>> {
    let (text, case) = {
        let guard = lock(&state.analysis);
        let a = guard.as_ref().ok_or("nothing is analyzed")?;
        let set: BTreeSet<String> = open.into_iter().filter(|o| a.tree.nodes.contains_key(o)).collect();
        let v = view::view(&a.model, &a.tree, &set);
        drop(guard);
        let case = lock(&state.case).clone().unwrap_or_else(|| "view".into());
        let text = match format.as_str() {
            "mermaid" => flowmap_core::export::markdown(&v, &case).map_err(|e| e.to_string())?,
            "svg" => flowmap_core::export::svg(&v, &boxes, &lines).map_err(|e| e.to_string())?,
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
    let safe: String = case.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let Some(picked) = app.dialog().file().set_file_name(format!("{safe}.{ext}")).add_filter(label, &[ext]).blocking_save_file() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    write_atomic(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// Names a datum on every line (spec: Rule 2.11), or gives it back its code's name when
/// `name` is empty. The name is saved in `.flowmap/names.toml` under the box and local
/// name that pick it out, so it holds after the code changes. Returns the view again.
#[tauri::command]
pub(crate) fn rename(state: State<'_, App>, open: Vec<String>, datum: String, name: String) -> Res<Renamed> {
    let name = name.trim();
    if !name.is_empty() && !flowmap_core::flow::valid_name(name) {
        return Err(format!("`{name}` can't be a name: use letters, digits, _, $ or ., not starting with a digit"));
    }
    let case = lock(&state.case).clone().ok_or("nothing is analyzed")?;
    let mut guard = lock(&state.analysis);
    let a = guard.as_mut().ok_or("nothing is analyzed")?;
    let (key, others) = a
        .model
        .name_key(&datum)
        .ok_or_else(|| format!("`{datum}` has no name of its own in any box, so a new name could not find it again"))?;
    let names = {
        let mut project = lock(&state.project);
        let p = project.as_mut().ok_or("no project is open")?;
        p.set_name(&case, &key, &others, (!name.is_empty()).then_some(name)).map_err(|e| e.to_string())?;
        let names = p.names.get(&case).cloned().unwrap_or_default();
        drop(project);
        names
    };
    a.model.rename(&names);
    forget_named(&state);
    let set: BTreeSet<String> = open.into_iter().filter(|o| a.tree.nodes.contains_key(o)).collect();
    let label = a.model.label_of(&key);
    let view = view::view(&a.model, &a.tree, &set);
    drop(guard);
    Ok(Renamed { label, shown: Shown { view, open: set.into_iter().collect() } })
}

/// Finds use cases in the open folder by reading its code. Nothing is run or analyzed. Those
/// already added are kept, marked with the use case's id.
#[tauri::command]
pub(crate) async fn suggest_use_cases(state: State<'_, App>) -> Res<Vec<SuggestedUseCase>> {
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    // The project's own entry points find its own registrations, read from the folder when no
    // project is open yet (a catalog before any use case, `project::catalog_of`).
    let held = lock(&state.project).as_ref().map(|p| p.catalog.clone());
    let catalog = match held {
        Some(c) => c,
        None => project::catalog_of(&root).map_err(|e| e.to_string())?,
    };
    let found = tauri::async_runtime::spawn_blocking(move || flowmap_core::suggest::suggest_with(&root, &catalog))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let known: std::collections::BTreeMap<String, String> =
        lock(&state.project).as_ref().map(|p| p.cases.iter().map(|(id, c)| (c.root_key(), id.clone())).collect()).unwrap_or_default();
    let out = found
        .iter()
        .map(|s| SuggestedUseCase {
            id: s.id.clone(),
            title: s.title.clone(),
            entry: s.entry.entry.clone(),
            actor: s.entry.actor.clone(),
            site: s.entry.site.clone(),
            at: s.at.clone(),
            package: s.package.clone(),
            // Suggestions are written with `source = "."` (`add_use_cases`).
            added: known.get(&project::root_key(".", &s.entry)).cloned(),
        })
        .collect();
    *lock(&state.suggestions) = found;
    Ok(out)
}

/// Adds suggested use cases to `.flowmap/use-cases.toml` in one write, by id, and opens the
/// project again with them.
#[tauri::command]
pub(crate) fn add_use_cases(app: AppHandle, state: State<'_, App>, ids: Vec<String>) -> Res<Opened> {
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    let all = lock(&state.suggestions).clone();
    let mut tables = Vec::new();
    for id in &ids {
        let s = all.iter().find(|s| &s.id == id).ok_or("no such suggestion")?;
        tables.push((s.id.as_str(), s.to_toml(".").map_err(|e| e.to_string())?));
    }
    let tables: Vec<(&str, &str)> = tables.iter().map(|(id, t)| (*id, t.as_str())).collect();
    project::append_use_cases(&root, &tables).map_err(|e| e.to_string())?;
    find::stop(&state.trying, &state.try_generation);
    Ok(open_watching(&app, &state, &root))
}

/// A change a command made to `.flowmap/use-cases.toml`, by use case id.
enum Took<'a> {
    Started(&'a str),
    /// Pointed at other code (Rule 6.17).
    Repointed(&'a str),
    Renamed(&'a str, &'a str),
    Removed(&'a str),
}

/// The project in use after a command's own change to its use cases, the analysis on screen
/// kept. Only that change is taken over: a hand edit not yet read (an entry, the catalog,
/// names) still differs from the settings in use, so the watcher reads it and runs again.
/// `root` is the project the command wrote to: one opened since is left as it is.
fn reread(state: &App, root: &std::path::Path, took: &Took<'_>) -> Res<Opened> {
    let mut guard = lock(&state.project);
    let p = guard.as_mut().ok_or("no project is open")?;
    if p.root != root {
        return Err("another project was opened meanwhile".into());
    }
    match *took {
        // The use case a start added or a repair pointed elsewhere, as it reads back from disk.
        Took::Started(id) | Took::Repointed(id) => {
            let case = p.read_use_case(id).map_err(|e| e.to_string())?;
            p.cases.insert(id.to_owned(), case);
        }
        Took::Renamed(id, title) => {
            if let Some(c) = p.cases.get_mut(id) {
                c.title = Some(title.trim().to_owned());
            }
        }
        Took::Removed(id) => drop(p.cases.remove(id)),
    }
    // A use case removed is no longer the one on screen: a later save would analyze it again.
    let (was_shown, last_case) = {
        let mut case = lock(&state.case);
        let was = case.is_some();
        *case = crate::still_shown(case.take(), |c| p.cases.contains_key(c));
        (was, case.clone())
    };
    let o = Opened { name: p.name.clone(), cases: p.summaries(), problem: None, last_case };
    drop(guard);
    let removed = match *took {
        Took::Removed(id) => Some(id),
        Took::Started(_) | Took::Repointed(_) | Took::Renamed(..) => None,
    };
    let unshown = was_shown && o.last_case.is_none();
    if unshown || removed.is_some() {
        forget_removed(state, root, removed, unshown);
    }
    // The system view, the per-key reach and the earlier commit were made with the old use cases.
    forget_derived(state);
    Ok(o)
}

/// Forgets what a removed use case left, under the root lock, which `reanalyze` holds while it
/// checks and stores. The removed use case still opening is superseded whatever is shown: it
/// would otherwise go on screen. When the shown use case went (`unshown`), its analysis goes
/// too: a re-analysis running stores nothing, and a refresh draws nothing of it. Another use
/// case opening is left be: its own generation already superseded any re-analysis of the
/// removed one, and it is what the webview waits for. One that finished opening since
/// (`analyze` stores its analysis and case under `analyzing`, held here too) is on screen now,
/// and its analysis stays; the removed one, finished since the use cases were read, goes as if
/// shown. `root` is the project the removal was in: one opened since is left as it is.
fn forget_removed(state: &App, root: &std::path::Path, removed: Option<&str>, unshown: bool) {
    let root_guard = lock(&state.root);
    if root_guard.as_deref() != Some(root) {
        return;
    }
    let mut analyzing = lock(&state.analyzing);
    // Released before `analysis` is locked: `export` holds that one and then locks the case.
    let (shown, cleared) = {
        let mut case = lock(&state.case);
        let cleared = removed.is_some_and(|r| case.as_deref() == Some(r));
        if cleared {
            *case = None;
        }
        (case.is_some(), cleared)
    };
    let unshown = unshown || cleared;
    let opening_removed = analyzing.as_ref().is_some_and(|(_, case)| Some(case.as_str()) == removed);
    if opening_removed || (unshown && !shown && analyzing.is_none()) {
        state.generation.fetch_add(1, Ordering::SeqCst);
        *analyzing = None;
    }
    if unshown && !shown {
        *lock(&state.analysis) = None;
    }
    drop(analyzing);
    drop(root_guard);
}

/// The use case that would start at a function's box or at a function an unknown call is
/// handed, in the analysis on screen (design: Teaching Flowmap).
#[tauri::command]
pub(crate) fn draft_use_case(state: State<'_, App>, from: StartFrom) -> Res<Draft> {
    draft_shown(&state, &from)
}

/// The draft for `from` in the analysis on screen, under its `shown` number (read with the analysis held).
fn draft_shown(state: &App, from: &StartFrom) -> Res<Draft> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let d = start::draft(&a.model, &a.tree, from, state.shown.load(Ordering::SeqCst));
    drop(guard);
    d
}

/// Adds the use case that starts at `from`, beside the one on screen (same folder and
/// tsconfig), titled `title` and started by `actor`. Rust reads the entry again from the
/// analysis; the webview sends no path. `expect` is the draft the person saw: an update since
/// may have put another function there, and then nothing is added.
#[tauri::command]
pub(crate) fn start_use_case(state: State<'_, App>, from: StartFrom, expect: Draft, title: String, actor: String) -> Res<Started> {
    start_case(&state, &from, &expect, &title, &actor)
}

fn start_case(state: &App, from: &StartFrom, expect: &Draft, title: &str, actor: &str) -> Res<Started> {
    let (title, actor) = (title.trim(), actor.trim());
    if title.is_empty() {
        return Err("a use case needs a title".into());
    }
    if actor.is_empty() || !actor.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("actor `{actor}` must be one word"));
    }
    // The use case is read with the analysis it names (analysis, then case, as `export` takes them), and the entry is
    // written under that lock: a re-analysis landing between the check and the write would leave the line naming
    // another handler. Then the project, as `toggle` takes them; released before `reread`.
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let draft = start::draft(&a.model, &a.tree, from, state.shown.load(Ordering::SeqCst))?;
    if draft != *expect {
        return Err("that function changed since it was shown; look at it again".into());
    }
    let case = lock(&state.case).clone().ok_or("nothing is analyzed")?;
    let (root, id) = {
        let held = lock(&state.project);
        let p = held.as_ref().ok_or("no project is open")?;
        let like = p.cases.get(&case).ok_or("no such use case")?;
        // The entry is relative to the folder that was analyzed: written under another, it would name nothing.
        if a.like.as_ref().is_none_or(|l| l.source != like.source || l.tsconfig != like.tsconfig) {
            return Err("the use case changed since it was analyzed; wait for its new diagram".into());
        }
        // The same use case in another project opened meanwhile names another folder.
        if p.inside(&like.source).ok().as_ref() != Some(&a.src) {
            return Err("another project was opened since this was analyzed; wait for its diagram".into());
        }
        let id = start::id_for(title, |id| project::is_reserved(id) || p.cases.contains_key(id));
        let table = start::table(&id, title, actor, like, &draft).map_err(|e| e.to_string())?;
        let root = p.root.clone();
        drop(held);
        project::append_use_cases(&root, &[(id.as_str(), table.as_str())]).map_err(|e| e.to_string())?;
        (root, id)
    };
    drop(guard);
    let opened = reread(state, &root, &Took::Started(&id))?;
    Ok(Started { id, opened })
}

/// Gives a use case a new title; its id, and the views saved under it, stay.
#[tauri::command]
pub(crate) fn rename_use_case(state: State<'_, App>, id: String, title: String) -> Res<Opened> {
    let root = lock(&state.project).as_ref().map(|p| p.root.clone()).ok_or("no project is open")?;
    project::rename_use_case(&root, &id, &title).map_err(|e| e.to_string())?;
    reread(&state, &root, &Took::Renamed(&id, &title))
}

/// Takes a use case out of `.flowmap/use-cases.toml`.
#[tauri::command]
pub(crate) fn remove_use_case(state: State<'_, App>, id: String) -> Res<Opened> {
    let root = lock(&state.project).as_ref().map(|p| p.root.clone()).ok_or("no project is open")?;
    project::remove_use_case(&root, &id).map_err(|e| e.to_string())?;
    reread(&state, &root, &Took::Removed(&id))
}

/// What the group panel lists for `parent`, a box of the use case on screen (the system or a folder), editing
/// group box `group` when one is named (design: Groups).
#[tauri::command]
pub(crate) fn group_draft(state: State<'_, App>, parent: String, group: Option<String>) -> Res<GroupDraft> {
    with_shown(&state, |tree, _| grouping::draft(tree, &parent, group.as_deref()))
}

/// Runs `f` on the tree of the use case on screen and the folder it analyzes, as the project names it.
fn with_shown<T>(state: &App, f: impl FnOnce(&Tree, &str) -> Res<T>) -> Res<T> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let source = a.like.as_ref().ok_or("groups are made in a use case")?.source.as_str();
    let out = f(&a.tree, source);
    drop(guard);
    out
}

/// Writes a group of the use case on screen to `.flowmap/groups.toml`: a new one after the rest, or the edited
/// one in its place. Gives back whether an update will redraw the diagram, as `save_entry` does.
#[tauri::command]
pub(crate) async fn save_group(app: AppHandle, state: State<'_, App>, edit: GroupEdit) -> Res<bool> {
    let written = with_shown(&state, |tree, source| grouping::written(tree, source, &edit))?;
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    let text = written.text(&edit);
    written
        .at()
        .map_or_else(|| project::append_group(&root, &text), |at| project::replace_group(&root, &at, &text))
        .map_err(|e| e.to_string())?;
    settings_changed(app, &state, &root).await
}

/// Takes group box `group` of the use case on screen out of `.flowmap/groups.toml`.
#[tauri::command]
pub(crate) async fn remove_group(app: AppHandle, state: State<'_, App>, group: String) -> Res<bool> {
    let (index, name, parent) = with_shown(&state, |tree, source| grouping::removed(tree, source, &group))?;
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    project::remove_group(&root, &project::GroupAt { index, name: &name, parent: &parent }).map_err(|e| e.to_string())?;
    settings_changed(app, &state, &root).await
}

/// Whether each use case still finds its code (design: Teaching Flowmap, Upkeep): a lookup in
/// each use case's folder, not a walk, with where a broken one may have gone. A key site the
/// person turned down is not offered again.
#[tauri::command]
pub(crate) async fn check_use_cases(state: State<'_, App>) -> Res<Vec<Health>> {
    let seq = lock(&state.health).begin();
    let (root, groups, catalog) = {
        let guard = lock(&state.project);
        let p = guard.as_ref().ok_or("no project is open")?;
        // A folder that is no longer the project's is its own use cases' problem, not the check's.
        let mut groups = upkeep::Folders::new();
        for (id, c) in &p.cases {
            let src = p.inside(&c.source).map_err(|e| format!("{}: {e}", c.source));
            groups.entry(src).or_insert_with(|| (c.source.clone(), Vec::new())).1.push((id.clone(), c.entry.clone()));
        }
        let out = (p.root.to_string_lossy().into_owned(), groups, p.catalog.clone());
        drop(guard);
        out
    };
    let mut found = tauri::async_runtime::spawn_blocking(move || {
        upkeep::check_folders(groups, |src, cases| flowmap_core::check::check(src, cases, &catalog).map_err(|e| e.to_string()))
    })
    .await
    .map_err(|e| e.to_string())?;
    found.sort_by(|a, b| a.id.cmp(&b.id));
    // A newer check, or another project, may have come since: then this one is not kept.
    let now = state.root();
    publish_check(&state, seq, &root, now.as_deref(), &mut found);
    Ok(found)
}

/// Keeps what check `seq` of project `root` found, when it is still the newest of the project
/// open now (`now`), and lets go a repair tried at a place it no longer offers. Health is held
/// until the try is cleared (health, then trying, as `keep_repair` takes them), so a newer check
/// cannot finish in between and have its own offered try cleared by this one. A key site the
/// person turned down is dropped from `found` under the same lock: `decline_key_site` saves the
/// choice before it takes health, so whichever comes second sees the other's work.
fn publish_check(state: &App, seq: u64, root: &str, now: Option<&str>, found: &mut [Health]) -> bool {
    let mut health = lock(&state.health);
    for h in &mut *found {
        if h.key_site.is_some() && state.with_store(|s| s.setting(&upkeep::declined(root, &h.id))).flatten().is_some() {
            h.key_site = None;
        }
    }
    let mut trying = lock(&state.trying);
    let let_go = trying.as_ref().is_some_and(|t| upkeep::stale_repair(&t.id, found));
    let kept = health.finish(seq, root, now, found.to_vec());
    if kept && let_go {
        *trying = None;
    }
    drop(trying);
    drop(health);
    kept
}

/// The use case and the check's word on it, with its job pointed at `entry` and `site`.
fn repair_job(state: &App, case: &str, entry: String, site: Option<String>) -> Res<Job> {
    let mut j = job(state, case)?;
    j.entry = flowmap_core::Entry { entry, site, ..j.entry };
    Ok(j)
}

/// The check's word on `case`, of the project open now, while the use case still says what was checked, with the root
/// of the project it was read for.
fn health_of(state: &App, case: &str) -> Res<(String, Health)> {
    let (root, now) = {
        let guard = lock(&state.project);
        let p = guard.as_ref().ok_or("no project is open")?;
        let now = p.cases.get(case).map(|c| (c.entry.entry.clone(), c.entry.site.clone()));
        let out = (p.root.to_string_lossy().into_owned(), now);
        drop(guard);
        out
    };
    let h = lock(&state.health).of(Some(&root), case).cloned().ok_or_else(|| "check the use cases again".to_owned())?;
    let (entry, site) = now.ok_or("no such use case")?;
    upkeep::still(&h, &entry, site.as_deref())?;
    Ok((root, h))
}

/// A broken use case's diagram at one of the check's candidates, before it is re-pointed: a
/// Tier 1 run kept while it is tried, as a suggestion is (design: Teaching Flowmap). `id` is the
/// repair's (`upkeep::repair_id`): Rust finds the candidate it points at in its own check, so a
/// check that lists them in another order cannot try one place for another. With `toggle`, that
/// box opens or closes in the try's own tree. A run that a newer try, `stop_trying`, a re-point or
/// another project overtook is not kept.
#[tauri::command]
pub(crate) async fn try_repair(state: State<'_, App>, id: String, open: Vec<String>, toggle: Option<find::Toggle>) -> Res<Shown> {
    let kept = lock(&state.trying).as_ref().filter(|t| t.id == id).map(|t| t.view(&open, toggle.as_ref()));
    if let Some((view, open)) = kept {
        return Ok(Shown { open, view });
    }
    let root = state.root();
    let case = lock(&state.health).repair(root.as_deref(), &id).ok_or(NOT_OFFERED)?;
    // The candidate is found again in the one Health the job is made from.
    let (_, h) = health_of(&state, &case)?;
    let entry = lock(&state.project).as_ref().and_then(|p| p.cases.get(&case).map(|c| c.entry.entry.clone())).ok_or("no such use case")?;
    let (to, site) = upkeep::target(&h, &entry, &Repoint::Candidate { id: id.clone() }, None)?;
    let j = repair_job(&state, &case, to, site)?;
    let at = find::begin(&state.try_generation);
    let t = tauri::async_runtime::spawn_blocking(move || find::Trying::run(&id, &j)).await.map_err(|e| e.to_string())??;
    let (view, open) = t.view(&open, toggle.as_ref());
    keep_repair(&state, root.as_deref(), at, t)?;
    Ok(Shown { open, view })
}

/// Keeps repair try `t`, begun at `at`, while the check of project `root` still offers it: the
/// check is held while it is kept, so one finishing now drops it after (`publish_check` takes
/// health, then trying, as this does: no deadlock).
fn keep_repair(state: &App, root: Option<&str>, at: u64, t: find::Trying) -> Res<()> {
    let health = lock(&state.health);
    if health.repair(root, &t.id).is_none() {
        return Err(NOT_OFFERED.into());
    }
    let kept = keep_try(state, at, t);
    drop(health);
    kept
}

/// Keeps try `t`, begun at `at`, unless a newer try, a stop or another project came since.
fn keep_try(state: &App, at: u64, t: find::Trying) -> Res<()> {
    if find::install_if_current(&state.trying, &state.try_generation, at, t) { Ok(()) } else { Err("the try was let go".into()) }
}

/// Points a use case where `to` says: a candidate of the check, a function's box on screen
/// (of the same folder), or its offered key site. The webview sends no path.
#[tauri::command]
pub(crate) fn repoint_use_case(state: State<'_, App>, case: String, to: Repoint) -> Res<Opened> {
    let (seen, h) = health_of(&state, &case)?;
    let (root, was, same_folder, folder) = {
        let guard = lock(&state.project);
        let p = guard.as_ref().ok_or("no project is open")?;
        let c = p.cases.get(&case).ok_or("no such use case")?;
        // Another project may have opened since the check was read: its use case of the same id is not this one.
        upkeep::same_check(&seen, &p.root.to_string_lossy(), &h, &c.entry.entry, c.entry.site.as_deref())?;
        let shown = lock(&state.case).clone().and_then(|s| p.cases.get(&s).map(|sc| sc.source == c.source));
        let was = (c.source.clone(), c.entry.event.clone(), c.entry.entry.clone(), c.entry.site.clone());
        let out = (p.root.clone(), was, shown == Some(true), p.inside(&c.source).ok());
        drop(guard);
        out
    };
    let (entry, site) = {
        let guard = lock(&state.analysis);
        let tree = shown_tree(guard.as_ref().filter(|_| same_folder), folder.as_deref());
        let t = upkeep::target(&h, &was.2, &to, tree);
        drop(guard);
        t?
    };
    // What is on disk must still say what was checked: a hand repair saved since is not overwritten.
    let checked = project::Checked { source: &was.0, event: was.1.as_deref(), entry: &was.2, site: was.3.as_deref() };
    project::repoint_use_case(&root, &case, &checked, &entry, site.as_deref()).map_err(|e| e.to_string())?;
    // A repair try still running is let go too: it no longer stands for anything.
    find::stop(&state.trying, &state.try_generation);
    reread(&state, &root, &Took::Repointed(&case))
}

/// The tree on screen when it is of `folder`: after a failed run the last diagram stays up, and
/// may be of the folder the use case named before.
fn shown_tree<'a>(a: Option<&'a Analysis>, folder: Option<&std::path::Path>) -> Option<&'a Tree> {
    a.filter(|a| folder == Some(a.src.as_path())).map(|a| &a.tree)
}

/// The person turned down a use case's key site: it is not offered again.
#[tauri::command]
pub(crate) fn decline_key_site(state: State<'_, App>, case: String) -> Res<()> {
    let root = state.root().ok_or("no project is open")?;
    state.with_store(|s| s.set_setting(&upkeep::declined(&root, &case), "1")).ok_or("the choice could not be saved")?;
    if let Some(h) = lock(&state.health).of_mut(Some(&root), &case) {
        h.key_site = None;
    }
    Ok(())
}

/// A suggestion as a job: the whole folder, its entry, the project's catalog.
fn suggestion_job(state: &App, s: &flowmap_core::suggest::Suggestion) -> Res<Job> {
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    let held = lock(&state.project).as_ref().map(|p| (p.catalog.clone(), p.groups.clone()));
    let (catalog, groups) = match held {
        Some(both) => both,
        // A folder with no use cases yet still reads its settings; groups that do not read are left out.
        None => (project::catalog_of(&root).map_err(|e| e.to_string())?, project::groups_of(&root).unwrap_or_default()),
    };
    let name = root.file_name().map_or_else(|| "project".to_owned(), |n| n.to_string_lossy().into_owned());
    Ok(Job {
        src: root,
        source: ".".into(),
        tsconfig: None,
        entry: s.entry.clone(),
        name,
        catalog,
        names: flowmap_core::flow::Names::default(),
        groups,
        like: None,
    })
}

/// A suggestion's diagram before it is added, with `open` boxes open (design: Teaching Flowmap).
/// It runs once at Tier 1 and is kept while it is tried; nothing is watched or written. With a
/// `toggle`, that box opens or closes in the try's own tree. A run that a newer try, `stop_trying`
/// or another folder overtook is not kept (ids are slugs, so an old one could pass for a new one).
#[tauri::command]
pub(crate) async fn try_suggestion(state: State<'_, App>, id: String, open: Vec<String>, toggle: Option<find::Toggle>) -> Res<Shown> {
    let kept = lock(&state.trying).as_ref().filter(|t| t.id == id).map(|t| t.view(&open, toggle.as_ref()));
    if let Some((view, open)) = kept {
        return Ok(Shown { open, view });
    }
    let (at, j) = try_job(&state, &id)?;
    let t = tauri::async_runtime::spawn_blocking(move || find::Trying::run(&id, &j)).await.map_err(|e| e.to_string())??;
    let (view, open) = t.view(&open, toggle.as_ref());
    keep_try(&state, at, t)?;
    Ok(Shown { open, view })
}

/// Starts a try of suggestion `id`: its number, then its job. The number comes first, so a folder
/// opened while the suggestion is read (`opened` stops tries) overtakes this try, not the next one.
fn try_job(state: &App, id: &str) -> Res<(u64, Job)> {
    let at = find::begin(&state.try_generation);
    let s = lock(&state.suggestions).iter().find(|s| s.id == id).cloned().ok_or("no such suggestion")?;
    Ok((at, suggestion_job(state, &s)?))
}

/// Lets go of the suggestion being tried, and of one still running.
#[tauri::command]
pub(crate) fn stop_trying(state: State<'_, App>) {
    find::stop(&state.trying, &state.try_generation);
}

/// Runs every suggestion at Tier 1 in the background, sending each one's reach as it is done
/// (design: Teaching Flowmap). A newer ranking, or `stop_ranking`, stops this one.
#[tauri::command]
pub(crate) async fn rank_suggestions(state: State<'_, App>, on_rank: Channel<Ranked>) -> Res<()> {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let old = std::mem::replace(&mut *lock(&state.ranking), Arc::clone(&stop));
    old.store(true, Ordering::SeqCst);
    let all = lock(&state.suggestions).clone();
    let Some(first) = all.first() else { return Ok(()) };
    let j = suggestion_job(&state, first)?;
    let cases: Vec<_> = all.iter().map(|s| (s.entry.clone(), flowmap_core::flow::Names::default())).collect();
    let ids: Vec<String> = all.iter().map(|s| s.id.clone()).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let total = cases.len();
        let done = std::sync::atomic::AtomicUsize::new(0);
        flowmap_core::analyze_each(&j.src, &cases, &j.catalog, &stop, &|i, m| {
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            let (rank, error) = match m {
                Ok(m) => (Some(find::Rank::of(&m)), None),
                Err(e) => (None, Some(e.to_string())),
            };
            let id = ids.get(i).cloned().unwrap_or_default();
            // A closed webview stops the ranking.
            if on_rank.send(Ranked { id, rank, error, done: n, total }).is_err() {
                stop.store(true, Ordering::SeqCst);
            }
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stops the ranking under way, if any: the walks not yet started do not run.
#[tauri::command]
pub(crate) fn stop_ranking(state: State<'_, App>) {
    lock(&state.ranking).store(true, Ordering::SeqCst);
}

/// The system view (design: System view): every use case analyzed at Tier 1, joined by the
/// actors they share, each use case a box the webview opens as its own diagram. The use case
/// on screen is cleared, so saving the view and re-analysis leave the use cases alone.
#[tauri::command]
pub(crate) async fn system_view(app: AppHandle, state: State<'_, App>) -> Res<Shown> {
    // What it is made from: a run begun later, or settings replaced meanwhile, make it old.
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let epoch = state.settings_epoch.load(Ordering::SeqCst);
    *lock(&state.case) = None;
    let cached = lock(&state.system).get();
    let started = match cached {
        Ok(v) => return Ok(Shown { view: v, open: Vec::new() }),
        Err(epoch) => epoch,
    };
    let view = flowmap_core::system::system(&across(&state).await?.0.cases);
    {
        let mut slot = lock(&state.system);
        if !fresh(generation, state.generation.load(Ordering::SeqCst), epoch, state.settings_epoch.load(Ordering::SeqCst)) {
            return Err(SUPERSEDED.into());
        }
        slot.put(started, view.clone());
    }
    // Opened before any use case: watch the project, so a change makes the view again.
    if lock(&state.watcher).is_none()
        && let Some(root) = state.root()
    {
        watch(&app, &state, std::path::Path::new(&root));
    }
    Ok(Shown { view, open: Vec::new() })
}

/// Every use case of the open project, ready to analyze: id, title, job.
fn all_jobs(state: &App) -> Res<Vec<(String, String, Job)>> {
    let guard = lock(&state.project);
    let p = guard.as_ref().ok_or("no project is open")?;
    let summaries = p.summaries();
    drop(guard);
    summaries.into_iter().map(|c| job(state, &c.id).map(|j| (c.id.clone(), c.title.clone(), j))).collect()
}

/// Every use case analyzed at Tier 1, those that read the same folder sharing one parse
/// (`analyze_many`). One that fails has nothing seen, rather than failing them all. Each model
/// is cut down to what the views across use cases need as soon as it is made (`Seen`).
fn run_all(jobs: Vec<(String, String, Job)>) -> Vec<Ran> {
    let mut by_src: std::collections::BTreeMap<&std::path::Path, Vec<(usize, &String, &Job)>> = std::collections::BTreeMap::new();
    for (i, (id, _, j)) in jobs.iter().enumerate() {
        by_src.entry(j.src.as_path()).or_default().push((i, id, j));
    }
    let mut seen: std::collections::BTreeMap<usize, Seen> = std::collections::BTreeMap::new();
    for (src, group) in by_src {
        let Some((_, _, first)) = group.first() else { continue };
        let cases: Vec<_> = group.iter().map(|(_, _, j)| (j.entry.clone(), j.names.clone())).collect();
        if let Ok(results) = flowmap_core::analyze_many(src, &cases, &first.catalog) {
            for ((i, id, j), m) in group.iter().zip(results) {
                if let Ok(m) = m {
                    seen.insert(*i, Seen::of(id, &j.source, &m));
                }
            }
        }
    }
    jobs.into_iter().enumerate().map(|(i, (id, title, _))| Ran { id, title, seen: seen.remove(&i) }).collect()
}

/// One use case of `run_all`, with nothing seen when it failed.
struct Ran {
    id: String,
    title: String,
    seen: Option<Seen>,
}

/// What the views across use cases read of one use case's model, kept instead of the model:
/// its touches, what it says about the catalog, and whether all its code parsed.
struct Seen {
    touches: Vec<flowmap_core::flow::Touch>,
    facts: teach::Facts,
    parsed: bool,
}

impl Seen {
    fn of(id: &str, source: &str, m: &Model) -> Self {
        Self { touches: m.touches(), facts: teach::Facts::of(id, source, m), parsed: m.diagnostics.broken.is_empty() }
    }
}

/// What the views across use cases need of `models`: what each use case that ran says about the
/// catalog, whether every one ran over code that all parsed (a file that does not parse hides its
/// calls, so a count of 0 proves nothing), and each one's part of the system view.
fn across_of(models: &[Ran]) -> Across {
    let facts = models.iter().filter_map(|r| r.seen.as_ref().map(|s| s.facts.clone())).collect();
    let complete = models.iter().all(|r| r.seen.as_ref().is_some_and(|s| s.parsed));
    let cases = models
        .iter()
        .map(|r| flowmap_core::system::Case {
            id: r.id.clone(),
            title: r.title.clone(),
            touches: r.seen.as_ref().map(|s| s.touches.clone()).unwrap_or_default(),
        })
        .collect();
    Across { facts, complete, cases }
}

/// Calls in the use case on screen that leave the workspace with no catalog entry
/// (design: Teaching Flowmap).
#[tauri::command]
pub(crate) fn unknown_calls(state: State<'_, App>) -> Res<Vec<UnknownCall>> {
    let guard = lock(&state.analysis);
    let calls = guard.as_ref().ok_or("nothing is analyzed")?.model.unknown_calls().to_vec();
    drop(guard);
    Ok(calls)
}

/// The catalog text an entry is written as, for the TOML view.
#[tauri::command]
pub(crate) fn entry_toml(entry: Teach, site: String) -> Res<String> {
    entry.to_toml(&site).map_err(|e| e.to_string())
}

/// The use case on screen with the entry `toml` holds, against it without, for the boxes in
/// `open`. Nothing is written.
#[tauri::command]
pub(crate) async fn preview_entry(state: State<'_, App>, toml: String, site: String, origin: Key, open: Vec<String>) -> Res<Preview> {
    let teach = Teach::parse(&toml)?;
    let case = lock(&state.case).clone().ok_or("no use case is shown")?;
    let j = job(&state, &case)?;
    let open: BTreeSet<String> = open.into_iter().collect();
    tauri::async_runtime::spawn_blocking(move || teach::preview(&j, &teach, &open, (&site, &origin))).await.map_err(|e| e.to_string())?
}

/// For each key, how many unknown calls across every use case an entry with it would cover.
/// The use cases are analyzed once, then kept until a file or the settings change.
#[tauri::command]
pub(crate) async fn key_reach(state: State<'_, App>, keys: Vec<Key>) -> Res<Vec<Reach>> {
    Ok(teach::reach(&across(&state).await?.0.facts, &keys))
}

/// Every use case walked at Tier 1, kept until a file or the settings change, with the epoch it
/// is kept at; callers arriving while the walk runs wait for it, and a walk a change made old is done again.
async fn across(state: &App) -> Res<(Arc<Across>, u64)> {
    crate::kept(&state.across, &state.across_running, || async {
        let jobs = all_jobs(state)?;
        let models = tauri::async_runtime::spawn_blocking(move || run_all(jobs)).await.map_err(|e| e.to_string())?;
        Ok(Arc::new(across_of(&models)))
    })
    .await
}

/// What no longer holds of the project's groups (spec: Rule 10.6): the Diagnostics panel lists it, and nothing is
/// changed. Empty when no project is open.
#[tauri::command]
pub(crate) fn group_problems(state: State<'_, App>) -> Vec<flowmap_core::groups::GroupProblem> {
    lock(&state.project).as_ref().map(project::Project::group_problems).unwrap_or_default()
}

/// The catalog as the panel lists it (design: Teaching Flowmap): the project's entries, then
/// Flowmap's own, each with the calls and use cases it was applied in across every use case.
/// `complete` is false when a use case did not run or read a file that does not parse, or the settings on disk did not
/// read, so a count of 0 does not prove an entry stale.
#[tauri::command]
pub(crate) async fn catalog_entries(state: State<'_, App>) -> Res<CatalogList> {
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    let read = lock(&state.across).epoch();
    let mut rows = project::catalog_rows(&root).map_err(|e| e.to_string())?;
    let (a, kept) = across(&state).await?;
    // The settings changed while the facts were worked out: the rows are read again to match them.
    if kept != read {
        rows = project::catalog_rows(&root).map_err(|e| e.to_string())?;
    }
    rows.extend(project::builtin_rows());
    Ok(teach::listed(rows, &a.facts, a.complete, state.settings_failed.load(Ordering::SeqCst)))
}

/// Removes the project's entry `kind` number `index`, if it still reads as `expect` (its row's text), then
/// reads the project again and re-runs the use case on screen.
#[tauri::command]
pub(crate) async fn remove_entry(app: AppHandle, state: State<'_, App>, kind: String, index: usize, expect: String) -> Res<()> {
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    project::remove_catalog_entry(&root, &kind, index, &expect).map_err(|e| e.to_string())?;
    settings_changed(app, &state, &root).await.map(drop)
}

/// Puts the entry `toml` holds, after a comment naming `site`, in place of the project's entry
/// `kind` number `index`, if it still reads as `expect`. Gives back what `save_entry` does.
#[tauri::command]
pub(crate) async fn replace_entry(
    app: AppHandle,
    state: State<'_, App>,
    kind: String,
    index: usize,
    expect: String,
    toml: String,
    site: String,
) -> Res<bool> {
    let teach = Teach::parse(&toml)?;
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    let text = teach.to_toml(&site).map_err(|e| e.to_string())?;
    project::replace_catalog_entry(&root, &kind, index, &expect, &text).map_err(|e| e.to_string())?;
    settings_changed(app, &state, &root).await
}

/// After Flowmap wrote the catalog or the groups: what was kept from the old settings goes, the project is read
/// again, and the use case on screen runs with them, or, when only the groups changed, is drawn again.
async fn settings_changed(app: AppHandle, state: &App, root: &std::path::Path) -> Res<bool> {
    state.forget_caches();
    let after = crate::reread(&app, root);
    if after == crate::AfterSettings::Nothing {
        return Ok(false);
    }
    let root = root.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || crate::redraw_after(&app, &root, after, &FileChanges::default()))
        .await
        .map_err(|e| e.to_string())
}

/// The catalog entries behind a box or a line in the use case on screen, with the boxes in
/// `open` open, each marked built in or the project's.
#[tauri::command]
pub(crate) fn provenance(state: State<'_, App>, target: CodeTarget, open: Vec<String>) -> Res<Vec<Provenance>> {
    provenance_shown(&state, &target, open)
}

/// While a suggestion is tried (kept until Back, a drop or another try), the Inspector asks about
/// its diagram: the try's run answers, with its own actor and catalog. Else the use case on screen.
fn provenance_shown(state: &App, target: &CodeTarget, open: Vec<String>) -> Res<Vec<Provenance>> {
    let builtins = project::builtin_rows();
    let open: BTreeSet<String> = open.into_iter().collect();
    let t = match target {
        CodeTarget::Box { id } => teach::Target::Box(id),
        CodeTarget::Line { asker, answerer } => teach::Target::Line { asker, answerer },
    };
    let tried = lock(&state.trying)
        .as_ref()
        .map(|tr| teach::provenance(&tr.model, &tr.tree, &t, &open, &teach::Own { actor: &tr.actor, catalog: &tr.catalog }));
    let hits = match tried {
        Some(hits) => hits,
        None => saved_provenance(state, &t, &open)?,
    };
    Ok(hits.into_iter().map(|hit| Provenance { builtin: teach::is_builtin(&hit, &builtins), hit }).collect())
}

fn saved_provenance(state: &App, t: &teach::Target<'_>, open: &BTreeSet<String>) -> Res<Vec<flowmap_core::catalog::Hit>> {
    let case = lock(&state.case).clone().ok_or("no use case is shown")?;
    let (actor, catalog) = {
        let guard = lock(&state.project);
        let p = guard.as_ref().ok_or("no project is open")?;
        let c = p.cases.get(&case).ok_or("no such use case")?;
        let pair = (c.entry.actor.clone(), p.catalog.clone());
        drop(guard);
        pair
    };
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let hits = teach::provenance(&a.model, &a.tree, t, open, &teach::Own { actor: &actor, catalog: &catalog });
    drop(guard);
    Ok(hits)
}

/// Writes the entry `toml` holds to `.flowmap/catalog.toml`, after a comment naming `site`,
/// then reads the project again and re-runs the use case on screen. Gives back whether an update
/// will redraw the diagram (this run's, or a run that took over); when not, the webview puts its own back.
#[tauri::command]
pub(crate) async fn save_entry(app: AppHandle, state: State<'_, App>, toml: String, site: String) -> Res<bool> {
    let teach = Teach::parse(&toml)?;
    let root = lock(&state.root).clone().ok_or("no folder is open")?;
    project::append_catalog(&root, &teach.to_toml(&site).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    settings_changed(app, &state, &root).await
}

/// Where in the code a box or a line is: a box where it is written, a line each call it
/// stands for, `rel:line` within the use case's source folder.
#[tauri::command]
pub(crate) fn code_places(state: State<'_, App>, target: CodeTarget, open: Vec<String>) -> Res<Vec<String>> {
    places_shown(&state, &target, open)
}

/// The try's places while one is kept (see `provenance_shown`), else the use case's.
fn places_shown(state: &App, target: &CodeTarget, open: Vec<String>) -> Res<Vec<String>> {
    let tried = lock(&state.trying).as_ref().map(|t| places(&t.model, &t.tree, target, open.clone()));
    tried.map_or_else(|| saved_places(state, target, open), Ok)
}

fn saved_places(state: &App, target: &CodeTarget, open: Vec<String>) -> Res<Vec<String>> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let places = places(&a.model, &a.tree, target, open);
    drop(guard);
    Ok(places)
}

/// Opens the `nth` place of `target` in the chosen editor. The path is found again here,
/// from the analysis, and must be a file inside the source folder reached through no link.
#[tauri::command]
pub(crate) fn open_code(state: State<'_, App>, target: CodeTarget, open: Vec<String>, nth: usize) -> Res<()> {
    let (path, line) = code_at(&state, &target, open, nth)?;
    let chosen = state.with_store(|s| s.setting("editor")).flatten().filter(|e| editor::known(e)).unwrap_or_else(|| "vscode".into());
    editor::open(&editor::target(&chosen, &path, line)?)
}

/// The file and line of the `nth` place of `target`, checked to be inside the source folder: the
/// try's folder and run while one is kept (see `provenance_shown`), else the use case's.
fn code_at(state: &App, target: &CodeTarget, open: Vec<String>, nth: usize) -> Res<(PathBuf, u32)> {
    let tried = lock(&state.trying).as_ref().map(|t| (places(&t.model, &t.tree, target, open.clone()), t.src.clone()));
    let (all, src) = if let Some(pair) = tried {
        pair
    } else {
        let all = saved_places(state, target, open)?;
        let case = lock(&state.case).clone().ok_or("no use case is shown")?;
        (all, job(state, &case)?.src)
    };
    let place = all.into_iter().nth(nth).ok_or("that is not in the code")?;
    let (rel, line) = place.rsplit_once(':').ok_or("no line")?;
    let line: u32 = line.parse().map_err(|e| format!("no line ({e})"))?;
    Ok((editor::inside(&src, rel)?, line))
}

/// The editor code opens in, and the ones Flowmap knows.
#[tauri::command]
pub(crate) fn editors(state: State<'_, App>) -> EditorChoice {
    EditorChoice {
        chosen: state.with_store(|s| s.setting("editor")).flatten().filter(|e| editor::known(e)).unwrap_or_else(|| "vscode".into()),
        known: editor::EDITORS.iter().map(|(id, label)| (id.to_string(), label.to_string())).collect(),
    }
}

#[tauri::command]
pub(crate) fn set_editor(state: State<'_, App>, editor: String) -> Res<()> {
    if !editor::known(&editor) {
        return Err(format!("unknown editor {editor}"));
    }
    state.with_store(|s| s.set_setting("editor", &editor)).ok_or_else(|| "the setting could not be saved".to_owned())
}

/// The commits of the open folder's repository, newest first, from the one checked out.
#[tauri::command]
pub(crate) fn commits(state: State<'_, App>) -> Res<Vec<flowmap_core::history::Commit>> {
    let root = state.root().ok_or("no project is open")?;
    flowmap_core::history::commits(std::path::Path::new(&root), 40).map_err(|e| e.to_string())
}

/// What differs in the use case on screen since commit `rev`, for the boxes in `open`
/// (design: Comparing commits). Both sides are read at Tier 1, since no compiler reads an
/// earlier commit.
#[tauri::command]
pub(crate) async fn compare(state: State<'_, App>, rev: String, open: Vec<String>) -> Res<flowmap_core::compare::Comparison> {
    // A commit id, never a name the repository could define.
    if !(4..=64).contains(&rev.len()) || !rev.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("not a commit id: {rev}"));
    }
    let case = lock(&state.case).clone().ok_or("no use case is shown")?;
    let generation = state.generation.load(Ordering::SeqCst);
    let have = {
        let earlier = lock(&state.earlier);
        let have = earlier.as_ref().map(|e| (e.rev == rev && e.case == case, e.now.as_ref().is_some_and(|(g, _)| *g == generation)));
        drop(earlier);
        have
    };
    let (have_then, have_now) = have.unwrap_or((false, false));
    let shown_tier = lock(&state.analysis).as_ref().map(|a| a.tier);
    let need_now = shown_tier != Some(1) && !(have_then && have_now);
    if !have_then || need_now {
        let j = job(&state, &case)?;
        let rev2 = rev.clone();
        let (then, now) = tauri::async_runtime::spawn_blocking(move || -> Res<_> {
            let opts = Options { catalog: j.catalog.clone(), names: j.names.clone(), ..Options::new(Tier::One, Level::Function) };
            let made = |m: Model| Analysis { tree: j.tree(&m), model: m, tier: 1, src: j.src.clone(), like: None };
            let then = if have_then {
                None
            } else {
                let sources = flowmap_core::history::sources_at(&j.src, &rev2).map_err(|e| e.to_string())?;
                let root = j.src.canonicalize().map_err(|e| e.to_string())?;
                let m = flowmap_core::analyze_sources(&sources, &root, &j.entry, &opts)
                    .map_err(|e| format!("This use case cannot be read at that commit: {e}"))?;
                Some(made(m))
            };
            let now =
                if need_now { Some(made(flowmap_core::analyze_model(&j.src, &j.entry, &opts).map_err(|e| e.to_string())?)) } else { None };
            Ok((then, now))
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut e = lock(&state.earlier);
        match then {
            Some(then) => *e = Some(Earlier { rev: rev.clone(), case: case.clone(), then, now: now.map(|n| (generation, n)) }),
            None => {
                if let (Some(e), Some(n)) = (e.as_mut(), now) {
                    e.now = Some((generation, n));
                }
            }
        }
    }
    let earlier = lock(&state.earlier);
    let e = earlier.as_ref().ok_or("the comparison was dropped")?;
    let shown = lock(&state.analysis);
    let now = match (&e.now, shown.as_ref()) {
        (_, Some(a)) if a.tier == 1 => a,
        (Some((_, n)), _) => n,
        _ => return Err("nothing is analyzed".into()),
    };
    let set: BTreeSet<String> = open.into_iter().filter(|o| now.tree.nodes.contains_key(o)).collect();
    let comparison = flowmap_core::compare::compare(&e.then.model, &e.then.tree, &now.model, &now.tree, &set);
    drop(shown);
    drop(earlier);
    Ok(comparison)
}

/// Boxes and data of the current use case whose names hold `query` (design: Search).
#[tauri::command]
pub(crate) fn search(state: State<'_, App>, query: String) -> Res<Vec<view::Hit>> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let hits = view::search(&a.model, &a.tree, &query, 30);
    drop(guard);
    Ok(hits)
}

/// The view with every container of box `id` opened as well, so the box shows.
#[tauri::command]
pub(crate) fn reveal(state: State<'_, App>, open: Vec<String>, id: String) -> Res<Shown> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    if !a.tree.nodes.contains_key(&id) {
        return Err(format!("no box {id}"));
    }
    let mut set: BTreeSet<String> = open.into_iter().filter(|o| a.tree.nodes.contains_key(o)).collect();
    a.tree.reveal(&mut set, &id);
    let view = view::view(&a.model, &a.tree, &set);
    drop(guard);
    Ok(Shown { view, open: set.into_iter().collect() })
}

/// What a datum is made from and what it becomes, in the current view.
#[tauri::command]
pub(crate) fn datum_path(state: State<'_, App>, open: Vec<String>, datum: String) -> Res<DatumPath> {
    let guard = lock(&state.analysis);
    let a = guard.as_ref().ok_or("nothing is analyzed")?;
    let set: BTreeSet<String> = open.into_iter().collect();
    let v = view::view(&a.model, &a.tree, &set);
    drop(guard);
    Ok(view::path(&v, &datum))
}

/// The running version, and whether Flowmap looks for updates by itself.
#[tauri::command]
pub(crate) fn update_settings(app: AppHandle, state: State<'_, App>) -> UpdateSettings {
    let setting = state.with_store(|s| s.setting(updates::CHECK_SETTING)).flatten();
    UpdateSettings { version: app.package_info().version.to_string(), auto_check: updates::checks_by_itself(setting.as_deref()) }
}

#[tauri::command]
pub(crate) fn set_update_check(state: State<'_, App>, on: bool) -> Res<()> {
    state
        .with_store(|s| s.set_setting(updates::CHECK_SETTING, if on { "on" } else { "off" }))
        .ok_or_else(|| "the setting could not be saved".to_owned())
}

/// Asks the latest published release whether it is newer than this copy; nothing when it is not.
/// What it finds is kept for `install_update`.
#[tauri::command]
pub(crate) async fn check_update(app: AppHandle, state: State<'_, App>) -> Res<Option<UpdateOffer>> {
    let found = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let offer =
        found.as_ref().map(|u| UpdateOffer { version: u.version.clone(), current: u.current_version.clone(), notes: u.body.clone() });
    *lock(&state.update) = found;
    Ok(offer)
}

/// Downloads `version`, the release the webview offered, verifies its signature, installs it and
/// restarts Flowmap; `progress` hears how far the download has got. A check that answered since
/// the offer may have replaced it: then nothing installs. Returns only if it fails.
#[tauri::command]
pub(crate) async fn install_update(app: AppHandle, state: State<'_, App>, version: String, progress: Channel<UpdateProgress>) -> Res<()> {
    let held = lock(&state.update).clone();
    updates::still_on_offer(held.as_ref().map(|u| u.version.as_str()), &version)?;
    let update = held.ok_or("no update to install: check for updates first")?;
    let mut received: u64 = 0;
    update
        .download_and_install(
            |chunk, total| {
                received = received.saturating_add(u64::try_from(chunk).unwrap_or(u64::MAX));
                // The webview may have gone; the download goes on.
                drop(progress.send(UpdateProgress::of(received, total)));
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_shown_use_case_leaves_another_one_opening() {
        let dir = std::env::temp_dir().join(format!("flowmap-app-remove-opening-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let config =
            "[a]\nsource = \"src\"\nentry = \"a.ts#f\"\nactor = \"User\"\n\n[b]\nsource = \"src\"\nentry = \"b.ts#g\"\nactor = \"User\"\n";
        std::fs::write(dir.join(project::CONFIG), config).unwrap();
        let state = App::default();
        *lock(&state.project) = Some(project::Project::open(&dir).unwrap());
        *lock(&state.root) = Some(root_of(&state));
        // "b" is on screen while "a" opens: removing "b" must not supersede "a".
        *lock(&state.case) = Some("b".into());
        let opening = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&state.analyzing) = Some((opening, "a".into()));
        project::remove_use_case(&dir, "b").unwrap();
        let opened = reread(&state, &root_of(&state), &Took::Removed("b")).unwrap();
        assert_eq!(opened.last_case, None);
        assert_eq!(state.generation.load(Ordering::SeqCst), opening);
        assert_eq!(*lock(&state.analyzing), Some((opening, "a".into())));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn removing_the_use_case_opening_stops_it_whatever_is_shown() {
        // "a" on screen, or nothing (the system view), while "b" opens: removing "b" supersedes it.
        for shown in [Some("a"), None] {
            let (dir, state) = installed(&format!("remove-the-opening-{}", shown.is_some()));
            *lock(&state.case) = shown.map(str::to_owned);
            let opening = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
            *lock(&state.analyzing) = Some((opening, "b".into()));
            project::remove_use_case(&dir, "b").unwrap();
            let opened = reread(&state, &root_of(&state), &Took::Removed("b")).unwrap();
            assert_eq!(opened.last_case.as_deref(), shown);
            assert!(!crate::keeps_compiler(opening, state.generation.load(Ordering::SeqCst)));
            assert_eq!(*lock(&state.analyzing), None);
            assert_eq!(lock(&state.case).as_deref(), shown);
            drop(std::fs::remove_dir_all(dir));
        }
    }

    #[test]
    fn a_use_case_opened_before_the_cleanup_keeps_its_analysis() {
        // "a" was removed and "b" finished opening before the cleanup ran: "b" stays analyzed.
        let state = App::default();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src, like: None });
        *lock(&state.case) = Some("b".into());
        let root = PathBuf::from("/project");
        *lock(&state.root) = Some(root.clone());
        let generation = state.generation.load(Ordering::SeqCst);
        forget_removed(&state, &root, Some("a"), true);
        assert!(lock(&state.analysis).is_some());
        assert_eq!(state.generation.load(Ordering::SeqCst), generation);
    }

    #[test]
    fn a_removed_use_case_that_finished_opening_before_the_cleanup_is_forgotten() {
        // "a" was opening while "b" was shown; it stored its analysis after the removal read the use cases.
        let state = App::default();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src, like: None });
        *lock(&state.case) = Some("a".into());
        let root = PathBuf::from("/project");
        *lock(&state.root) = Some(root.clone());
        let generation = state.generation.load(Ordering::SeqCst);
        forget_removed(&state, &root, Some("a"), false);
        assert_eq!(*lock(&state.case), None);
        assert!(lock(&state.analysis).is_none());
        assert!(!crate::keeps_compiler(generation, state.generation.load(Ordering::SeqCst)));
    }

    #[test]
    fn a_removed_use_case_that_finished_opening_leaves_another_opening_be() {
        // "a" finished opening after the removal read the use cases, and "c" is opening now.
        let state = App::default();
        *lock(&state.case) = Some("a".into());
        let root = PathBuf::from("/project");
        *lock(&state.root) = Some(root.clone());
        let opening = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&state.analyzing) = Some((opening, "c".into()));
        forget_removed(&state, &root, Some("a"), false);
        assert_eq!(*lock(&state.case), None);
        assert_eq!(state.generation.load(Ordering::SeqCst), opening);
        assert_eq!(*lock(&state.analyzing), Some((opening, "c".into())));
    }

    #[test]
    fn a_cleanup_leaves_a_project_opened_since_alone() {
        // The removal was in an older project; the one opened since is opening its own "b".
        let state = App::default();
        *lock(&state.root) = Some(PathBuf::from("/opened-since"));
        *lock(&state.case) = Some("a".into());
        let opening = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&state.analyzing) = Some((opening, "b".into()));
        forget_removed(&state, std::path::Path::new("/removed-in"), Some("b"), true);
        assert_eq!(state.generation.load(Ordering::SeqCst), opening);
        assert_eq!(*lock(&state.analyzing), Some((opening, "b".into())));
        assert_eq!(lock(&state.case).as_deref(), Some("a"));
    }

    #[test]
    fn a_removed_use_case_is_no_longer_shown() {
        let dir = std::env::temp_dir().join(format!("flowmap-app-remove-shown-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let config =
            "[a]\nsource = \"src\"\nentry = \"a.ts#f\"\nactor = \"User\"\n\n[b]\nsource = \"src\"\nentry = \"b.ts#g\"\nactor = \"User\"\n";
        std::fs::write(dir.join(project::CONFIG), config).unwrap();
        let state = App::default();
        *lock(&state.project) = Some(project::Project::open(&dir).unwrap());
        *lock(&state.root) = Some(root_of(&state));
        *lock(&state.case) = Some("b".into());
        // Its analysis is on screen, and a re-analysis of it may be running.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src, like: None });
        let running = state.generation.load(Ordering::SeqCst);
        *lock(&state.analyzing) = Some((running, "b".into()));
        project::remove_use_case(&dir, "b").unwrap();
        let opened = reread(&state, &root_of(&state), &Took::Removed("b")).unwrap();
        assert_eq!(opened.last_case, None);
        assert_eq!(*lock(&state.case), None);
        // The running one stores nothing, and a refresh draws nothing of it.
        assert!(!crate::keeps_compiler(running, state.generation.load(Ordering::SeqCst)));
        assert_eq!(*lock(&state.analyzing), None);
        assert!(lock(&state.analysis).is_none());
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_started_use_case_reads_back_when_the_catalog_does_not() {
        let (dir, state) = installed("start-broken-catalog");
        std::fs::write(dir.join(project::CATALOG), "[[exchange]\nnot toml").unwrap();
        project::append_use_cases(&dir, &[("c", "[c]\nsource = \"src\"\nentry = \"c.ts#h\"\nactor = \"Queue\"\n")]).unwrap();
        let opened = reread(&state, &root_of(&state), &Took::Started("c")).unwrap();
        assert!(opened.cases.iter().any(|c| c.id == "c"));
        assert!(lock(&state.project).as_ref().unwrap().cases.contains_key("c"));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_use_case_change_is_refused_when_another_project_is_open() {
        let (dir, state) = installed("reread-other-root");
        let other = dir.join("elsewhere");
        assert!(reread(&state, &other, &Took::Removed("b")).is_err());
        assert!(lock(&state.project).as_ref().unwrap().cases.contains_key("b"));
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_start_is_refused_when_the_call_now_hands_another_function() {
        let (dir, state) = installed("start-changed");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "worker.ts#main", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        let key = model.unknown_calls().iter().find(|u| u.site == "worker.ts:7").and_then(|u| u.keys.first().cloned()).unwrap();
        let like = lock(&state.project).as_ref().unwrap().cases.get("a").cloned();
        let analyzed = lock(&state.project).as_ref().unwrap().inside("src").unwrap();
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src: analyzed, like });
        *lock(&state.case) = Some("a".into());
        let from = StartFrom::Call { site: "worker.ts:7".into(), key, arg: 1 };
        // Shown before an edit: the call's function then started at its line.
        let shown = Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:7".into()), title: "process".into(), shown: 0 };
        assert!(start_case(&state, &from, &shown, "Digest", "Queue").is_err());
        assert!(!std::fs::read_to_string(dir.join(project::CONFIG)).unwrap().contains("digest"));
        let now = Draft { site: Some("worker.ts:digest".into()), title: "process digest".into(), ..shown };
        assert_eq!(start_case(&state, &from, &now, "Digest", "Queue").unwrap().id, "digest");
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_start_is_refused_once_the_analysis_it_was_drawn_from_is_replaced() {
        let (dir, state) = installed("start-retargeted");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "worker.ts#main", "actor": "Host"}"#).unwrap();
        let analyzed = lock(&state.project).as_ref().unwrap().inside("src").unwrap();
        let like = lock(&state.project).as_ref().unwrap().cases.get("a").cloned();
        let analysis = || {
            let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
            let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
            Analysis { model, tree, tier: 1, src: analyzed.clone(), like: like.clone() }
        };
        state.show(analysis(), Some("a".into()));
        let key = lock(&state.analysis)
            .as_ref()
            .and_then(|a| a.model.unknown_calls().iter().find(|u| u.site == "worker.ts:10").and_then(|u| u.keys.first().cloned()))
            .unwrap();
        let from = StartFrom::Call { site: "worker.ts:10".into(), key, arg: 0 };
        let then = draft_shown(&state, &from).unwrap();
        // A re-analysis since: its line may hold another function now (`queue.later(b => erase(b))` put there),
        // drafted with the same entry, site, title and text for its argument.
        state.show(analysis(), None);
        let before = std::fs::read_to_string(dir.join(project::CONFIG)).unwrap();
        assert!(start_case(&state, &from, &then, "Later", "Queue").is_err());
        assert_eq!(std::fs::read_to_string(dir.join(project::CONFIG)).unwrap(), before);
        let now = draft_shown(&state, &from).unwrap();
        assert_eq!(start_case(&state, &from, &now, "Later", "Queue").unwrap().id, "later");
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_start_is_refused_when_the_use_case_changed_since_it_was_analyzed() {
        let (dir, state) = installed("start-moved");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "worker.ts#main", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        let key = model.unknown_calls().iter().find(|u| u.site == "worker.ts:7").and_then(|u| u.keys.first().cloned()).unwrap();
        // Analyzed while `a` read `source = "app"`; the project now says `src`, and its re-run has not finished.
        let mut then = lock(&state.project).as_ref().unwrap().cases.get("a").cloned().unwrap();
        then.source = "app".into();
        let analyzed = lock(&state.project).as_ref().unwrap().inside("src").unwrap();
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src: analyzed, like: Some(then) });
        *lock(&state.case) = Some("a".into());
        let from = StartFrom::Call { site: "worker.ts:7".into(), key, arg: 1 };
        let shown =
            Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:digest".into()), title: "process digest".into(), shown: 0 };
        let before = std::fs::read_to_string(dir.join(project::CONFIG)).unwrap();
        assert!(start_case(&state, &from, &shown, "Digest", "Queue").is_err());
        assert_eq!(std::fs::read_to_string(dir.join(project::CONFIG)).unwrap(), before);
        // An analysis kept with no use case read (a suggestion's) is refused too.
        lock(&state.analysis).as_mut().unwrap().like = None;
        assert!(start_case(&state, &from, &shown, "Digest", "Queue").is_err());
        assert_eq!(std::fs::read_to_string(dir.join(project::CONFIG)).unwrap(), before);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_start_is_refused_when_another_project_was_opened_since_the_analysis() {
        // Analyzed in project A; project B, with a use case of the same id and folder, opened meanwhile.
        let (other, _) = installed("start-analyzed-elsewhere");
        let (dir, state) = installed("start-opened-meanwhile");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "worker.ts#main", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        let key = model.unknown_calls().iter().find(|u| u.site == "worker.ts:7").and_then(|u| u.keys.first().cloned()).unwrap();
        let like = lock(&state.project).as_ref().unwrap().cases.get("a").cloned();
        let analyzed = project::Project::open(&other).unwrap().inside("src").unwrap();
        *lock(&state.analysis) = Some(Analysis { model, tree, tier: 1, src: analyzed, like });
        *lock(&state.case) = Some("a".into());
        let from = StartFrom::Call { site: "worker.ts:7".into(), key, arg: 1 };
        let shown =
            Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:digest".into()), title: "process digest".into(), shown: 0 };
        let before = std::fs::read_to_string(dir.join(project::CONFIG)).unwrap();
        assert!(start_case(&state, &from, &shown, "Digest", "Queue").is_err());
        assert_eq!(std::fs::read_to_string(dir.join(project::CONFIG)).unwrap(), before);
        drop(std::fs::remove_dir_all(dir));
        drop(std::fs::remove_dir_all(other));
    }

    /// The root of the project open in `state`, as the commands take it.
    fn root_of(state: &App) -> PathBuf {
        lock(&state.project).as_ref().unwrap().root.clone()
    }

    /// A folder with use cases `a` and `b`, its project installed in a fresh `App`.
    fn installed(name: &str) -> (PathBuf, App) {
        let dir = std::env::temp_dir().join(format!("flowmap-app-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join(".flowmap")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let config =
            "[a]\nsource = \"src\"\nentry = \"a.ts#f\"\nactor = \"User\"\n\n[b]\nsource = \"src\"\nentry = \"b.ts#g\"\nactor = \"User\"\n";
        std::fs::write(dir.join(project::CONFIG), config).unwrap();
        let state = App::default();
        *lock(&state.project) = Some(project::Project::open(&dir).unwrap());
        *lock(&state.root) = Some(root_of(&state));
        (dir, state)
    }

    #[test]
    fn a_use_case_change_leaves_a_pending_hand_edit_to_the_watcher() {
        let (dir, state) = installed("pending-edit");
        std::fs::write(dir.join(project::CATALOG), "[[exchange]]\nmodule = \"db\"\nfunction = \"query\"\nactor = \"Database\"\n").unwrap();
        let config = concat!(
            "[a]\nsource = \"src\"\nentry = \"a.ts#other\"\nactor = \"User\"\n\n",
            "[b]\nsource = \"src\"\nentry = \"b.ts#g\"\nactor = \"User\"\n",
        );
        std::fs::write(dir.join(project::CONFIG), config).unwrap();
        project::rename_use_case(&dir, "b", "Bee").unwrap();
        let opened = reread(&state, &root_of(&state), &Took::Renamed("b", "Bee")).unwrap();
        assert_eq!(opened.cases.iter().find(|c| c.id == "b").map(|c| c.title.as_str()), Some("Bee"));
        let on_disk = project::Project::open(&dir).unwrap();
        let guard = lock(&state.project);
        let p = guard.as_ref().unwrap();
        assert_eq!(p.cases.get("a").map(|c| c.entry.entry.as_str()), Some("a.ts#f"));
        assert!(!p.same_settings(&on_disk));
        drop(guard);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_repointed_use_case_takes_its_new_entry_and_leaves_a_pending_hand_edit() {
        let (dir, state) = installed("repointed");
        let config = "[a]\nsource = \"src\"\nentry = \"a.ts#other\"\nactor = \"User\"\n\n[b]\nsource = \"src\"\nentry = \"b.ts#g\"\nactor = \"User\"\n";
        std::fs::write(dir.join(project::CONFIG), config).unwrap();
        project::repoint_use_case(
            &dir,
            "b",
            &project::Checked { source: "src", event: None, entry: "b.ts#g", site: None },
            "c.ts#h",
            Some("c.ts:3"),
        )
        .unwrap();
        reread(&state, &root_of(&state), &Took::Repointed("b")).unwrap();
        let guard = lock(&state.project);
        let p = guard.as_ref().unwrap();
        let b = &p.cases["b"];
        assert_eq!((b.entry.entry.as_str(), b.entry.site.as_deref()), ("c.ts#h", Some("c.ts:3")));
        assert_eq!(p.cases.get("a").map(|c| c.entry.entry.as_str()), Some("a.ts#f"));
        drop(guard);
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_use_case_change_forgets_the_earlier_commit() {
        let (dir, state) = installed("forget-earlier");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src");
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{"entry": "app.ts#onSubmit", "actor": "Host"}"#).unwrap();
        let model = flowmap_core::analyze_model(&src, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        *lock(&state.earlier) =
            Some(Earlier { rev: "abcd".into(), case: "b".into(), then: Analysis { model, tree, tier: 1, src, like: None }, now: None });
        project::remove_use_case(&dir, "b").unwrap();
        reread(&state, &root_of(&state), &Took::Removed("b")).unwrap();
        assert!(lock(&state.earlier).is_none());
        drop(std::fs::remove_dir_all(dir));
    }

    #[test]
    fn a_run_with_a_broken_file_leaves_the_facts_incomplete() {
        let tmp = std::env::temp_dir().join(format!("flowmap-facts-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&tmp));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("app.ts"), "export function onSubmit(name: string) {\n  return name;\n}\n").unwrap();
        let entry: flowmap_core::Entry = serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap();
        let opts = Options::new(Tier::One, Level::Function);
        let ran = |model| Ran { id: "a".into(), title: "a".into(), seen: Some(Seen::of("a", ".", &model)) };
        let clean = flowmap_core::analyze_model(&tmp, &entry, &opts).unwrap();
        assert!(across_of(&[ran(clean)]).complete);
        std::fs::write(tmp.join("draft.ts"), "export const x = {\n  a: (\n}\n").unwrap();
        let broken = flowmap_core::analyze_model(&tmp, &entry, &opts).unwrap();
        drop(std::fs::remove_dir_all(&tmp));
        assert_eq!(broken.diagnostics.broken.len(), 1);
        assert!(!across_of(&[ran(broken)]).complete);
    }

    #[test]
    fn one_walk_of_every_use_case_gives_both_the_unknown_calls_and_the_system_cases() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
        let entry = flowmap_core::Entry::load(&dir.join("use-case.json")).unwrap();
        let model = flowmap_core::analyze_model(&dir.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let touches = model.touches();
        let unknown = model.unknown_calls().to_vec();
        let ran = |id: &str, seen| Ran { id: id.into(), title: "T".into(), seen };
        let a = across_of(&[ran("a", Some(Seen::of("a", "src", &model))), ran("broken", None)]);
        assert_eq!(a.facts.iter().map(|f| (f.id.as_str(), f.unknown.clone())).collect::<Vec<_>>(), [("a", unknown)]);
        assert!(!a.complete);
        let cases: Vec<_> = a.cases.iter().map(|c| (c.id.as_str(), c.title.as_str(), c.touches.clone())).collect();
        assert_eq!(cases, [("a", "T", touches), ("broken", "T", Vec::new())]);
    }

    #[test]
    fn a_try_overtaken_by_a_stop_a_project_or_a_newer_try_is_not_kept() {
        let state = App::default();
        let job = Job {
            src: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src"),
            source: ".".into(),
            tsconfig: None,
            entry: serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap(),
            name: "src".into(),
            catalog: flowmap_core::builtin_catalog(),
            names: flowmap_core::flow::Names::default(),
            groups: flowmap_core::groups::Groups::default(),
            like: None,
        };
        let tried = |id: &str| find::Trying::run(id, &job).unwrap();
        // A repair try begun before the person stopped it, or re-pointed, or opened a project.
        let stopped = find::begin(&state.try_generation);
        find::stop(&state.trying, &state.try_generation);
        keep_try(&state, stopped, tried("repair:a:app.ts#onSubmit@")).unwrap_err();
        assert!(lock(&state.trying).is_none());
        // Of two tries, the newer one is kept and the older one, finishing late, is not.
        let older = find::begin(&state.try_generation);
        let newer = find::begin(&state.try_generation);
        keep_try(&state, newer, tried("repair:b:app.ts#onSubmit@")).unwrap();
        keep_try(&state, older, tried("repair:a:app.ts#onSubmit@")).unwrap_err();
        assert_eq!(lock(&state.trying).as_ref().map(|t| t.id.clone()), Some("repair:b:app.ts#onSubmit@".to_owned()));
    }

    #[test]
    fn a_repair_try_a_newer_check_no_longer_offers_is_not_kept() {
        let state = App::default();
        let job = Job {
            src: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src"),
            source: ".".into(),
            tsconfig: None,
            entry: serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap(),
            name: "src".into(),
            catalog: flowmap_core::builtin_catalog(),
            names: flowmap_core::flow::Names::default(),
            groups: flowmap_core::groups::Groups::default(),
            like: None,
        };
        let health = |candidates: Vec<flowmap_core::check::Candidate>| Health {
            id: "a".into(),
            entry: "old.ts#onSubmit".into(),
            site: None,
            problem: Some("old.ts is not in the folder".into()),
            candidates,
            key_site: None,
        };
        let offered = flowmap_core::check::Candidate { entry: "app.ts#onSubmit".into(), site: None, why: String::new() };
        let id = upkeep::repair_id("a", "app.ts#onSubmit", None);
        // The try begins while the check offers its place; a newer check that does not ends first.
        let seq = lock(&state.health).begin();
        assert!(lock(&state.health).finish(seq, "/p", Some("/p"), vec![health(vec![offered.clone()])]));
        let at = find::begin(&state.try_generation);
        let seq = lock(&state.health).begin();
        assert!(lock(&state.health).finish(seq, "/p", Some("/p"), vec![health(Vec::new())]));
        keep_repair(&state, Some("/p"), at, find::Trying::run(&id, &job).unwrap()).unwrap_err();
        assert!(lock(&state.trying).is_none());
        // Still offered, it is kept.
        let seq = lock(&state.health).begin();
        assert!(lock(&state.health).finish(seq, "/p", Some("/p"), vec![health(vec![offered])]));
        let at = find::begin(&state.try_generation);
        keep_repair(&state, Some("/p"), at, find::Trying::run(&id, &job).unwrap()).unwrap();
        assert_eq!(lock(&state.trying).as_ref().map(|t| t.id.clone()), Some(id));
    }

    #[test]
    fn a_published_check_lets_go_only_a_try_it_no_longer_offers() {
        let state = App::default();
        let job = Job {
            src: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/basic/src"),
            source: ".".into(),
            tsconfig: None,
            entry: serde_json::from_str(r#"{ "entry": "app.ts#onSubmit", "actor": "Host" }"#).unwrap(),
            name: "src".into(),
            catalog: flowmap_core::builtin_catalog(),
            names: flowmap_core::flow::Names::default(),
            groups: flowmap_core::groups::Groups::default(),
            like: None,
        };
        let health = |candidates: Vec<flowmap_core::check::Candidate>| Health {
            id: "a".into(),
            entry: "old.ts#onSubmit".into(),
            site: None,
            problem: Some("old.ts is not in the folder".into()),
            candidates,
            key_site: None,
        };
        let offered = flowmap_core::check::Candidate { entry: "app.ts#onSubmit".into(), site: None, why: String::new() };
        let id = upkeep::repair_id("a", "app.ts#onSubmit", None);
        let at = find::begin(&state.try_generation);
        keep_try(&state, at, find::Trying::run(&id, &job).unwrap()).unwrap();
        // A check that still offers the place keeps the try.
        let seq = lock(&state.health).begin();
        assert!(publish_check(&state, seq, "/p", Some("/p"), &mut [health(vec![offered.clone()])]));
        assert_eq!(lock(&state.trying).as_ref().map(|t| t.id.clone()), Some(id.clone()));
        // An older check, overtaken by a newer one, is not kept and leaves the try alone.
        let older = lock(&state.health).begin();
        let newer = lock(&state.health).begin();
        assert!(publish_check(&state, newer, "/p", Some("/p"), &mut [health(vec![offered])]));
        assert!(!publish_check(&state, older, "/p", Some("/p"), &mut [health(Vec::new())]));
        assert_eq!(lock(&state.trying).as_ref().map(|t| t.id.clone()), Some(id));
        // A check that no longer offers it lets it go.
        let seq = lock(&state.health).begin();
        assert!(publish_check(&state, seq, "/p", Some("/p"), &mut [health(Vec::new())]));
        assert!(lock(&state.trying).is_none());
    }

    #[test]
    fn a_key_site_declined_while_a_check_runs_is_not_offered_again() {
        let state = App::default();
        let db = std::env::temp_dir().join(format!("flowmap-app-declined-{}.sqlite", std::process::id()));
        drop(std::fs::remove_file(&db));
        *lock(&state.store) = Some(Store::open(&db).unwrap());
        let seq = lock(&state.health).begin();
        // The person declines after the check read the setting, before it is published.
        state.with_store(|s| s.set_setting(&upkeep::declined("/p", "a"), "1")).unwrap();
        let offered = Health {
            id: "a".into(),
            entry: "app.ts#main".into(),
            site: Some("app.ts:3".into()),
            problem: None,
            candidates: Vec::new(),
            key_site: Some("app.ts:save".into()),
        };
        let mut found = [offered];
        assert!(publish_check(&state, seq, "/p", Some("/p"), &mut found));
        assert_eq!(lock(&state.health).of(Some("/p"), "a").map(|h| h.key_site.clone()), Some(None));
        assert_eq!(found.first().map(|h| h.key_site.clone()), Some(None));
        drop(std::fs::remove_file(db));
    }

    /// A run over the system fixture, with the queue client a sink, as a try would make it.
    fn tried(entry: &str, actor: &str) -> find::Trying {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
        let queue = "[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n";
        let job = Job {
            src,
            source: ".".into(),
            tsconfig: None,
            entry: flowmap_core::Entry { entry: entry.into(), actor: actor.into(), event: None, site: None, language: None },
            name: "src".into(),
            catalog: flowmap_core::builtin_catalog().with(flowmap_core::catalog::Catalog::parse(queue).unwrap()),
            names: flowmap_core::flow::Names::default(),
            groups: flowmap_core::groups::Groups::default(),
            like: None,
        };
        find::Trying::run(entry, &job).unwrap()
    }

    #[test]
    fn a_try_begins_before_its_suggestion_is_read() {
        let state = App::default();
        // Reading fails here (no suggestions): the try has begun all the same, so a stop that
        // came while it read is newer than it, and a finished run of it is not kept.
        let before = state.try_generation.load(Ordering::SeqCst);
        assert!(try_job(&state, "users").is_err());
        assert_eq!(state.try_generation.load(Ordering::SeqCst), before + 1);
        let at = before + 1;
        find::stop(&state.trying, &state.try_generation);
        assert!(!find::install_if_current(&state.trying, &state.try_generation, at, tried("decide.ts#onDecide", "Client")));
        assert!(lock(&state.trying).is_none());
    }

    #[test]
    fn a_box_on_screen_points_a_use_case_only_from_the_folder_it_was_analyzed_in() {
        let saved = tried("deliver.ts#DeliveryStage.handle", "Queue");
        let a = Analysis { model: saved.model, tree: saved.tree, tier: 1, src: PathBuf::from("/p/src"), like: None };
        assert!(shown_tree(Some(&a), Some(std::path::Path::new("/p/src"))).is_some());
        // The use case's folder changed and its run failed: the diagram up is of the old folder.
        assert!(shown_tree(Some(&a), Some(std::path::Path::new("/p/web"))).is_none());
        assert!(shown_tree(Some(&a), None).is_none());
        assert!(shown_tree(None, Some(std::path::Path::new("/p/src"))).is_none());
    }

    #[test]
    fn the_inspector_answers_from_the_try_while_one_is_shown() {
        let state = App::default();
        let saved = tried("deliver.ts#DeliveryStage.handle", "Queue");
        *lock(&state.analysis) = Some(Analysis { model: saved.model, tree: saved.tree, tier: 1, src: PathBuf::new(), like: None });
        let t = tried("decide.ts#onDecide", "Client");
        let decide = t.tree.nodes.keys().find(|k| k.ends_with("#onDecide")).unwrap().clone();
        let expected = t.model.code_of(&decide).unwrap();
        *lock(&state.trying) = Some(t);
        let target = CodeTarget::Box { id: decide };
        assert_eq!(places_shown(&state, &target, vec![]).unwrap(), std::slice::from_ref(&expected));
        let (path, line) = code_at(&state, &target, vec![], 0).unwrap();
        let (rel, at) = expected.rsplit_once(':').unwrap();
        assert!(path.ends_with(rel), "{path:?}");
        assert_eq!(line.to_string(), at);
        let hits = provenance_shown(&state, &CodeTarget::Box { id: "actor:Queue".into() }, vec![]).unwrap();
        assert!(hits.iter().any(|p| p.hit.function == "QueueClient.add" && !p.builtin), "{:?}", hits.len());
        // Back: the saved use case answers again.
        find::stop(&state.trying, &state.try_generation);
        assert!(places_shown(&state, &target, vec![]).unwrap().is_empty());
    }
}
