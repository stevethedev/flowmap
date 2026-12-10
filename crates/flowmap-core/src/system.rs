//! The system view (design: System view): every use case of a project as one box, and the
//! actors they share. A table that one use case writes and another reads, or a service two
//! use cases call, is where the use cases meet.
//!
//! Each use case is analyzed on its own; the view joins what each exchanged with actors.
//! A Prisma model is its own actor, `Database: enrichmentReview`, so the tables show which
//! use cases they connect. Labels are each use case's own.

use crate::flow::Touch;
use crate::view::{BoxKind, Exchange, View, VisibleBox};
use std::collections::{BTreeMap, BTreeSet};

/// One use case's part of the system view.
pub struct Case {
    pub id: String,
    pub title: String,
    pub touches: Vec<Touch>,
}

/// The box id of a use case in the system view.
pub fn case_box(id: &str) -> String {
    format!("case:{id}")
}

/// The actor a touch reaches: a Prisma model is its own, `Database.enrichmentReview`, and a
/// named queue its own, `Queue.enrichment-hubspot-delivery`, joined to the stage that runs
/// from it (`queues` maps a producer's name to the stage's).
fn resource(t: &Touch, queues: &BTreeMap<String, String>) -> String {
    if t.actor == "Queue"
        && let Some(q) = &t.target
    {
        return format!("Queue.{}", queues.get(q).unwrap_or(q));
    }
    if let Some(f) = &t.function
        && let Some(rest) = f.strip_prefix("PrismaClient.")
        && let Some((model, _)) = rest.split_once('.')
        && !model.starts_with('$')
    {
        return format!("{}.{model}", t.actor);
    }
    t.actor.clone()
}

/// A producer's queue name matched to the queue a stage runs from: the same name, or one
/// that ends the other, `dm-reply-stop` and `enrichment-dm-reply-stop` (design: System view).
fn join_queues(cases: &[Case]) -> BTreeMap<String, String> {
    let consumed: BTreeSet<&String> = cases
        .iter()
        .flat_map(|c| &c.touches)
        .filter(|t| t.from_actor && t.actor == "Queue")
        .filter_map(|t| t.target.as_ref())
        .collect();
    let mut out = BTreeMap::new();
    for t in cases.iter().flat_map(|c| &c.touches) {
        let Some(p) = t
            .target
            .as_ref()
            .filter(|_| !t.from_actor && t.actor == "Queue")
        else {
            continue;
        };
        let ends = |a: &str, b: &str| a == b || a.ends_with(&format!("-{b}"));
        let matched: Vec<&&String> = consumed
            .iter()
            .filter(|c| ends(c, p) || ends(p, c))
            .collect();
        if let [one] = matched.as_slice() {
            out.insert(p.clone(), (**one).clone());
        }
    }
    out
}

pub fn system(cases: &[Case]) -> View {
    let queues = join_queues(cases);
    let mut actors: BTreeSet<String> = BTreeSet::new();
    // (asker, answerer) -> (given, got)
    let mut lines: BTreeMap<(String, String), (BTreeSet<String>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut boxes = Vec::new();
    for c in cases {
        let me = case_box(&c.id);
        boxes.push(VisibleBox {
            id: me.clone(),
            kind: BoxKind::UseCase,
            label: c.title.clone(),
            parent: None,
            open: false,
            children: 1,
            functions: 0,
        });
        for t in &c.touches {
            let r = resource(t, &queues);
            actors.insert(r.clone());
            let key = if t.from_actor {
                (format!("actor:{r}"), me.clone())
            } else {
                (me.clone(), format!("actor:{r}"))
            };
            let e = lines.entry(key).or_default();
            e.0.extend(t.given.iter().cloned());
            e.1.extend(t.got.iter().cloned());
        }
    }
    for a in &actors {
        boxes.push(VisibleBox {
            id: format!("actor:{a}"),
            kind: BoxKind::Actor,
            label: a.replacen('.', ": ", 1),
            parent: None,
            open: false,
            children: 0,
            functions: 0,
        });
    }
    let exchanges = lines
        .into_iter()
        .enumerate()
        .map(|(id, ((asker, answerer), (given, got)))| Exchange {
            id,
            asker,
            answerer,
            given: given.into_iter().collect(),
            got: got.into_iter().collect(),
            when: None,
        })
        .collect();
    View {
        actors: actors.into_iter().collect(),
        boxes,
        exchanges,
        notes: Vec::new(),
        gaps: Vec::new(),
        parts: Vec::new(),
        names: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(
        actor: &str,
        function: Option<&str>,
        from_actor: bool,
        given: &[&str],
        got: &[&str],
    ) -> Touch {
        Touch {
            actor: actor.into(),
            function: function.map(str::to_string),
            from_actor,
            target: match (actor, from_actor) {
                ("Queue", true) => Some("enrichment-hubspot-delivery".into()),
                ("Queue", false) => Some("hubspot-delivery".into()),
                _ => None,
            },
            given: given.iter().map(|s| s.to_string()).collect(),
            got: got.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn use_cases_meet_at_the_tables_they_share() {
        let v = system(&[
            Case {
                id: "decide".into(),
                title: "Submit a decision".into(),
                touches: vec![
                    touch("Client", None, true, &["request"], &["result"]),
                    touch(
                        "Database",
                        Some("PrismaClient.enrichmentReview.create"),
                        false,
                        &["data"],
                        &["created"],
                    ),
                    touch("Queue", Some("QueueClient.add"), false, &["reviewId"], &[]),
                ],
            },
            Case {
                id: "deliver".into(),
                title: "HubSpot delivery".into(),
                touches: vec![
                    touch("Queue", None, true, &["job"], &["status"]),
                    touch(
                        "Database",
                        Some("PrismaClient.enrichmentReview.findUnique"),
                        false,
                        &["where"],
                        &["review"],
                    ),
                    touch(
                        "Database",
                        Some("PrismaClient.enrichmentReview.update"),
                        false,
                        &["data"],
                        &[],
                    ),
                    touch(
                        "HubSpot",
                        Some("Providers.hubspot.createDeal"),
                        false,
                        &["properties"],
                        &["deal"],
                    ),
                ],
            },
        ]);
        let lines: Vec<String> = v
            .exchanges
            .iter()
            .map(|x| {
                format!(
                    "{} -> {} : {:?} -> {:?}",
                    x.asker, x.answerer, x.given, x.got
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                "actor:Client -> case:decide : [\"request\"] -> [\"result\"]",
                "actor:Queue.enrichment-hubspot-delivery -> case:deliver : [\"job\"] -> [\"status\"]",
                "case:decide -> actor:Database.enrichmentReview : [\"data\"] -> [\"created\"]",
                "case:decide -> actor:Queue.enrichment-hubspot-delivery : [\"reviewId\"] -> []",
                "case:deliver -> actor:Database.enrichmentReview : [\"data\", \"where\"] -> [\"review\"]",
                "case:deliver -> actor:HubSpot : [\"properties\"] -> [\"deal\"]",
            ]
        );
        let labels: Vec<&str> = v.boxes.iter().map(|b| b.label.as_str()).collect();
        assert!(labels.contains(&"Database: enrichmentReview"), "{labels:?}");
    }
}
