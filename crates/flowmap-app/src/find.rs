//! Finding use cases (design: Teaching Flowmap): a suggestion tried before it is added, and
//! how far each reaches, for ranking them.

use crate::{Job, lock};
use flowmap_core::catalog::Catalog;
use flowmap_core::flow::Model;
use flowmap_core::trace::Kind;
use flowmap_core::view::{self, Tree, View};
use flowmap_core::{Level, Options, Tier};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// What a suggested use case reaches when it runs: its actors (the one that starts it
/// first), the queues it hands jobs to, and how many lines its diagram has, every box open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
pub(crate) struct Rank {
    pub actors: Vec<String>,
    #[ts(type = "number")]
    pub queues: usize,
    #[ts(type = "number")]
    pub lines: usize,
}

impl Rank {
    pub(crate) fn of(model: &Model) -> Self {
        let touches = model.touches();
        let mut actors: Vec<String> = Vec::new();
        for t in touches.iter().filter(|t| t.from_actor).chain(touches.iter().filter(|t| !t.from_actor)) {
            if !actors.contains(&t.actor) {
                actors.push(t.actor.clone());
            }
        }
        let queues: BTreeSet<&str> =
            touches.iter().filter(|t| !t.from_actor && t.actor == "Queue").filter_map(|t| t.target.as_deref()).collect();
        Self {
            actors,
            queues: queues.len(),
            lines: model.trace_at(Level::Function).lines.iter().filter(|l| l.kind == Kind::Exchange).count(),
        }
    }
}

/// One box to open or close in a tried suggestion's diagram, as `toggle` does in a use case's.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, ts_rs::TS)]
pub(crate) struct Toggle {
    pub id: String,
    pub opening: bool,
}

/// Starts a try: its number, which `install_if_current` checks once the run is done.
pub(crate) fn begin(generation: &AtomicU64) -> u64 {
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

/// Lets go of the try kept in `slot`, and of any still running: it is no longer current.
pub(crate) fn stop<T>(slot: &Mutex<Option<T>>, generation: &AtomicU64) {
    generation.fetch_add(1, Ordering::SeqCst);
    *lock(slot) = None;
}

/// Keeps a finished try in `slot` only if no newer try, stop or project came since `at`
/// began; returns whether it was kept. Checked under the slot's lock, so a stop cannot fall between.
pub(crate) fn install_if_current<T>(slot: &Mutex<Option<T>>, generation: &AtomicU64, at: u64, t: T) -> bool {
    let mut kept = lock(slot);
    if generation.load(Ordering::SeqCst) != at {
        return false;
    }
    *kept = Some(t);
    true
}

/// A suggestion run once at Tier 1, kept while it is tried so its boxes open without
/// running it again. Nothing is watched or written (design: Teaching Flowmap).
pub(crate) struct Trying {
    pub id: String,
    pub model: Model,
    pub tree: Tree,
    /// The folder it ran over, its actor and catalog: what the Inspector's code and catalog answers need.
    pub src: PathBuf,
    pub actor: String,
    pub catalog: Catalog,
}

impl Trying {
    pub(crate) fn run(id: &str, job: &Job) -> Result<Self, String> {
        let opts = Options { catalog: job.catalog.clone(), names: job.names.clone(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&job.src, &job.entry, &opts).map_err(|e| e.to_string())?;
        let tree = job.tree(&model);
        Ok(Self { id: id.to_owned(), model, tree, src: job.src.clone(), actor: job.entry.actor.clone(), catalog: job.catalog.clone() })
    }

    /// The view with `open` boxes open, those it has, after the `toggle` if one is given; and that set.
    /// The try's own tree opens and closes boxes, so closing one closes everything inside it.
    pub(crate) fn view(&self, open: &[String], toggle: Option<&Toggle>) -> (View, Vec<String>) {
        let mut open: BTreeSet<String> = open.iter().filter(|o| self.tree.nodes.contains_key(*o)).cloned().collect();
        match toggle {
            Some(t) if t.opening => self.tree.open(&mut open, &t.id),
            Some(t) => self.tree.close(&mut open, &t.id),
            None => {}
        }
        (view::view(&self.model, &self.tree, &open), open.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(entry: &str, actor: &str) -> Job {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
        let queue = "[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n";
        Job {
            src,
            source: ".".into(),
            tsconfig: None,
            entry: flowmap_core::Entry { entry: entry.into(), actor: actor.into(), event: None, site: None, language: None },
            name: "src".into(),
            catalog: flowmap_core::builtin_catalog().with(Catalog::parse(queue).unwrap()),
            names: flowmap_core::flow::Names::default(),
            groups: flowmap_core::groups::Groups::default(),
            like: None,
        }
    }

    #[test]
    fn a_rank_names_the_actors_the_queues_and_the_size() {
        let t = Trying::run("decide", &job("decide.ts#onDecide", "Client")).unwrap();
        let r = Rank::of(&t.model);
        assert_eq!(r.actors, ["Client", "Queue"]);
        assert_eq!(r.queues, 1);
        assert!(r.lines >= 2, "{r:?}");
    }

    #[test]
    fn a_tried_suggestion_opens_only_boxes_it_has() {
        let t = Trying::run("decide", &job("decide.ts#onDecide", "Client")).unwrap();
        let (closed, none) = t.view(&["nowhere/".into()], None);
        assert!(none.is_empty());
        let all: Vec<String> = t.tree.nodes.keys().cloned().collect();
        let (open, kept) = t.view(&all, None);
        assert!(open.boxes.len() > closed.boxes.len(), "{:?}", open.boxes);
        assert!(!kept.is_empty());
    }

    #[test]
    fn closing_the_system_in_a_try_leaves_nothing_below_it_open() {
        let t = Trying::run("decide", &job("decide.ts#onDecide", "Client")).unwrap();
        let all: Vec<String> = t.tree.nodes.keys().cloned().collect();
        // Members (`file#name`) are open too: the old webview rule closed none of them under ".".
        assert!(all.iter().any(|b| b.contains('#')), "{all:?}");
        let (_, open) = t.view(&all, Some(&Toggle { id: ".".into(), opening: false }));
        // Actors are beside the system, not in it: only they may stay open.
        assert!(open.iter().all(|o| o.starts_with("actor:")), "{open:?}");
        let (_, open) = t.view(&[], Some(&Toggle { id: ".".into(), opening: true }));
        assert!(open.contains(&".".to_owned()), "{open:?}");
    }

    #[test]
    fn a_try_is_kept_only_while_no_newer_try_or_stop_came() {
        let slot = Mutex::new(None);
        let generation = AtomicU64::new(0);
        let old = begin(&generation);
        let new = begin(&generation);
        assert!(install_if_current(&slot, &generation, new, "new"));
        assert!(!install_if_current(&slot, &generation, old, "old"));
        assert_eq!(*slot.lock().unwrap(), Some("new"));
        let stopped = begin(&generation);
        stop(&slot, &generation);
        assert!(!install_if_current(&slot, &generation, stopped, "stopped"));
        assert_eq!(*slot.lock().unwrap(), None);
    }
}
