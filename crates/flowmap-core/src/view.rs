//! The view query (design: Process split): which boxes are open decides which boxes show,
//! and the model writes the trace for exactly that view. The webview sends box ids only.
//!
//! Box ids: `.` is the system, `a/b/` a folder, `a/b/c.ts` a file, `a/b/c.ts#f` a function,
//! `store:a/b/c.ts#S.x` a store, `actor:User` an actor.

use crate::flow::Model;
use crate::trace::{Kind, Trace, split_set};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The id of the system box, the whole analyzed folder.
pub const SYSTEM: &str = ".";

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum BoxKind {
    Actor,
    System,
    /// A use case, in the system view: opening it shows its own diagram.
    UseCase,
    Folder,
    File,
    Function,
    Store,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub kind: BoxKind,
    pub label: String,
    pub parent: Option<String>,
    pub children: Vec<String>,
    /// Functions inside, at any depth (design: Visual encoding).
    pub functions: usize,
}

/// Every box of a use case, from its function-level trace.
#[derive(Clone, Debug)]
pub struct Tree {
    pub nodes: BTreeMap<String, TreeNode>,
}

/// The chain of containers from the system down to `b`, `b` included.
pub(crate) fn chain(b: &str) -> Vec<String> {
    if b.starts_with("actor:") {
        return vec![b.to_string()];
    }
    let mut out = vec![SYSTEM.to_string()];
    let path = b.strip_prefix("store:").unwrap_or(b);
    let (file, member) = match path.split_once('#') {
        Some((f, _)) => (f, true),
        None => (path, false),
    };
    let folder_only = file.ends_with('/');
    let dirs: Vec<&str> = file.trim_end_matches('/').split('/').collect();
    let n = if folder_only {
        dirs.len()
    } else {
        dirs.len() - 1
    };
    for i in 0..n {
        out.push(format!("{}/", dirs[..=i].join("/")));
    }
    if !folder_only && !file.is_empty() {
        out.push(file.to_string());
    }
    if member {
        out.push(b.to_string());
    }
    out
}

fn kind_of(id: &str) -> BoxKind {
    if id.starts_with("actor:") {
        BoxKind::Actor
    } else if id == SYSTEM {
        BoxKind::System
    } else if id.starts_with("store:") {
        BoxKind::Store
    } else if id.contains('#') {
        BoxKind::Function
    } else if id.ends_with('/') {
        BoxKind::Folder
    } else {
        BoxKind::File
    }
}

fn label_of(id: &str, system: &str) -> String {
    match kind_of(id) {
        BoxKind::Actor => id["actor:".len()..].to_string(),
        BoxKind::System => system.to_string(),
        BoxKind::UseCase => id.strip_prefix("case:").unwrap_or(id).to_string(),
        BoxKind::Function | BoxKind::Store => id.split_once('#').map_or(id, |(_, m)| m).to_string(),
        BoxKind::Folder => {
            id.trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(id)
                .to_string()
                + "/"
        }
        BoxKind::File => id.rsplit('/').next().unwrap_or(id).to_string(),
    }
}

/// The box ids a trace line names.
fn boxes_of(fact: &str, kind: Kind) -> Vec<&str> {
    let rest = fact.split_once(' ').map_or("", |(_, r)| r);
    let head = rest.split(" : ").next().unwrap_or("");
    match kind {
        Kind::Exchange => head.split(" -> ").collect(),
        Kind::Annotate | Kind::Gap => vec![head],
        _ => Vec::new(),
    }
}

impl Tree {
    /// `system` labels the system box, usually the analyzed folder's name.
    pub fn from_trace(trace: &Trace, system: &str) -> Tree {
        let mut t = Tree {
            nodes: BTreeMap::new(),
        };
        t.add(SYSTEM, system);
        for l in &trace.lines {
            for b in boxes_of(&l.fact, l.kind) {
                t.add(b, system);
            }
        }
        let functions: Vec<String> = t
            .nodes
            .values()
            .filter(|n| n.kind == BoxKind::Function)
            .map(|n| n.id.clone())
            .collect();
        for f in functions {
            let mut p = t.nodes[&f].parent.clone();
            while let Some(id) = p {
                let n = t.nodes.get_mut(&id).expect("parent exists");
                n.functions += 1;
                p = n.parent.clone();
            }
        }
        t
    }

    fn add(&mut self, b: &str, system: &str) {
        let c = chain(b);
        for (i, id) in c.iter().enumerate() {
            if self.nodes.contains_key(id) {
                continue;
            }
            let parent = i.checked_sub(1).map(|j| c[j].clone());
            if let Some(p) = &parent {
                let kids = &mut self.nodes.get_mut(p).expect("parent added first").children;
                kids.push(id.clone());
                kids.sort();
            }
            self.nodes.insert(
                id.clone(),
                TreeNode {
                    id: id.clone(),
                    kind: kind_of(id),
                    label: label_of(id, system),
                    parent,
                    children: Vec::new(),
                    functions: 0,
                },
            );
        }
    }

    /// Opens `id`, and with it every chain of boxes below that each hold one box
    /// (design: Expansion). Functions and stores have nothing to open.
    pub fn open(&self, open: &mut BTreeSet<String>, id: &str) {
        let mut cur = id.to_string();
        loop {
            let Some(n) = self.nodes.get(&cur) else {
                return;
            };
            if n.children.is_empty() {
                return;
            }
            open.insert(cur.clone());
            match n.children.as_slice() {
                [only] if !self.nodes[only].children.is_empty() => cur = only.clone(),
                _ => return,
            }
        }
    }

    /// Closes `id` and everything inside it.
    pub fn close(&self, open: &mut BTreeSet<String>, id: &str) {
        open.retain(|o| !chain(o).iter().any(|c| c == id));
    }

    /// The box that shows `b` when `open` are the open boxes: `b` itself if every container
    /// above it is open, else the outermost closed one.
    pub fn fold(b: &str, open: &BTreeSet<String>) -> String {
        let c = chain(b);
        let mut cur = &c[0];
        for next in &c[1..] {
            if !open.contains(cur) {
                break;
            }
            cur = next;
        }
        cur.clone()
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct VisibleBox {
    pub id: String,
    pub kind: BoxKind,
    pub label: String,
    /// The open box this one is drawn inside; `None` at the top.
    pub parent: Option<String>,
    pub open: bool,
    /// Boxes inside, for a closed box's Open button.
    pub children: usize,
    pub functions: usize,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub id: usize,
    pub asker: String,
    pub answerer: String,
    pub given: Vec<String>,
    pub got: Vec<String>,
    /// The asker's undecided condition around this exchange (Rule 8.6).
    pub when: Option<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Reads,
    Creates,
    Updates,
    Delivers,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Note {
    #[serde(rename = "box")]
    pub box_id: String,
    pub verb: Verb,
    pub data: Vec<String>,
    pub from: Vec<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    #[serde(rename = "box")]
    pub box_id: String,
    pub text: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub datum: String,
    /// Where it was made, `file:line`, for data numbered apart from a namesake (Rule 2.7).
    pub at: Option<String>,
    /// Local name in each open box that calls it something else.
    pub locals: Vec<(String, String)>,
}

/// What the webview draws: the visible boxes, every exchange crossing them, their
/// annotations and gaps. Exchanges hidden inside a closed box are not sent.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub actors: Vec<String>,
    pub boxes: Vec<VisibleBox>,
    pub exchanges: Vec<Exchange>,
    pub notes: Vec<Note>,
    pub gaps: Vec<Gap>,
    pub parts: Vec<(String, String)>,
    pub names: Vec<Name>,
}

/// The view for one set of open boxes.
pub fn view(model: &Model, tree: &Tree, open: &BTreeSet<String>) -> View {
    let trace = model.trace(&|b: &str| Tree::fold(b, open));
    let mut v = View {
        actors: Vec::new(),
        boxes: Vec::new(),
        exchanges: Vec::new(),
        notes: Vec::new(),
        gaps: Vec::new(),
        parts: Vec::new(),
        names: Vec::new(),
    };
    let mut visible: BTreeSet<String> = BTreeSet::new();
    for l in &trace.lines {
        let f = &l.fact;
        let rest = f.split_once(' ').map_or("", |(_, r)| r);
        let (head, tail) = rest.split_once(" : ").unwrap_or((rest, ""));
        match l.kind {
            Kind::Actor => v.actors.push(head.to_string()),
            Kind::Exchange => {
                let (asker, answerer) = head.split_once(" -> ").unwrap_or((head, ""));
                let Some((given, r)) = split_set(tail) else {
                    continue;
                };
                let Some((got, rest)) = r.strip_prefix(" -> ").and_then(split_set) else {
                    continue;
                };
                let when = rest.strip_prefix(" when ").map(str::to_string);
                visible.insert(asker.to_string());
                visible.insert(answerer.to_string());
                v.exchanges.push(Exchange {
                    id: v.exchanges.len(),
                    asker: asker.to_string(),
                    answerer: answerer.to_string(),
                    given,
                    got,
                    when,
                });
            }
            Kind::Annotate => {
                let Some((verb, r)) = tail.split_once(' ') else {
                    continue;
                };
                let verb = match verb {
                    "reads" => Verb::Reads,
                    "creates" => Verb::Creates,
                    "updates" => Verb::Updates,
                    "delivers" => Verb::Delivers,
                    _ => continue,
                };
                let Some((data, r)) = split_set(r) else {
                    continue;
                };
                let from = r
                    .strip_prefix(" from ")
                    .and_then(split_set)
                    .map(|(s, _)| s)
                    .unwrap_or_default();
                visible.insert(head.to_string());
                v.notes.push(Note {
                    box_id: head.to_string(),
                    verb,
                    data,
                    from,
                });
            }
            Kind::Gap => {
                visible.insert(head.to_string());
                v.gaps.push(Gap {
                    box_id: head.to_string(),
                    text: tail.to_string(),
                });
            }
            Kind::Part => {
                if let Some((p, w)) = rest.split_once(" of ") {
                    v.parts.push((p.to_string(), w.to_string()));
                }
            }
            Kind::Name => {
                let mut at = None;
                let mut locals = Vec::new();
                for (b, n) in tail.split(' ').filter_map(|kv| kv.split_once('=')) {
                    if b == "at" {
                        at = Some(n.to_string());
                    } else {
                        locals.push((b.to_string(), n.to_string()));
                    }
                }
                v.names.push(Name {
                    datum: head.to_string(),
                    at,
                    locals,
                });
            }
        }
    }
    // Every box of the tree whose container is open shows, with or without lines.
    for n in tree.nodes.values() {
        let shown = match &n.parent {
            None => n.kind != BoxKind::Actor || visible.contains(&n.id),
            Some(p) => open.contains(p) && Tree::fold(p, open) == *p,
        };
        if !shown {
            continue;
        }
        v.boxes.push(VisibleBox {
            id: n.id.clone(),
            kind: n.kind,
            label: n.label.clone(),
            parent: n.parent.clone(),
            open: open.contains(&n.id) && !n.children.is_empty(),
            children: n.children.len(),
            functions: n.functions,
        });
    }
    v
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HitKind {
    Box,
    Datum,
}

/// One match of a search (design: Search): a box, or a datum and the box it is first met in.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: HitKind,
    /// The box to show: the box itself, or where the datum is made or first passed.
    #[serde(rename = "box")]
    pub box_id: String,
    /// What matched: the box's label, or the datum's.
    pub label: String,
    /// Where it is: the box's container, or for a datum the box it is shown in and, when
    /// that is what matched, the name the code calls it there.
    pub detail: String,
    pub datum: Option<String>,
}

impl Tree {
    /// Opens every container of `id`, so the box itself shows (design: Search).
    pub fn reveal(&self, open: &mut BTreeSet<String>, id: &str) {
        let c = chain(id);
        for a in &c[..c.len().saturating_sub(1)] {
            if self.nodes.get(a).is_some_and(|n| !n.children.is_empty()) {
                open.insert(a.clone());
            }
        }
    }
}

/// Boxes and data whose name holds `query`, ignoring case, best first: a whole-name match,
/// then a name that starts with it, then one that holds it, then a match in the box's path
/// or in a name the code gives a datum. At most `limit`.
pub fn search(model: &Model, tree: &Tree, query: &str, limit: usize) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let rank = |name: &str| {
        let n = name.to_lowercase();
        if n == q {
            Some(0)
        } else if n.starts_with(&q) {
            Some(1)
        } else if n.contains(&q) {
            Some(2)
        } else {
            None
        }
    };
    let mut hits: Vec<(u8, Hit)> = Vec::new();
    for n in tree.nodes.values() {
        if n.parent.is_none() && n.kind == BoxKind::System {
            continue;
        }
        let path = n.id.strip_prefix("store:").unwrap_or(&n.id);
        // `Class.method` matches by its method too: `control` finds `X.control` first.
        let method = n
            .label
            .rsplit_once('.')
            .map(|(_, m)| m)
            .filter(|_| n.kind == BoxKind::Function);
        let score = [Some(n.label.as_str()), method]
            .into_iter()
            .flatten()
            .filter_map(|l| rank(l))
            .min()
            .or_else(|| path.to_lowercase().contains(&q).then_some(3));
        if let Some(score) = score {
            let detail = n
                .parent
                .as_ref()
                .and_then(|p| tree.nodes.get(p))
                .filter(|p| p.kind != BoxKind::System)
                .map(|p| p.id.clone())
                .unwrap_or_default();
            hits.push((
                score,
                Hit {
                    kind: HitKind::Box,
                    box_id: n.id.clone(),
                    label: n.label.clone(),
                    detail,
                    datum: None,
                },
            ));
        }
    }
    // Data, from the trace with every box open: where each is made, else first passed.
    let all: BTreeSet<String> = tree.nodes.keys().cloned().collect();
    let v = view(model, tree, &all);
    let mut home: BTreeMap<&str, &str> = BTreeMap::new();
    for n in &v.notes {
        if n.verb == Verb::Creates {
            for d in &n.data {
                home.entry(d).or_insert(&n.box_id);
            }
        }
    }
    // Else the box that first passes it on, or takes it from an actor: a box of the code,
    // not the actor.
    for x in &v.exchanges {
        let code = |b: &'_ str| !b.starts_with("actor:");
        for d in &x.given {
            let b = if code(&x.asker) {
                &x.asker
            } else {
                &x.answerer
            };
            home.entry(d).or_insert(b);
        }
        for d in &x.got {
            let b = if code(&x.answerer) {
                &x.answerer
            } else {
                &x.asker
            };
            home.entry(d).or_insert(b);
        }
    }
    let locals: BTreeMap<&str, &Vec<(String, String)>> = v
        .names
        .iter()
        .map(|n| (n.datum.as_str(), &n.locals))
        .collect();
    for (d, b) in home {
        let bare = d.split('#').next().unwrap_or(d);
        let label_of = |b: &str| tree.nodes.get(b).map_or(b.to_string(), |n| n.label.clone());
        let (score, detail) = match rank(bare).or_else(|| rank(d)) {
            Some(s) => (s, format!("in {}", label_of(b))),
            None => {
                let Some((lb, ln)) = locals
                    .get(d)
                    .into_iter()
                    .flat_map(|ls| ls.iter())
                    .find(|(_, n)| n.to_lowercase().contains(&q))
                else {
                    continue;
                };
                (3, format!("{ln} in {}", label_of(lb)))
            }
        };
        hits.push((
            score,
            Hit {
                kind: HitKind::Datum,
                box_id: b.to_string(),
                label: d.to_string(),
                detail,
                datum: Some(d.to_string()),
            },
        ));
    }
    hits.sort_by(|(a, x), (b, y)| {
        a.cmp(b)
            .then(x.label.len().cmp(&y.label.len()))
            .then(x.label.cmp(&y.label))
            .then(x.box_id.cmp(&y.box_id))
    });
    hits.into_iter().take(limit).map(|(_, h)| h).collect()
}

/// A datum's path (design: Path tracing): what it is made from and what it becomes.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Path {
    pub upstream: BTreeSet<String>,
    pub downstream: BTreeSet<String>,
}

pub fn path(v: &View, datum: &str) -> Path {
    let mut down: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut up: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for n in &v.notes {
        for d in &n.data {
            for f in &n.from {
                pairs.push((f, d));
            }
        }
    }
    // A part is read out of its whole.
    for (p, w) in &v.parts {
        pairs.push((w, p));
    }
    for (f, t) in pairs {
        down.entry(f).or_default().insert(t);
        up.entry(t).or_default().insert(f);
    }
    let walk = |g: &BTreeMap<&str, BTreeSet<&str>>| {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![datum];
        while let Some(d) = todo.pop() {
            for n in g.get(d).into_iter().flatten() {
                if *n != datum && seen.insert(n.to_string()) {
                    todo.push(n);
                }
            }
        }
        seen
    };
    Path {
        upstream: walk(&up),
        downstream: walk(&down),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_run_from_the_system_down() {
        assert_eq!(
            chain("a/b/c.ts#f"),
            [".", "a/", "a/b/", "a/b/c.ts", "a/b/c.ts#f"]
        );
        assert_eq!(chain("store:c.ts#S.x"), [".", "c.ts", "store:c.ts#S.x"]);
        assert_eq!(chain("a/"), [".", "a/"]);
        assert_eq!(chain("actor:User"), ["actor:User"]);
    }

    fn tree() -> Tree {
        let t = Trace::parse(
            "actor User : entry a/b/x.ts#f\n\
             exchange actor:User -> a/b/x.ts#f : {Click} -> {blob}\n\
             exchange a/b/x.ts#f -> a/c.ts#g : {canvas} -> {blob}\n\
             annotate a/c.ts#g : creates {blob} from {canvas}",
        )
        .unwrap();
        Tree::from_trace(&t, "demo")
    }

    #[test]
    fn folds_to_the_outermost_closed_box() {
        let open: BTreeSet<String> = [".".into(), "a/".into()].into();
        assert_eq!(Tree::fold("a/b/x.ts#f", &open), "a/b/");
        assert_eq!(Tree::fold("a/c.ts#g", &open), "a/c.ts");
        assert_eq!(Tree::fold("a/c.ts#g", &BTreeSet::new()), ".");
        assert_eq!(Tree::fold("actor:User", &BTreeSet::new()), "actor:User");
    }

    #[test]
    fn opening_follows_single_child_chains() {
        let t = tree();
        let mut open = BTreeSet::new();
        t.open(&mut open, ".");
        // The system holds only a/, which holds b/ and c.ts: stop there.
        assert_eq!(open, [".".to_string(), "a/".to_string()].into());
        t.open(&mut open, "a/b/");
        assert!(open.contains("a/b/x.ts"));
        t.close(&mut open, "a/");
        assert_eq!(open, [".".to_string()].into());
        assert_eq!(t.nodes["."].functions, 2);
        assert_eq!(t.nodes["a/b/"].label, "b/");
    }
}
