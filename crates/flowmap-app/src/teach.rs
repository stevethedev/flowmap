//! Teaching Flowmap a call it could not follow (design: Teaching Flowmap): what an entry
//! would change before it is written, and how many calls each key would cover.

use crate::Job;
use crate::project::CatalogRow;
use flowmap_core::catalog::{Catalog, Hit, Teach};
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

/// What provenance is asked of: a box, or the line between two.
pub(crate) enum Target<'a> {
    Box(&'a str),
    Line { asker: &'a str, answerer: &'a str },
}

/// The catalog entries behind `target` in the view with `open` boxes (design: Teaching
/// Flowmap): for a line, those applied at its calls; for an actor, at the calls of the lines
/// that reach it; for a box of the code, those applied inside it.
pub(crate) fn provenance(model: &Model, tree: &Tree, target: &Target<'_>, open: &BTreeSet<String>) -> Vec<Hit> {
    let fold = |b: &str| Tree::fold(b, open);
    let sites: BTreeSet<String> = match target {
        Target::Line { asker, answerer } => model.calls_between(&fold, asker, answerer).into_iter().collect(),
        Target::Box(id) if id.starts_with("actor:") => view::view(model, tree, open)
            .exchanges
            .iter()
            .filter(|x| x.asker == *id || x.answerer == *id)
            .flat_map(|x| model.calls_between(&fold, &x.asker, &x.answerer))
            .collect(),
        Target::Box(id) => {
            return dedup(model.catalog_hits().iter().filter(|h| fold(&h.box_id) == *id));
        }
    };
    dedup(model.catalog_hits().iter().filter(|h| sites.contains(&h.site)))
}

/// One hit per entry: the first site it was applied at.
fn dedup<'h>(hits: impl Iterator<Item = &'h Hit>) -> Vec<Hit> {
    let mut seen = BTreeSet::new();
    hits.filter(|h| seen.insert((h.kind.clone(), h.module.clone(), h.function.clone()))).cloned().collect()
}

/// What one use case's run says about the catalog: the calls no entry covers, and the
/// entries it applied, where. Kept across use cases as the system view is.
#[derive(Clone, Debug)]
pub(crate) struct Facts {
    pub id: String,
    pub unknown: Vec<UnknownCall>,
    pub hits: Vec<Hit>,
}

impl Facts {
    pub(crate) fn of(id: &str, model: &Model) -> Self {
        Self { id: id.to_owned(), unknown: model.unknown_calls().to_vec(), hits: model.catalog_hits().to_vec() }
    }
}

/// A catalog entry with how much the project uses it: the calls it was applied at and the
/// use cases they are in, across every use case. `None` for a kind the walk does not record
/// (`mutator`): such an entry is never called stale.
#[derive(Clone, Debug, Serialize, ts_rs::TS)]
pub(crate) struct CatalogUse {
    pub row: CatalogRow,
    #[ts(type = "number | null")]
    pub calls: Option<usize>,
    #[ts(type = "number | null")]
    pub use_cases: Option<usize>,
}

/// The catalog panel's list: every entry with its use, and whether every use case ran.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct CatalogList {
    pub entries: Vec<CatalogUse>,
    pub complete: bool,
}

/// A catalog entry behind something on screen, and whether it is Flowmap's own.
#[derive(Serialize, ts_rs::TS)]
pub(crate) struct Provenance {
    pub hit: Hit,
    pub builtin: bool,
}

/// The kinds of entry whose use the walk records as hits.
const RECORDED: [&str; 6] = ["sink", "exchange", "callback", "fluent", "handler", "ignore"];

/// Each row with its use across `facts`.
pub(crate) fn uses(rows: Vec<CatalogRow>, facts: &[Facts]) -> Vec<CatalogUse> {
    rows.into_iter()
        .map(|row| {
            if !RECORDED.contains(&row.kind.as_str()) {
                return CatalogUse { row, calls: None, use_cases: None };
            }
            let mut sites = BTreeSet::new();
            let mut cases = BTreeSet::new();
            for f in facts {
                for h in f.hits.iter().filter(|h| h.kind == row.kind && h.module == row.module && h.function == row.function) {
                    sites.insert(h.site.as_str());
                    cases.insert(f.id.as_str());
                }
            }
            CatalogUse { calls: Some(sites.len()), use_cases: Some(cases.len()), row }
        })
        .collect()
}

/// For each key, the unknown calls across `cases` (each use case's id and its calls) that an
/// entry with it would cover, the files they are in, and the use cases that make them.
pub(crate) fn reach(cases: &[Facts], keys: &[Key]) -> Vec<Reach> {
    keys.iter()
        .map(|k| {
            let probe = Teach::Ignore { module: k.module.clone(), function: k.function.clone() };
            let mut sites = BTreeSet::new();
            let mut users = BTreeSet::new();
            for case in cases {
                for u in &case.unknown {
                    if u.keys.first().is_some_and(|e| probe.covers(&e.module, &e.function)) {
                        sites.insert(u.site.clone());
                        users.insert(case.id.clone());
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
    fn a_taught_entry_point_covers_the_call_it_names_and_changes_nothing_else_here() {
        let teach =
            Teach::EntryPoint { module: "lodash-es".into(), function: "kebabCase".into(), handler: 0, title: None, actor: "Queue".into() };
        let origin = key("lodash-es", "kebabCase");
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:19", &origin)).unwrap();
        assert!(p.covers_origin);
        assert_eq!(p.matched_here, 1);
        assert_eq!(p.gaps_before, p.gaps_after);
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
    fn provenance_names_the_entries_behind_a_line_an_actor_and_a_box() {
        let mut j = job();
        j.catalog = Catalog::builtin()
            .with(Catalog::parse("[[exchange]]\nmodule = \"openai\"\nfunction = \"OpenAI.*.*\"\nactor = \"OpenAI\"\n").unwrap());
        let opts = Options { catalog: j.catalog.clone(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&j.src, &j.entry, &opts).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), &j.name);
        let open: BTreeSet<String> = tree.nodes.keys().cloned().collect();
        let handle = "stage.ts#SummaryStage.handle";
        let names = |t: Target<'_>| -> Vec<String> {
            provenance(&model, &tree, &t, &open).iter().map(|h| format!("{} {} {}", h.kind, h.module, h.function)).collect()
        };
        let openai = ["exchange openai OpenAI.*.*".to_owned()];
        assert_eq!(names(Target::Line { asker: handle, answerer: "actor:OpenAI" }), openai);
        assert_eq!(names(Target::Box("actor:OpenAI")), openai);
        assert_eq!(names(Target::Box(handle)), openai);
        assert!(names(Target::Box("actor:Queue")).is_empty());
    }

    #[test]
    fn reach_counts_calls_files_and_use_cases_per_key() {
        let call = |site: &str, function: &str| UnknownCall {
            site: site.into(),
            box_id: "b".into(),
            keys: flowmap_core::unknown::widen("openai", function),
            callee: String::new(),
            args: Vec::new(),
            starts: Vec::new(),
        };
        let facts = |id: &str, unknown: Vec<UnknownCall>| Facts { id: id.into(), unknown, hits: Vec::new() };
        let cases = vec![
            facts("a", vec![call("x.ts:1", "OpenAI.responses.create"), call("x.ts:5", "OpenAI.files.list")]),
            facts("b", vec![call("y.ts:2", "OpenAI.responses.create"), call("x.ts:1", "OpenAI.responses.create")]),
        ];
        let r = reach(&cases, &[key("openai", "OpenAI.responses.create"), key("openai", "OpenAI.*.*")]);
        assert_eq!(r, [Reach { calls: 2, files: 2, use_cases: 2 }, Reach { calls: 3, files: 2, use_cases: 2 }]);
    }

    #[test]
    fn each_entry_counts_the_calls_and_use_cases_it_was_applied_in() {
        let hit = |site: &str, kind: &str, function: &str| Hit {
            site: site.into(),
            kind: kind.into(),
            module: "openai".into(),
            function: function.into(),
            box_id: "b".into(),
        };
        let facts = [
            Facts {
                id: "a".into(),
                unknown: Vec::new(),
                hits: vec![hit("x.ts:1", "exchange", "OpenAI.*.*"), hit("x.ts:2", "exchange", "OpenAI.*.*")],
            },
            Facts {
                id: "b".into(),
                unknown: Vec::new(),
                hits: vec![hit("x.ts:1", "exchange", "OpenAI.*.*"), hit("y.ts:1", "ignore", "OpenAI.*.*")],
            },
        ];
        let row = |kind: &str, function: &str| CatalogRow {
            kind: kind.into(),
            index: 0,
            module: "openai".into(),
            function: function.into(),
            teach: None,
            text: String::new(),
            builtin: false,
        };
        let used: Vec<(Option<usize>, Option<usize>)> =
            uses(vec![row("exchange", "OpenAI.*.*"), row("sink", "OpenAI.*.*"), row("mutator", "OpenAI.*.*")], &facts)
                .into_iter()
                .map(|u| (u.calls, u.use_cases))
                .collect();
        // Two calls (x.ts:1 counts once), in both use cases; the sink in none, so it is stale;
        // the walk records no use of a mutator, so its count is unknown.
        assert_eq!(used, [(Some(2), Some(2)), (Some(0), Some(0)), (None, None)]);
    }
}
