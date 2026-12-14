//! Starting a use case here (design: Teaching Flowmap): from a function's box, or from a
//! function an unknown call is handed. The webview names a box id or a call site, never a
//! path; the entry is read from the analysis on screen.

use crate::project::UseCase;
use flowmap_core::flow::Model;
use flowmap_core::view::{BoxKind, Tree};
use serde::{Deserialize, Serialize};

/// Where a use case starts, as the webview names it.
#[derive(Clone, Debug, Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum StartFrom {
    /// A function's box.
    Box { id: String },
    /// The function argument `arg` of the unknown call at `site`.
    Call { site: String, arg: usize },
}

/// The use case that would start there, before the person names it and its actor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct Draft {
    pub entry: String,
    pub site: Option<String>,
    /// The function's name, or the call's and its key: what the person sees first.
    pub title: String,
}

/// The draft for `from` in the analysis on screen.
pub(crate) fn draft(model: &Model, tree: &Tree, from: &StartFrom) -> Result<Draft, String> {
    match from {
        StartFrom::Box { id } => {
            let node = tree.nodes.get(id).ok_or("no such box")?;
            if node.kind != BoxKind::Function {
                return Err("a use case starts at a function".into());
            }
            let name = id.split_once('#').map_or(id.as_str(), |(_, n)| n);
            Ok(Draft { entry: id.clone(), site: None, title: name.to_owned() })
        }
        StartFrom::Call { site, arg } => {
            let call = model.unknown_calls().iter().find(|u| &u.site == site).ok_or("that call is no longer here")?;
            let start = call.starts.iter().find(|s| s.arg == *arg).ok_or("that argument is not a function")?;
            let callee = call.callee.rsplit('.').next().unwrap_or(&call.callee);
            // A function of its own by its name; `file:KEY` as the call and its key; `file:line` as the call alone.
            let title = start.site.as_ref().map_or_else(
                || start.entry.split_once('#').map_or(start.entry.as_str(), |(_, n)| n).to_owned(),
                |s| match s.rsplit_once(':') {
                    Some((_, k)) if k.parse::<u32>().is_err() => format!("{callee} {k}"),
                    _ => callee.to_owned(),
                },
            );
            Ok(Draft { entry: start.entry.clone(), site: start.site.clone(), title })
        }
    }
}

/// An id for `title` that `taken` does not hold: its slug, then `-2`, `-3`…
pub(crate) fn id_for(title: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = Some(flowmap_core::suggest::slug(title)).filter(|s| !s.is_empty()).unwrap_or_else(|| "use-case".into());
    if !taken(&base) {
        return base;
    }
    // Each use case takes one id, so fewer than `usize::MAX` are ever taken.
    (2..usize::MAX).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap_or(base)
}

/// The table for a new use case beside `like`: the same folder and tsconfig, its own entry.
pub(crate) fn table(id: &str, title: &str, actor: &str, like: &UseCase, draft: &Draft) -> Result<String, std::fmt::Error> {
    use std::fmt::Write as _;
    let q = |s: &str| toml::Value::String(s.to_owned()).to_string();
    let mut out = String::new();
    writeln!(out, "[{}]\ntitle = {}\nsource = {}", q(id), q(title), q(&like.source))?;
    if let Some(t) = &like.tsconfig {
        writeln!(out, "tsconfig = {}", q(t))?;
    }
    writeln!(out, "entry = {}\nactor = {}", q(&draft.entry), q(actor))?;
    if let Some(site) = &draft.site {
        writeln!(out, "site = {}", q(site))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowmap_core::{Entry, Level, Options, Tier};
    use std::path::PathBuf;

    fn shown() -> (Model, Tree) {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project");
        let entry = Entry::load(&dir.join("use-case.json")).unwrap();
        let m = flowmap_core::analyze_model(&dir.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let tree = Tree::from_trace(&m.trace_at(Level::Function), "src");
        (m, tree)
    }

    fn call(site: &str, arg: usize) -> StartFrom {
        StartFrom::Call { site: site.into(), arg }
    }

    #[test]
    fn a_function_box_starts_a_use_case_named_after_it() {
        let (m, tree) = shown();
        let d = draft(&m, &tree, &StartFrom::Box { id: "worker.ts#main".into() }).unwrap();
        assert_eq!(d, Draft { entry: "worker.ts#main".into(), site: None, title: "main".into() });
        draft(&m, &tree, &StartFrom::Box { id: "worker.ts".into() }).unwrap_err();
        draft(&m, &tree, &StartFrom::Box { id: "nowhere.ts#x".into() }).unwrap_err();
    }

    #[test]
    fn a_function_handed_to_an_unknown_call_starts_at_its_site() {
        let (m, tree) = shown();
        let keyed = draft(&m, &tree, &call("worker.ts:7", 1)).unwrap();
        let want = Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:digest".into()), title: "process digest".into() };
        assert_eq!(keyed, want);
        let lined = draft(&m, &tree, &call("worker.ts:10", 0)).unwrap();
        assert_eq!(lined, Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:10".into()), title: "later".into() });
        let named = draft(&m, &tree, &call("worker.ts:13", 1)).unwrap();
        assert_eq!(named, Draft { entry: "worker.ts#shutdown".into(), site: None, title: "shutdown".into() });
        // "SIGTERM" is not a function; nor is there a call at line 3.
        draft(&m, &tree, &call("worker.ts:13", 0)).unwrap_err();
        draft(&m, &tree, &call("worker.ts:3", 0)).unwrap_err();
    }

    #[test]
    fn ids_come_from_the_title_and_never_repeat() {
        assert_eq!(id_for("process digest", |_| false), "process-digest");
        assert_eq!(id_for("process digest", |id| id == "process-digest" || id == "process-digest-2"), "process-digest-3");
        assert_eq!(id_for("…", |_| false), "use-case");
    }

    #[test]
    fn the_table_sits_beside_the_use_case_it_started_from() {
        let like: UseCase =
            toml::from_str("source = \"app\"\ntsconfig = \"app/tsconfig.json\"\nentry = \"worker.ts#main\"\nactor = \"Host\"\n").unwrap();
        let d = Draft { entry: "worker.ts#main".into(), site: Some("worker.ts:digest".into()), title: String::new() };
        let text = table("digest", "Digest \"jobs\"", "Queue", &like, &d).unwrap();
        let read: toml::Table = toml::from_str(&text).unwrap();
        let case: UseCase = read["digest"].clone().try_into().unwrap();
        assert_eq!(case.title.as_deref(), Some("Digest \"jobs\""));
        assert_eq!((case.source.as_str(), case.tsconfig.as_deref()), ("app", Some("app/tsconfig.json")));
        assert_eq!(
            case.entry,
            Entry { entry: "worker.ts#main".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:digest".into()) }
        );
    }
}
