//! Comparing a use case at two commits (design: Comparing commits): what the diagram shows
//! now against what it showed then, for the same open boxes.
//!
//! Data are compared by name without their number (`config#2` is `config`), since numbers
//! shift when a namesake comes or goes. Exchanges are matched between the same two boxes:
//! the same data both ways is unchanged, a pair left over on both sides is a change, and the
//! rest were added or removed. A closed box is changed inside when its own lines are the same
//! but something in it differs with every box open.

use crate::view::{self, BoxKind, Exchange, Tree, View, chain};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Changed,
    Removed,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BoxChange {
    pub id: String,
    pub label: String,
    pub kind: BoxKind,
    pub change: Change,
    /// For a removed box: the open box it was drawn in.
    pub parent: Option<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ExchangeChange {
    pub change: Change,
    /// The exchange in the view now, for one added or changed.
    pub id: Option<usize>,
    pub asker: String,
    pub answerer: String,
    pub given: Vec<String>,
    pub got: Vec<String>,
    /// What a changed exchange gave and got then.
    pub was_given: Vec<String>,
    pub was_got: Vec<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Comparison {
    pub boxes: Vec<BoxChange>,
    pub exchanges: Vec<ExchangeChange>,
    /// Boxes shown in both whose annotations or gaps differ.
    pub changed: Vec<String>,
    /// Closed boxes with something changed inside them.
    pub inside: Vec<String>,
}

impl Comparison {
    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
            && self.exchanges.is_empty()
            && self.changed.is_empty()
            && self.inside.is_empty()
    }
}

/// `config#2` as `config`: a datum's name without its number.
fn bare(d: &str) -> String {
    match d.rsplit_once('#') {
        Some((n, k)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) => n.to_string(),
        _ => d.to_string(),
    }
}

fn bare_all(ds: &[String]) -> Vec<String> {
    let mut v: Vec<String> = ds.iter().map(|d| bare(d)).collect();
    v.sort();
    v
}

type Shape = (Vec<String>, Vec<String>, Option<String>);

fn shape(x: &Exchange) -> Shape {
    (bare_all(&x.given), bare_all(&x.got), x.when.clone())
}

/// Each box's annotations and gaps, by name only.
fn marks(v: &View) -> BTreeMap<&str, BTreeSet<String>> {
    let mut m: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for n in &v.notes {
        m.entry(&n.box_id).or_default().insert(format!(
            "{:?} {:?} from {:?}",
            n.verb,
            bare_all(&n.data),
            bare_all(&n.from)
        ));
    }
    for g in &v.gaps {
        m.entry(&g.box_id)
            .or_default()
            .insert(format!("gap {}", g.text));
    }
    m
}

/// The exchanges and boxes that differ between two views of the same open boxes.
fn differ(then: &View, now: &View) -> (Vec<BoxChange>, Vec<ExchangeChange>, Vec<String>) {
    let ids = |v: &View| -> BTreeSet<String> { v.boxes.iter().map(|b| b.id.clone()).collect() };
    let (old, new) = (ids(then), ids(now));
    let mut boxes = Vec::new();
    for b in &now.boxes {
        if !old.contains(&b.id) {
            boxes.push(BoxChange {
                id: b.id.clone(),
                label: b.label.clone(),
                kind: b.kind,
                change: Change::Added,
                parent: b.parent.clone(),
            });
        }
    }
    for b in &then.boxes {
        if !new.contains(&b.id) {
            boxes.push(BoxChange {
                id: b.id.clone(),
                label: b.label.clone(),
                kind: b.kind,
                change: Change::Removed,
                parent: b.parent.clone(),
            });
        }
    }
    let mut pairs: BTreeMap<(&str, &str), (Vec<&Exchange>, Vec<&Exchange>)> = BTreeMap::new();
    for x in &then.exchanges {
        pairs.entry((&x.asker, &x.answerer)).or_default().0.push(x);
    }
    for x in &now.exchanges {
        pairs.entry((&x.asker, &x.answerer)).or_default().1.push(x);
    }
    let mut exchanges = Vec::new();
    for (_, (mut olds, mut news)) in pairs {
        // The same data both ways: unchanged.
        news.retain(|n| match olds.iter().position(|o| shape(o) == shape(n)) {
            Some(i) => {
                olds.remove(i);
                false
            }
            None => true,
        });
        let mut olds = olds.into_iter();
        for n in news {
            match olds.next() {
                Some(o) => exchanges.push(ExchangeChange {
                    change: Change::Changed,
                    id: Some(n.id),
                    asker: n.asker.clone(),
                    answerer: n.answerer.clone(),
                    given: n.given.clone(),
                    got: n.got.clone(),
                    was_given: o.given.clone(),
                    was_got: o.got.clone(),
                }),
                None => exchanges.push(ExchangeChange {
                    change: Change::Added,
                    id: Some(n.id),
                    asker: n.asker.clone(),
                    answerer: n.answerer.clone(),
                    given: n.given.clone(),
                    got: n.got.clone(),
                    was_given: Vec::new(),
                    was_got: Vec::new(),
                }),
            }
        }
        for o in olds {
            exchanges.push(ExchangeChange {
                change: Change::Removed,
                id: None,
                asker: o.asker.clone(),
                answerer: o.answerer.clone(),
                given: Vec::new(),
                got: Vec::new(),
                was_given: o.given.clone(),
                was_got: o.got.clone(),
            });
        }
    }
    let (mo, mn) = (marks(then), marks(now));
    let changed: Vec<String> = now
        .boxes
        .iter()
        .filter(|b| old.contains(&b.id) && mo.get(b.id.as_str()) != mn.get(b.id.as_str()))
        .map(|b| b.id.clone())
        .collect();
    (boxes, exchanges, changed)
}

/// What differs between the use case then (`old`, `old_tree`) and now, for the boxes in
/// `open`.
pub fn compare(
    old: &crate::flow::Model,
    old_tree: &Tree,
    new: &crate::flow::Model,
    new_tree: &Tree,
    open: &BTreeSet<String>,
) -> Comparison {
    let then = view::view(old, old_tree, open);
    let now = view::view(new, new_tree, open);
    let (boxes, exchanges, changed) = differ(&then, &now);
    // With every box open, what differs inside a box closed here.
    let all = |t: &Tree| -> BTreeSet<String> { t.nodes.keys().cloned().collect() };
    let (deep_boxes, deep_exchanges, deep_changed) = differ(
        &view::view(old, old_tree, &all(old_tree)),
        &view::view(new, new_tree, &all(new_tree)),
    );
    let closed: BTreeSet<&str> = now
        .boxes
        .iter()
        .filter(|b| !b.open)
        .map(|b| b.id.as_str())
        .collect();
    let shown_changes: BTreeSet<&str> = boxes
        .iter()
        .map(|b| b.id.as_str())
        .chain(changed.iter().map(String::as_str))
        .collect();
    let mut inside = BTreeSet::new();
    let touched = deep_boxes
        .iter()
        .map(|b| b.id.clone())
        .chain(deep_changed)
        .chain(
            deep_exchanges
                .iter()
                .flat_map(|x| [x.asker.clone(), x.answerer.clone()]),
        );
    for id in touched {
        // The innermost closed box shown that holds it, short of the box itself.
        let c = chain(&id);
        if let Some(b) = c
            .iter()
            .rev()
            .find(|a| closed.contains(a.as_str()) && **a != id)
            && !shown_changes.contains(b.as_str())
        {
            inside.insert(b.clone());
        }
    }
    Comparison {
        boxes,
        exchanges,
        changed,
        inside: inside.into_iter().collect(),
    }
}

/// The comparison as text, a line a change: `+` added, `-` removed, `~` changed, `*` changed
/// inside.
pub fn summary(c: &Comparison) -> String {
    let set = |ds: &[String]| format!("{{{}}}", ds.join(", "));
    let mut out = String::new();
    for b in &c.boxes {
        let mark = if b.change == Change::Added { '+' } else { '-' };
        out.push_str(&format!("{mark} box {}\n", b.id));
    }
    for id in &c.changed {
        out.push_str(&format!("~ box {id}\n"));
    }
    for id in &c.inside {
        out.push_str(&format!("* box {id}\n"));
    }
    for x in &c.exchanges {
        let line = match x.change {
            Change::Added => format!(
                "+ {} -> {} : {} -> {}",
                x.asker,
                x.answerer,
                set(&x.given),
                set(&x.got)
            ),
            Change::Removed => format!(
                "- {} -> {} : {} -> {}",
                x.asker,
                x.answerer,
                set(&x.was_given),
                set(&x.was_got)
            ),
            Change::Changed => format!(
                "~ {} -> {} : {} -> {} (was {} -> {})",
                x.asker,
                x.answerer,
                set(&x.given),
                set(&x.got),
                set(&x.was_given),
                set(&x.was_got)
            ),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}
