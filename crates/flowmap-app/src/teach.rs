//! Teaching Flowmap a call it could not follow (design: Teaching Flowmap): what an entry
//! would change before it is written, and how many calls each key would cover.

use crate::Job;
use flowmap_core::catalog::{Catalog, Teach};
use flowmap_core::compare::Comparison;
use flowmap_core::flow::Model;
use flowmap_core::unknown::{Key, UnknownCall};
use flowmap_core::view::{self, Tree, View};
use flowmap_core::{Level, Options, Sources, Tier};
use serde::Serialize;
use std::collections::BTreeSet;

/// The use case on screen with an entry held in memory, against it without.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct Preview {
    /// The view with the entry, for the boxes asked for.
    pub view: View,
    /// What the entry changes in it.
    pub comparison: Comparison,
    /// Whether the call the person started from is no longer unknown.
    pub covers_origin: bool,
    /// Unknown calls in this use case the entry covers.
    pub matched_here: usize,
    pub gaps_before: usize,
    pub gaps_after: usize,
}

/// How far a key reaches across every use case of the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct Reach {
    pub calls: usize,
    pub files: usize,
    pub use_cases: usize,
}

/// Both sides at Tier 1, as Compare reads them: no compiler takes an in-memory catalog,
/// and a preview must not disturb the one kept for the use case on screen. The folder is read
/// once, so a save while it runs cannot pass for the entry's doing.
pub(crate) fn preview(job: &Job, teach: &Teach, open: &BTreeSet<String>, origin: (&str, &Key)) -> Result<Preview, String> {
    let sources = Sources::load(&job.src).map_err(|e| e.to_string())?;
    preview_of(&sources, job, teach, open, origin)
}

/// `preview` of `sources`, read from `job.src`.
fn preview_of(sources: &Sources, job: &Job, teach: &Teach, open: &BTreeSet<String>, origin: (&str, &Key)) -> Result<Preview, String> {
    let run = |catalog: Catalog| -> Result<(Model, Tree), String> {
        let opts = Options { catalog, names: job.names.clone(), ..Options::new(Tier::One, Level::Function) };
        let m = flowmap_core::analyze_sources(sources, &job.src, &job.entry, &opts).map_err(|e| e.to_string())?;
        let tree = Tree::from_trace(&m.trace_at(Level::Function), &job.name);
        Ok((m, tree))
    };
    let entry = Catalog::parse(&teach.to_toml("preview").map_err(|e| e.to_string())?)?;
    let (before, before_tree) = run(job.catalog.clone())?;
    let (after, after_tree) = run(job.catalog.clone().with(entry))?;
    let open: BTreeSet<String> = open.iter().filter(|o| after_tree.nodes.contains_key(*o)).cloned().collect();
    let is_origin = |u: &UnknownCall| u.site == origin.0 && u.keys.first() == Some(origin.1);
    let covers_origin = before.unknown_calls().iter().any(is_origin) && !after.unknown_calls().iter().any(is_origin);
    // What the preview handled, as the walk matched it: a `module = "*"` entry handles calls
    // listed by a package `Teach::covers` would not match (Rule 6.14).
    let left: BTreeSet<(&str, Option<&Key>)> = after.unknown_calls().iter().map(|u| (u.site.as_str(), u.keys.first())).collect();
    let matched_here = before.unknown_calls().iter().filter(|u| !left.contains(&(u.site.as_str(), u.keys.first()))).count();
    let gaps_before = view::view(&before, &before_tree, &open).gaps.len();
    let shown = view::view(&after, &after_tree, &open);
    Ok(Preview {
        comparison: flowmap_core::compare::compare(&before, &before_tree, &after, &after_tree, &open),
        covers_origin,
        matched_here,
        gaps_before,
        gaps_after: shown.gaps.len(),
        view: shown,
    })
}

/// One use case's unknown calls, with the folder its sites are relative to.
#[derive(Clone)]
pub(crate) struct CaseCalls {
    pub id: String,
    /// The use case's source folder, relative to the project.
    pub source: String,
    pub calls: Vec<UnknownCall>,
}

/// `site` (`file:line` within `source`) relative to the project, so use cases reading
/// different folders do not mix their files up, and two reading one file agree on it.
fn project_site(source: &str, site: &str) -> String {
    source.split(['/', '\\']).chain(site.split(['/', '\\'])).filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

/// For each key, the unknown calls across `cases` that an entry with it would cover, the
/// files they are in, and the use cases that make them.
pub(crate) fn reach(cases: &[CaseCalls], keys: &[Key]) -> Vec<Reach> {
    keys.iter()
        .map(|k| {
            let probe = Teach::Ignore { module: k.module.clone(), function: k.function.clone() };
            // A call is its site and its exact key: two calls on one line are two, one call reached
            // by two use cases is one.
            let mut calls = BTreeSet::new();
            let mut users = BTreeSet::new();
            for case in cases {
                for u in &case.calls {
                    if let Some(exact) = u.keys.first()
                        && probe.covers(&exact.module, &exact.function)
                    {
                        calls.insert((project_site(&case.source, &u.site), exact));
                        users.insert(case.id.as_str());
                    }
                }
            }
            let files: BTreeSet<&str> = calls.iter().map(|(s, _)| s.rsplit_once(':').map_or(s.as_str(), |(f, _)| f)).collect();
            Reach { calls: calls.len(), files: files.len(), use_cases: users.len() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn job() -> Job {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
        Job {
            src: dir.join("src"),
            source: "src".into(),
            tsconfig: None,
            entry: flowmap_core::Entry::load(&dir.join("use-case.json")).unwrap(),
            name: "src".into(),
            catalog: Catalog::builtin(),
            names: flowmap_core::flow::Names::default(),
        }
    }

    fn key(module: &str, function: &str) -> Key {
        Key { module: module.into(), function: function.into() }
    }

    #[test]
    fn a_preview_shows_the_actor_an_entry_adds_and_whether_it_covers_the_call() {
        let teach = Teach::Exchange { module: "openai".into(), function: "OpenAI.*.*".into(), actor: "OpenAI".into() };
        let origin = key("openai", "OpenAI.responses.create");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:25", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
        assert!(p.view.boxes.iter().any(|b| b.id == "actor:OpenAI"), "{:?}", p.view.boxes);
        assert!(p.comparison.boxes.iter().any(|b| b.id == "actor:OpenAI"), "{:?}", p.comparison);
    }

    #[test]
    fn both_sides_of_a_preview_read_one_snapshot_of_the_sources() {
        // The sources held in memory, the folder gone from disk: a side reading the disk again fails.
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project/src");
        let files = ["stage.ts", "format.ts"].map(|f| (f.to_owned(), std::fs::read_to_string(dir.join(f)).unwrap()));
        let gone = std::env::temp_dir().join(format!("flowmap-teach-snapshot-{}", std::process::id()));
        let sources = Sources::from_files(&gone, files.to_vec());
        let job = Job { src: gone, ..job() };
        let teach = Teach::Exchange { module: "openai".into(), function: "OpenAI.*.*".into(), actor: "OpenAI".into() };
        let origin = key("openai", "OpenAI.responses.create");
        let p = preview_of(&sources, &job, &teach, &BTreeSet::new(), ("stage.ts:25", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
    }

    #[test]
    fn an_entry_that_matches_nothing_covers_nothing() {
        let teach = Teach::Fluent { module: "openai".into(), function: "Nope.x".into() };
        let origin = key("openai", "OpenAI.responses.create");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:25", &origin)).unwrap();
        assert!(!p.covers_origin);
        assert_eq!(p.matched_here, 0);
        assert!(p.comparison.is_empty(), "{:?}", p.comparison);
    }

    #[test]
    fn a_fluent_entry_covers_a_method_of_a_default_import() {
        let teach = Teach::Fluent { module: "rest-api".into(), function: "get".into() };
        let origin = key("rest-api", "get");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:30", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
    }

    #[test]
    fn a_sink_entry_covers_a_template_tag() {
        let teach =
            Teach::Sink { module: "sql-tag".into(), function: "sql".into(), payload: 0, actor: Some("Database".into()), target_arg: None };
        let origin = key("sql-tag", "sql");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:31", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
        assert!(p.view.boxes.iter().any(|b| b.id == "actor:Database"), "{:?}", p.view.boxes);
    }

    #[test]
    fn matched_here_counts_the_calls_the_preview_handled_even_by_a_method_alone() {
        // `context.dispatch(…)` is listed by its written type, `queue-sdk` `Queue.dispatch`; a
        // `module = "*"` sink handles it by its method alone, which `Teach::covers` cannot see.
        let dir = std::env::temp_dir().join(format!("flowmap-teach-star-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/stage.ts"),
            "import type { Queue } from \"queue-sdk\";\n\
             export function handle(context: Queue, job: { id: string }): void {\n\
             \x20 context.dispatch(\"next\", job);\n\
             }\n",
        )
        .unwrap();
        std::fs::write(dir.join("use-case.json"), r#"{ "entry": "stage.ts#handle", "actor": "Queue" }"#).unwrap();
        let job = Job { src: dir.join("src"), entry: flowmap_core::Entry::load(&dir.join("use-case.json")).unwrap(), ..job() };
        let teach = Teach::Sink { module: "*".into(), function: "dispatch".into(), payload: 1, actor: None, target_arg: Some(0) };
        let origin = key("queue-sdk", "Queue.dispatch");
        let p = preview(&job, &teach, &BTreeSet::new(), ("stage.ts:3", &origin));
        std::fs::remove_dir_all(&dir).unwrap();
        let p = p.unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
    }

    #[test]
    fn reach_counts_calls_files_and_use_cases_per_key() {
        let call = |site: &str, function: &str| UnknownCall {
            site: site.into(),
            box_id: "b".into(),
            keys: flowmap_core::unknown::widen("openai", function),
            callee: String::new(),
            args: Vec::new(),
        };
        let case = |id: &str, source: &str, calls| CaseCalls { id: id.into(), source: source.into(), calls };
        let cases = vec![
            case("a", ".", vec![call("x.ts:1", "OpenAI.responses.create"), call("x.ts:5", "OpenAI.files.list")]),
            case("b", ".", vec![call("y.ts:2", "OpenAI.responses.create"), call("x.ts:1", "OpenAI.responses.create")]),
        ];
        let r = reach(&cases, &[key("openai", "OpenAI.responses.create"), key("openai", "OpenAI.*.*")]);
        assert_eq!(r, [Reach { calls: 2, files: 2, use_cases: 2 }, Reach { calls: 3, files: 2, use_cases: 2 }]);

        // The same file name in two source folders is two files.
        let create = || vec![call("x.ts:1", "OpenAI.responses.create")];
        let apart = [case("a", "a", create()), case("b", "b", create())];
        assert_eq!(reach(&apart, &[key("openai", "OpenAI.*.*")]), [Reach { calls: 2, files: 2, use_cases: 2 }]);
        // One file read from the project root and from its own folder is one call.
        let same = [case("a", ".", vec![call("pkg/x.ts:1", "OpenAI.responses.create")]), case("b", "./pkg/", create())];
        assert_eq!(reach(&same, &[key("openai", "OpenAI.*.*")]), [Reach { calls: 1, files: 1, use_cases: 2 }]);
        // Two different calls on one line are two calls for a key that covers both; the same call in two use cases is one.
        let line = || vec![call("x.ts:1", "OpenAI.responses.create"), call("x.ts:1", "OpenAI.files.list")];
        let both = [case("a", ".", line()), case("b", ".", line())];
        assert_eq!(reach(&both, &[key("openai", "OpenAI.*.*")]), [Reach { calls: 2, files: 1, use_cases: 2 }]);
    }
}
