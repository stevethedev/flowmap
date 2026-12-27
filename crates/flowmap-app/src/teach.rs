//! Teaching Flowmap a call it could not follow (design: Teaching Flowmap): what an entry
//! would change before it is written, and how many calls each key would cover.

use crate::Job;
use crate::project::CatalogRow;
use flowmap_core::catalog::{Catalog, Hit, Teach};
use flowmap_core::compare::Comparison;
use flowmap_core::flow::Model;
use flowmap_core::unknown::{Key, UnknownCall};
use flowmap_core::view::{self, Tree, View};
use flowmap_core::{Files, Languages, Level, Options, Tier};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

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
    let sources = Languages::default().load(&job.src).map_err(|e| e.to_string())?;
    preview_of(&sources, job, teach, open, origin)
}

/// `preview` of `sources`, read from `job.src`.
fn preview_of(sources: &Files, job: &Job, teach: &Teach, open: &BTreeSet<String>, origin: (&str, &Key)) -> Result<Preview, String> {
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

/// What provenance is asked of: a box, or the line between two.
pub(crate) enum Target<'a> {
    Box(&'a str),
    Line { asker: &'a str, answerer: &'a str },
}

/// The catalog entries behind `target` in the view with `open` boxes (design: Teaching
/// Flowmap): for a line, those applied at its calls; for an actor, at the calls of the lines
/// that reach it; for a box of the code, those applied inside it. A sink without an actor
/// delivers to the use case's actor and makes no line of its own: what it delivers goes back on
/// the actor's own exchange, so it is behind that actor and every line touching it, when the box
/// that makes the call delivers in the use case (not in setup only).
pub(crate) fn provenance(model: &Model, tree: &Tree, target: &Target<'_>, open: &BTreeSet<String>, own: &Own<'_>) -> Vec<Hit> {
    let fold = |b: &str| Tree::fold(b, open);
    let actor = format!("actor:{}", own.actor);
    // The entry with the hit's key that the walk applied: the first, as `Catalog::sink` finds.
    let actor_less = |h: &Hit| {
        h.kind == "sink"
            && own.catalog.sink.iter().find(|s| s.module == h.module && s.function == h.function).is_some_and(|s| s.actor.is_none())
    };
    let touches_actor = match target {
        Target::Box(id) => *id == actor,
        Target::Line { asker, answerer } => *asker == actor || *answerer == actor,
    };
    let delivered = |h: &Hit| touches_actor && actor_less(h) && model.delivers_from(&h.box_id);
    let sites: BTreeSet<String> = match target {
        Target::Line { asker, answerer } => model.calls_between(&fold, asker, answerer).into_iter().collect(),
        Target::Box(id) if id.starts_with("actor:") => view::view(model, tree, open)
            .exchanges
            .iter()
            .filter(|x| x.asker == *id || x.answerer == *id)
            .flat_map(|x| model.calls_between(&fold, &x.asker, &x.answerer))
            .collect(),
        // Folded with the box itself closed: what is inside it, whichever boxes inside it are open.
        Target::Box(id) => {
            let shut: BTreeSet<String> = open.iter().filter(|o| o.as_str() != *id).cloned().collect();
            return dedup(model.catalog_hits().iter().filter(|h| Tree::fold(&h.box_id, &shut) == *id));
        }
    };
    dedup(model.catalog_hits().iter().filter(|h| sites.contains(&h.site) || delivered(h)))
}

/// What provenance needs of the use case on screen: its actor and the catalog it ran with.
pub(crate) struct Own<'a> {
    pub actor: &'a str,
    pub catalog: &'a Catalog,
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
    /// The use case's source folder, relative to the project.
    pub source: String,
    pub unknown: Vec<UnknownCall>,
    pub hits: Vec<Hit>,
}

impl Facts {
    pub(crate) fn of(id: &str, source: &str, model: &Model) -> Self {
        Self { id: id.to_owned(), source: source.to_owned(), unknown: model.unknown_calls().to_vec(), hits: model.catalog_hits().to_vec() }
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

/// The catalog panel's list: every entry with its use, and whether every use case ran over code that all parsed.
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

/// Whether the entry behind `hit` is Flowmap's own: a built-in has its key. Built-ins are
/// looked up first, so a project entry with the same key never runs.
pub(crate) fn is_builtin(hit: &Hit, builtins: &[CatalogRow]) -> bool {
    builtins.iter().any(|r| r.builtin && same_key(r, hit))
}

fn same_key(row: &CatalogRow, hit: &Hit) -> bool {
    row.kind == hit.kind && row.module == hit.module && row.function == hit.function
}

/// The kinds of entry whose use the walk records as hits.
const RECORDED: [&str; 6] = ["sink", "exchange", "callback", "fluent", "handler", "ignore"];

/// Each row with its use across `facts`. A hit names the key of the entry that ran, and
/// when rows share a key only the first in lookup order runs (built-ins, then the project's
/// in file order), so the hit is credited to that row alone.
pub(crate) fn uses(rows: Vec<CatalogRow>, facts: &[Facts]) -> Vec<CatalogUse> {
    let mut lookup: Vec<(usize, &CatalogRow)> = rows.iter().enumerate().collect();
    lookup.sort_by_key(|(_, r)| !r.builtin);
    let mut used: BTreeMap<usize, (BTreeSet<String>, BTreeSet<&str>)> = BTreeMap::new();
    for f in facts {
        for h in &f.hits {
            if let Some((i, _)) = lookup.iter().find(|(_, r)| same_key(r, h)) {
                let (sites, cases) = used.entry(*i).or_default();
                sites.insert(project_site(&f.source, &h.site));
                cases.insert(f.id.as_str());
            }
        }
    }
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            if RECORDED.contains(&row.kind.as_str()) {
                let (calls, use_cases) = used.get(&i).map_or((0, 0), |(sites, cases)| (sites.len(), cases.len()));
                CatalogUse { calls: Some(calls), use_cases: Some(use_cases), row }
            } else {
                CatalogUse { row, calls: None, use_cases: None }
            }
        })
        .collect()
}

/// The panel's list of `rows` with their use across `facts`. It is complete only when every use case
/// ran over code that all parsed (`walked`) and the settings on disk read: while they do not, the facts
/// were worked out with the catalog kept from before, and an entry the disk holds may show 0 uses.
pub(crate) fn listed(rows: Vec<CatalogRow>, facts: &[Facts], walked: bool, settings_failed: bool) -> CatalogList {
    CatalogList { entries: uses(rows, facts), complete: walked && !settings_failed }
}

/// `site` (`file:line` within `source`) relative to the project, so use cases reading
/// different folders do not mix their files up, and two reading one file agree on it.
fn project_site(source: &str, site: &str) -> String {
    source.split(['/', '\\']).chain(site.split(['/', '\\'])).filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

/// For each key, the unknown calls across `cases` that an entry with it would cover, the
/// files they are in, and the use cases that make them.
pub(crate) fn reach(cases: &[Facts], keys: &[Key]) -> Vec<Reach> {
    keys.iter()
        .map(|k| {
            let probe = Teach::Ignore { module: k.module.clone(), function: k.function.clone() };
            // A call is its site and its exact key: two calls on one line are two, one call reached
            // by two use cases is one.
            let mut calls = BTreeSet::new();
            let mut users = BTreeSet::new();
            for case in cases {
                for u in &case.unknown {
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
            catalog: flowmap_core::builtin_catalog(),
            names: flowmap_core::flow::Names::default(),
            like: None,
        }
    }

    fn key(module: &str, function: &str) -> Key {
        Key { module: module.into(), function: function.into() }
    }

    /// The entries `provenance` names behind `t`, every box open, as `kind module function`.
    fn hit_names(model: &Model, tree: &Tree, own: &Own<'_>, t: &Target<'_>) -> Vec<String> {
        let open: BTreeSet<String> = tree.nodes.keys().cloned().collect();
        provenance(model, tree, t, &open, own).iter().map(|h| format!("{} {} {}", h.kind, h.module, h.function)).collect()
    }

    /// The fastify-reply fixture analyzed with `catalog`.
    fn fastify(catalog: &Catalog) -> (Model, Tree, flowmap_core::Entry) {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/fastify-reply");
        let entry = flowmap_core::Entry::load(&dir.join("entry.json")).unwrap();
        let opts = Options { catalog: catalog.clone(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&dir.join("src"), &entry, &opts).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        (model, tree, entry)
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
    fn a_taught_entry_point_does_not_cover_a_call_handed_no_function_and_changes_nothing_here() {
        let teach =
            Teach::EntryPoint { module: "lodash-es".into(), function: "kebabCase".into(), handler: 0, title: None, actor: "Queue".into() };
        let origin = key("lodash-es", "kebabCase");
        // `kebabCase(job.title)` is handed text, not a function: it registers nothing, so it stays unknown.
        let p = preview(&job(), &teach, &BTreeSet::new(), ("stage.ts:26", &origin)).unwrap();
        assert!(!p.covers_origin);
        assert_eq!(p.matched_here, 0);
        assert_eq!(p.gaps_before, p.gaps_after);
    }

    #[test]
    fn both_sides_of_a_preview_read_one_snapshot_of_the_sources() {
        // The sources held in memory, the folder gone from disk: a side reading the disk again fails.
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project/src");
        let files = ["stage.ts", "format.ts"].map(|f| (f.to_owned(), std::fs::read_to_string(dir.join(f)).unwrap()));
        let gone = std::env::temp_dir().join(format!("flowmap-teach-snapshot-{}", std::process::id()));
        let sources = Files::new(files.to_vec());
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
    fn provenance_names_the_entries_behind_a_line_an_actor_and_a_box() {
        let mut j = job();
        j.catalog = flowmap_core::builtin_catalog()
            .with(Catalog::parse("[[exchange]]\nmodule = \"openai\"\nfunction = \"OpenAI.*.*\"\nactor = \"OpenAI\"\n").unwrap());
        let opts = Options { catalog: j.catalog.clone(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&j.src, &j.entry, &opts).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), &j.name);
        let handle = "stage.ts#SummaryStage.handle";
        let names = |t: Target<'_>| hit_names(&model, &tree, &Own { actor: &j.entry.actor, catalog: &j.catalog }, &t);
        let openai = ["exchange openai OpenAI.*.*".to_owned()];
        assert_eq!(names(Target::Line { asker: handle, answerer: "actor:OpenAI" }), openai);
        assert_eq!(names(Target::Box("actor:OpenAI")), openai);
        assert_eq!(names(Target::Box(handle)), openai);
        assert!(names(Target::Box("actor:Queue")).is_empty());
        // A box shows what was applied inside it whichever boxes inside it are open.
        assert_eq!(names(Target::Box("stage.ts")), openai);
        assert_eq!(names(Target::Box(".")), openai);
    }

    #[test]
    fn the_use_cases_actor_is_behind_its_actor_less_sinks() {
        let catalog = flowmap_core::builtin_catalog();
        let (model, tree, entry) = fastify(&catalog);
        let names = |t: Target<'_>| hit_names(&model, &tree, &Own { actor: &entry.actor, catalog: &catalog }, &t);
        let send = "sink fastify FastifyReply.send".to_owned();
        assert!(names(Target::Box("actor:Client")).contains(&send), "{:?}", names(Target::Box("actor:Client")));
        let sender = model.catalog_hits().iter().find(|h| h.function == "FastifyReply.send").unwrap().box_id.clone();
        assert!(names(Target::Line { asker: "actor:Client", answerer: &sender }).contains(&send));
        assert!(names(Target::Line { asker: &sender, answerer: "actor:Client" }).contains(&send));
    }

    #[test]
    fn a_sink_shadowed_by_one_with_an_actor_is_not_behind_the_use_cases_actor() {
        let project = "[[sink]]\nmodule = \"fastify\"\nfunction = \"FastifyReply.send\"\npayload = 0\nactor = \"Mail\"\n";
        let catalog = Catalog::parse(project).unwrap().with(flowmap_core::builtin_catalog());
        let (model, tree, entry) = fastify(&catalog);
        let names = |t: Target<'_>| hit_names(&model, &tree, &Own { actor: &entry.actor, catalog: &catalog }, &t);
        assert!(model.catalog_hits().iter().any(|h| h.function == "FastifyReply.send"), "{:?}", model.catalog_hits());
        let send = "sink fastify FastifyReply.send".to_owned();
        assert!(!names(Target::Box("actor:Client")).contains(&send), "{:?}", names(Target::Box("actor:Client")));
    }

    /// The fastify-reply fixture with its routes written as `routes`, the handler on `line`, analyzed with the built-in catalog.
    fn fastify_routes(name: &str, routes: &str, line: u32) -> (Model, Tree, flowmap_core::Entry) {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/fastify-reply");
        let dir = std::env::temp_dir().join(format!("flowmap-teach-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixture.join("src/decisions.ts"), dir.join("decisions.ts")).unwrap();
        std::fs::write(dir.join("routes.ts"), routes).unwrap();
        let entry = format!(r#"{{"entry": "routes.ts#decisionRoutes", "actor": "Client", "site": "routes.ts:{line}"}}"#);
        let entry: flowmap_core::Entry = serde_json::from_str(&entry).unwrap();
        let opts = Options { catalog: flowmap_core::builtin_catalog(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&dir, &entry, &opts).unwrap();
        let tree = Tree::from_trace(&model.trace_at(Level::Function), "src");
        drop(std::fs::remove_dir_all(dir));
        (model, tree, entry)
    }

    #[test]
    fn a_sink_a_helper_calls_is_behind_the_line_from_the_actor_to_the_handler() {
        let routes = "import type { FastifyInstance, FastifyReply } from 'fastify'\n\
                      import { saveDecision } from './decisions'\n\
                      export default function decisionRoutes(fastify: FastifyInstance): void {\n\
                      \x20 fastify.route({ url: '/decisions', method: 'POST', handler: async (request, reply) => {\n\
                      \x20   const decision = await saveDecision(request.body.id)\n\
                      \x20   return sendReply(reply, decision)\n\
                      \x20 } })\n\
                      }\n\
                      function sendReply(reply: FastifyReply, body: unknown) {\n\
                      \x20 return reply.send(body)\n\
                      }\n";
        let (model, tree, entry) = fastify_routes("helper", routes, 4);
        let catalog = flowmap_core::builtin_catalog();
        let names = |t: Target<'_>| hit_names(&model, &tree, &Own { actor: &entry.actor, catalog: &catalog }, &t);
        let sender = model.catalog_hits().iter().find(|h| h.function == "FastifyReply.send").unwrap().box_id.clone();
        let open: BTreeSet<String> = tree.nodes.keys().cloned().collect();
        let handler = view::view(&model, &tree, &open).exchanges.iter().find(|x| x.asker == "actor:Client").unwrap().answerer.clone();
        assert_ne!(handler, sender, "the helper is a box of its own");
        let send = "sink fastify FastifyReply.send".to_owned();
        let line = names(Target::Line { asker: "actor:Client", answerer: &handler });
        assert!(line.contains(&send), "{line:?}");
    }

    #[test]
    fn a_sink_only_the_setup_called_is_not_behind_the_use_cases_actor() {
        let routes = "import type { FastifyInstance, FastifyReply } from 'fastify'\n\
                      import { saveDecision } from './decisions'\n\
                      export default function decisionRoutes(fastify: FastifyInstance, fallback: FastifyReply): void {\n\
                      \x20 fallback.send({ failed: true })\n\
                      \x20 fastify.route({ url: '/decisions', method: 'POST', handler: async (request, reply) => {\n\
                      \x20   return saveDecision(request.body.id)\n\
                      \x20 } })\n\
                      }\n";
        let (model, tree, entry) = fastify_routes("setup", routes, 5);
        let catalog = flowmap_core::builtin_catalog();
        let names = |t: Target<'_>| hit_names(&model, &tree, &Own { actor: &entry.actor, catalog: &catalog }, &t);
        assert!(model.catalog_hits().iter().any(|h| h.function == "FastifyReply.send"), "{:?}", model.catalog_hits());
        let send = "sink fastify FastifyReply.send".to_owned();
        assert!(!names(Target::Box("actor:Client")).contains(&send), "{:?}", names(Target::Box("actor:Client")));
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
        let teach = Teach::Sink {
            module: "sql-tag".into(),
            function: "sql".into(),
            payload: 0,
            actor: Some("Database".into()),
            target_arg: None,
            repeat_arg: None,
        };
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
        let teach =
            Teach::Sink { module: "*".into(), function: "dispatch".into(), payload: 1, actor: None, target_arg: Some(0), repeat_arg: None };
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
            starts: Vec::new(),
        };
        let case = |id: &str, source: &str, unknown| Facts { id: id.into(), source: source.into(), unknown, hits: Vec::new() };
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
                source: ".".into(),
                unknown: Vec::new(),
                hits: vec![hit("x.ts:1", "exchange", "OpenAI.*.*"), hit("x.ts:2", "exchange", "OpenAI.*.*")],
            },
            Facts {
                id: "b".into(),
                source: ".".into(),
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

    fn row(kind: &str, function: &str, builtin: bool) -> CatalogRow {
        CatalogRow {
            kind: kind.into(),
            index: 0,
            module: "openai".into(),
            function: function.into(),
            teach: None,
            text: String::new(),
            builtin,
        }
    }

    fn hit(site: &str, kind: &str, function: &str) -> Hit {
        Hit { site: site.into(), kind: kind.into(), module: "openai".into(), function: function.into(), box_id: "b".into() }
    }

    #[test]
    fn a_hit_is_credited_to_the_entry_that_ran_it_alone() {
        let facts = [Facts { id: "a".into(), source: ".".into(), unknown: Vec::new(), hits: vec![hit("x.ts:1", "sink", "OpenAI.send")] }];
        let calls = |rows: Vec<CatalogRow>| -> Vec<Option<usize>> { uses(rows, &facts).into_iter().map(|u| u.calls).collect() };
        // Built-ins are looked up first: the project's entry with the same key never runs.
        assert_eq!(calls(vec![row("sink", "OpenAI.send", false), row("sink", "OpenAI.send", true)]), [Some(0), Some(1)]);
        // Of two project entries with one key, the first in the file wins.
        assert_eq!(calls(vec![row("sink", "OpenAI.send", false), row("sink", "OpenAI.send", false)]), [Some(1), Some(0)]);
    }

    #[test]
    fn a_hits_site_is_read_within_its_use_cases_source_folder() {
        let facts = |a: (&str, &str), b: (&str, &str)| {
            [a, b].map(|(source, site)| Facts {
                id: source.into(),
                source: source.into(),
                unknown: Vec::new(),
                hits: vec![hit(site, "sink", "OpenAI.send")],
            })
        };
        let calls = |f: &[Facts]| uses(vec![row("sink", "OpenAI.send", false)], f).into_iter().map(|u| u.calls).collect::<Vec<_>>();
        // The same file name in two source folders is two calls.
        assert_eq!(calls(&facts(("packages/a/src", "x.ts:1"), ("packages/b/src", "x.ts:1"))), [Some(2)]);
        // One file read from the project root and from its own folder is one call.
        assert_eq!(calls(&facts((".", "src/x.ts:1"), ("src", "x.ts:1"))), [Some(1)]);
    }

    #[test]
    fn the_list_is_incomplete_while_the_settings_on_disk_did_not_read() {
        let facts = [Facts { id: "a".into(), source: ".".into(), unknown: Vec::new(), hits: Vec::new() }];
        let rows = || vec![row("sink", "OpenAI.send", false)];
        assert!(listed(rows(), &facts, true, false).complete);
        // The facts were worked out with the settings kept from before: a count of 0 proves nothing.
        let kept = listed(rows(), &facts, true, true);
        assert!(!kept.complete);
        assert_eq!(kept.entries.iter().map(|u| u.calls).collect::<Vec<_>>(), [Some(0)]);
        assert!(!listed(rows(), &facts, false, false).complete);
    }

    #[test]
    fn a_hit_is_built_in_when_a_built_in_entry_has_its_key() {
        let builtins = [row("sink", "OpenAI.send", true)];
        assert!(is_builtin(&hit("x.ts:1", "sink", "OpenAI.send"), &builtins));
        assert!(!is_builtin(&hit("x.ts:1", "exchange", "OpenAI.send"), &builtins));
        assert!(!is_builtin(&hit("x.ts:1", "sink", "OpenAI.other"), &builtins));
    }
}
