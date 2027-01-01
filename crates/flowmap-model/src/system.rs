//! The system view (design: System view): every use case of a project as one box, and the actors they share.
//!
//! A table that one use case writes and another reads, or a service two use cases call, is where the use
//! cases meet.
//!
//! Each use case is analyzed on its own; the view joins what each exchanged with actors.
//! A Prisma model is its own actor, `Database: orderReview`, as is a Rails model, `Database.Order`, so the tables show which
//! use cases they connect. Labels are each use case's own.

use crate::model::Touch;
use crate::view::{BoxKind, Exchange, View, VisibleBox};
use std::collections::{BTreeMap, BTreeSet};

/// One use case's part of the system view.
#[derive(Debug)]
pub struct Case {
    pub id: String,
    pub title: String,
    pub touches: Vec<Touch>,
}

/// The box id of a use case in the system view.
#[must_use]
pub fn case_box(id: &str) -> String {
    format!("case:{id}")
}

/// A queue's name as the system view joins it: `orderCrmSync`, `OrderCrmSync` or `Order::CrmSync` as `order-crm-sync`,
/// without trailing `queue`s (`emailUnsubscribeQueue` is `email-unsubscribe`).
#[must_use]
pub fn kebab_name(s: &str) -> String {
    let s = s.trim_start_matches('#');
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower {
                out.push('-');
            }
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            out.push(c.to_ascii_lowercase());
        } else {
            prev_lower = false;
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    // Every trailing `queue`, so a name normalised twice is normalised once.
    let mut out = out.trim_matches('-');
    while let Some(s) = out.strip_suffix("-queue") {
        out = s;
    }
    out.to_owned()
}

/// The actor a touch reaches: a Prisma model is its own, `Database.orderReview`, as is a model the code names (a
/// Rails model, `Database.Order`), and a named queue its own, `Queue.order-crm-sync`, joined to the stage that runs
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
    if let Some(model) = &t.model {
        return format!("{}.{model}", t.actor);
    }
    t.actor.clone()
}

/// A producer's queue name matched to the queue a stage runs from: the same name, or one
/// that ends the other, `email-unsubscribe` and `order-email-unsubscribe` (design: System view).
fn join_queues(cases: &[Case]) -> BTreeMap<String, String> {
    let consumed: BTreeSet<&String> =
        cases.iter().flat_map(|c| &c.touches).filter(|t| t.from_actor && t.actor == "Queue").filter_map(|t| t.target.as_ref()).collect();
    let mut out = BTreeMap::new();
    for t in cases.iter().flat_map(|c| &c.touches) {
        let Some(p) = t.target.as_ref().filter(|_| !t.from_actor && t.actor == "Queue") else {
            continue;
        };
        let ends = |a: &str, b: &str| a == b || a.ends_with(&format!("-{b}"));
        let matched: Vec<&&String> = consumed.iter().filter(|c| ends(c, p) || ends(p, c)).collect();
        if let [one] = matched.as_slice() {
            out.insert(p.clone(), (**one).clone());
        }
    }
    out
}

#[must_use]
pub fn system(cases: &[Case]) -> View {
    let queues = join_queues(cases);
    let mut actors: BTreeSet<String> = BTreeSet::new();
    // (asker, answerer) -> (given, got)
    let mut lines: BTreeMap<(String, String), (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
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
            note: None,
        });
        for t in &c.touches {
            let r = resource(t, &queues);
            actors.insert(r.clone());
            let key = if t.from_actor { (format!("actor:{r}"), me.clone()) } else { (me.clone(), format!("actor:{r}")) };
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
            note: None,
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
        members: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(actor: &str, function: Option<&str>, from_actor: bool, given: &[&str], got: &[&str]) -> Touch {
        Touch {
            actor: actor.into(),
            function: function.map(str::to_owned),
            from_actor,
            target: match (actor, from_actor) {
                ("Queue", true) => Some("order-crm-sync".into()),
                ("Queue", false) => Some("crm-sync".into()),
                _ => None,
            },
            model: None,
            given: given.iter().map(ToString::to_string).collect(),
            got: got.iter().map(ToString::to_string).collect(),
        }
    }

    // Only a queue's name and a Database call's model name a box of their own: a name the walk found for another
    // actor's receiver (a client passed in as `clients.crm`) is still that one actor. A model goes after a Prisma one.
    #[test]
    fn only_queues_and_models_split_an_actor() {
        let crm = Touch { target: Some("clients".into()), ..touch("CRM", None, false, &["job"], &[]) };
        let order = Touch { model: Some("Order".into()), ..touch("Database", Some("Base.find"), false, &["id"], &["order"]) };
        let prisma = Touch { target: Some("prisma".into()), ..touch("Database", Some("PrismaClient.orderReview.create"), false, &[], &[]) };
        let v = system(&[Case { id: "c".into(), title: "c".into(), touches: vec![crm, order, prisma] }]);
        let lines: BTreeSet<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
        assert_eq!(
            lines,
            ["case:c -> actor:CRM", "case:c -> actor:Database.Order", "case:c -> actor:Database.orderReview"].map(str::to_owned).into(),
        );
    }

    #[test]
    fn use_cases_meet_at_the_tables_they_share() {
        let v = system(&[
            Case {
                id: "decide".into(),
                title: "Submit a decision".into(),
                touches: vec![
                    touch("Client", None, true, &["request"], &["result"]),
                    touch("Database", Some("PrismaClient.orderReview.create"), false, &["data"], &["created"]),
                    touch("Queue", Some("QueueClient.add"), false, &["reviewId"], &[]),
                ],
            },
            Case {
                id: "deliver".into(),
                title: "CRM sync".into(),
                touches: vec![
                    touch("Queue", None, true, &["job"], &["status"]),
                    touch("Database", Some("PrismaClient.orderReview.findUnique"), false, &["where"], &["review"]),
                    touch("Database", Some("PrismaClient.orderReview.update"), false, &["data"], &[]),
                    touch("Crm", Some("Providers.crm.createDeal"), false, &["properties"], &["deal"]),
                ],
            },
        ]);
        let lines: Vec<String> =
            v.exchanges.iter().map(|x| format!("{} -> {} : {:?} -> {:?}", x.asker, x.answerer, x.given, x.got)).collect();
        assert_eq!(
            lines,
            [
                "actor:Client -> case:decide : [\"request\"] -> [\"result\"]",
                "actor:Queue.order-crm-sync -> case:deliver : [\"job\"] -> [\"status\"]",
                "case:decide -> actor:Database.orderReview : [\"data\"] -> [\"created\"]",
                "case:decide -> actor:Queue.order-crm-sync : [\"reviewId\"] -> []",
                "case:deliver -> actor:Crm : [\"properties\"] -> [\"deal\"]",
                "case:deliver -> actor:Database.orderReview : [\"data\", \"where\"] -> [\"review\"]",
            ]
        );
        let labels: Vec<&str> = v.boxes.iter().map(|b| b.label.as_str()).collect();
        assert!(labels.contains(&"Database: orderReview"), "{labels:?}");
    }
}
