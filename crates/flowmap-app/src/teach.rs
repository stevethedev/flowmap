//! Teaching Flowmap a call it could not follow (design: Teaching Flowmap): what an entry
//! would change before it is written, and how many calls each key would cover.

use crate::Job;
use flowmap_core::catalog::{Catalog, Teach};
use flowmap_core::compare::Comparison;
use flowmap_core::flow::Model;
use flowmap_core::unknown::{Key, UnknownCall};
use flowmap_core::view::{self, Tree, View};
use flowmap_core::{Level, Options, Tier};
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
/// and a preview must not disturb the one kept for the use case on screen.
pub(crate) fn preview(job: &Job, teach: &Teach, open: &BTreeSet<String>, origin: (&str, &Key)) -> Result<Preview, String> {
    let run = |catalog: Catalog| -> Result<(Model, Tree), String> {
        let opts = Options { catalog, names: job.names.clone(), ..Options::new(Tier::One, Level::Function) };
        let m = flowmap_core::analyze_model(&job.src, &job.entry, &opts).map_err(|e| e.to_string())?;
        let tree = Tree::from_trace(&m.trace_at(Level::Function), &job.name);
        Ok((m, tree))
    };
    let entry = Catalog::parse(&teach.to_toml("preview").map_err(|e| e.to_string())?)?;
    let (before, before_tree) = run(job.catalog.clone())?;
    let (after, after_tree) = run(job.catalog.clone().with(entry))?;
    let open: BTreeSet<String> = open.iter().filter(|o| after_tree.nodes.contains_key(*o)).cloned().collect();
    let is_origin = |u: &UnknownCall| u.site == origin.0 && u.keys.first() == Some(origin.1);
    let covers_origin = before.unknown_calls().iter().any(is_origin) && !after.unknown_calls().iter().any(is_origin);
    let matched_here =
        before.unknown_calls().iter().filter(|u| u.keys.first().is_some_and(|k| teach.covers(&k.module, &k.function))).count();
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
            let mut sites = BTreeSet::new();
            let mut users = BTreeSet::new();
            for case in cases {
                for u in &case.calls {
                    if u.keys.first().is_some_and(|e| probe.covers(&e.module, &e.function)) {
                        sites.insert(project_site(&case.source, &u.site));
                        users.insert(case.id.as_str());
                    }
                }
            }
            let files: BTreeSet<&str> = sites.iter().map(|s| s.rsplit_once(':').map_or(s.as_str(), |(f, _)| f)).collect();
            Reach { calls: sites.len(), files: files.len(), use_cases: users.len() }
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
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:18", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
        assert!(p.view.boxes.iter().any(|b| b.id == "actor:OpenAI"), "{:?}", p.view.boxes);
        assert!(p.comparison.boxes.iter().any(|b| b.id == "actor:OpenAI"), "{:?}", p.comparison);
    }

    #[test]
    fn an_entry_that_matches_nothing_covers_nothing() {
        let teach = Teach::Fluent { module: "openai".into(), function: "Nope.x".into() };
        let origin = key("openai", "OpenAI.responses.create");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:18", &origin)).unwrap();
        assert!(!p.covers_origin);
        assert_eq!(p.matched_here, 0);
        assert!(p.comparison.is_empty(), "{:?}", p.comparison);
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
    }
}
