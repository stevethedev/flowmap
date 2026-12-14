//! Finding use cases (design: Teaching Flowmap): a suggestion tried before it is added, and
//! how far each reaches, for ranking them.

use crate::Job;
use flowmap_core::flow::Model;
use flowmap_core::trace::Kind;
use flowmap_core::view::{self, Tree, View};
use flowmap_core::{Level, Options, Tier};
use serde::Serialize;
use std::collections::BTreeSet;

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

/// A suggestion run once at Tier 1, kept while it is tried so its boxes open without
/// running it again. Nothing is watched or written (design: Teaching Flowmap).
pub(crate) struct Trying {
    pub id: String,
    pub model: Model,
    pub tree: Tree,
}

impl Trying {
    pub(crate) fn run(id: &str, job: &Job) -> Result<Self, String> {
        let opts = Options { catalog: job.catalog.clone(), names: job.names.clone(), ..Options::new(Tier::One, Level::Function) };
        let model = flowmap_core::analyze_model(&job.src, &job.entry, &opts).map_err(|e| e.to_string())?;
        let tree = Tree::from_trace(&model.trace_at(Level::Function), &job.name);
        Ok(Self { id: id.to_owned(), model, tree })
    }

    /// The view with `open` boxes open, those it has; and that set.
    pub(crate) fn view(&self, open: &[String]) -> (View, Vec<String>) {
        let open: BTreeSet<String> = open.iter().filter(|o| self.tree.nodes.contains_key(*o)).cloned().collect();
        (view::view(&self.model, &self.tree, &open), open.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowmap_core::catalog::Catalog;
    use std::path::PathBuf;

    fn job(entry: &str, actor: &str) -> Job {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
        let queue = "[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n";
        Job {
            src,
            source: ".".into(),
            tsconfig: None,
            entry: flowmap_core::Entry { entry: entry.into(), actor: actor.into(), event: None, site: None },
            name: "src".into(),
            catalog: Catalog::builtin().with(Catalog::parse(queue).unwrap()),
            names: flowmap_core::flow::Names::default(),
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
        let (closed, none) = t.view(&["nowhere/".into()]);
        assert!(none.is_empty());
        let all: Vec<String> = t.tree.nodes.keys().cloned().collect();
        let (open, kept) = t.view(&all);
        assert!(open.boxes.len() > closed.boxes.len(), "{:?}", open.boxes);
        assert!(!kept.is_empty());
    }
}
