//! Flowmap's Tauri shell: a thin wrapper that exposes flowmap-core to the webview
//! (design: Process split). Rust owns the truth; the webview owns presentation.
//!
//! Commands take box ids and use-case ids, never paths. The only path comes from the
//! native folder picker, which runs here, not in the webview.

mod project;

use flowmap_core::flow::Model;
use flowmap_core::view::{self, Path as DatumPath, Tree, View};
use flowmap_core::{Level, Options, Tier};
use project::{Project, UseCaseSummary};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
struct App {
    project: Mutex<Option<Project>>,
    analysis: Mutex<Option<Analysis>>,
}

struct Analysis {
    model: Model,
    tree: Tree,
}

#[derive(Serialize, ts_rs::TS)]
struct Opened {
    name: String,
    cases: Vec<UseCaseSummary>,
    /// Why there are no use cases, when there are none.
    problem: Option<String>,
}

#[derive(Serialize, ts_rs::TS)]
struct Analyzed {
    tier: u8,
    millis: u32,
    open: Vec<String>,
    view: View,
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
    match Project::open(root) {
        Ok(p) => {
            let o = Opened {
                name: p.name.clone(),
                cases: p.summaries(),
                problem: None,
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
            }
        }
    }
}

/// The folder named on the command line (`flowmap-app <folder>`), if any.
#[tauri::command]
fn startup(state: State<'_, App>) -> Option<Opened> {
    let root = std::env::args_os().nth(1).map(PathBuf::from)?;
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

/// Analyzes one use case of the open project and returns its top view.
#[tauri::command]
async fn analyze(app: AppHandle, state: State<'_, App>, case: String) -> Res<Analyzed> {
    let (src, tsconfig, entry, name, catalog) = {
        let guard = state.project.lock().unwrap();
        let p = guard.as_ref().ok_or("no project is open")?;
        let c = p.cases.get(&case).ok_or("no such use case")?;
        let src = p.inside(&c.source).map_err(|e| e.to_string())?;
        let tsconfig = match &c.tsconfig {
            Some(t) => Some(p.inside(t).map_err(|e| e.to_string())?),
            None => None,
        };
        let name = src
            .file_name()
            .map_or(p.name.clone(), |n| n.to_string_lossy().into_owned());
        (src, tsconfig, c.entry.clone(), name, p.catalog.clone())
    };
    let tsc = tsc(&app);
    let started = std::time::Instant::now();
    let (analysis, tier) = tauri::async_runtime::spawn_blocking(move || {
        // Tier 2 when the compiler and a tsconfig are at hand; Tier 1 otherwise.
        let tier = if tsc.is_some() && tsconfig.is_some() {
            Tier::Two
        } else {
            Tier::One
        };
        let opts = Options {
            tsconfig,
            tsc,
            catalog,
            ..Options::new(tier, Level::Function)
        };
        let model = flowmap_core::analyze_model(&src, &entry, &opts).map_err(|e| e.to_string())?;
        let tree = Tree::from_trace(&model.trace_at(Level::Function), &name);
        Ok::<_, String>((Analysis { model, tree }, tier))
    })
    .await
    .map_err(|e| e.to_string())??;
    // The top level: the actors and the system as one box (design: Core view).
    let open = BTreeSet::new();
    let v = view::view(&analysis.model, &analysis.tree, &open);
    *state.analysis.lock().unwrap() = Some(analysis);
    Ok(Analyzed {
        tier: if tier == Tier::Two { 2 } else { 1 },
        millis: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        open: open.into_iter().collect(),
        view: v,
    })
}

#[derive(Serialize, ts_rs::TS)]
struct Shown {
    open: Vec<String>,
    view: View,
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
        .invoke_handler(tauri::generate_handler![
            startup,
            open_project,
            analyze,
            toggle,
            datum_path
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
            UseCaseSummary::decl(&cfg),
            Opened::decl(&cfg),
            Analyzed::decl(&cfg),
            Shown::decl(&cfg),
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
