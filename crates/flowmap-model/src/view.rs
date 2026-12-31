//! The view query (design: Process split): which boxes are open decides which boxes show,
//! and the model writes the trace for exactly that view. The webview sends box ids only.
//!
//! Box ids: `.` is the system, `a/b/` a folder, `a/b/c.ts` a file, `a/b/c.ts#f` a function,
//! `store:a/b/c.ts#S.x` a store, `actor:User` an actor, `group:a/|name` a group of `a/`'s children (Rule 10.6).

use crate::groups::Groups;
use crate::model::Model;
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
    /// Children of one folder a person named as one box (Rule 10.6).
    Group,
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
    /// A group's note, as its person wrote it.
    pub note: Option<String>,
}

/// Every box of a use case, from its function-level trace, with the groups it was given.
#[derive(Clone, Debug)]
pub struct Tree {
    pub nodes: BTreeMap<String, TreeNode>,
    groups: Groups,
    /// For each folder or file of the tree that a group could hold, the group that holds it, if any: worked out
    /// once while the tree is built, so `chain` (and every `fold`) runs no glob for the tree's own boxes.
    holders: BTreeMap<String, Option<String>>,
}

/// Whether a group could stand between `parent` and `child`: a folder's (or the system's) folder or file.
fn holdable(parent: &str, child: &str) -> bool {
    matches!(kind_of(parent), BoxKind::System | BoxKind::Folder) && matches!(kind_of(child), BoxKind::Folder | BoxKind::File)
}

/// The chain of containers from the system down to `b`, `b` included, as its id names them.
///
/// It leaves out the groups of `b`'s folders, which only a [`Tree`] knows (`Tree::chain`). A group's own chain is
/// its parent's.
#[must_use]
pub fn chain(b: &str) -> Vec<String> {
    if b.starts_with("actor:") {
        return vec![b.to_owned()];
    }
    if let Some((parent, _)) = b.strip_prefix("group:").and_then(|g| g.split_once('|')) {
        let mut out = if parent == SYSTEM { vec![SYSTEM.to_owned()] } else { chain(parent) };
        out.push(b.to_owned());
        return out;
    }
    let mut out = vec![SYSTEM.to_owned()];
    let path = b.strip_prefix("store:").unwrap_or(b);
    let (file, member) = match path.split_once('#') {
        Some((f, _)) => (f, true),
        None => (path, false),
    };
    let folder_only = file.ends_with('/');
    let dirs: Vec<&str> = file.trim_end_matches('/').split('/').collect();
    let n = if folder_only { dirs.len() } else { dirs.len() - 1 };
    let mut folder = String::new();
    for d in dirs.iter().take(n) {
        folder.push_str(d);
        folder.push('/');
        out.push(folder.clone());
    }
    if !folder_only && !file.is_empty() {
        out.push(file.to_owned());
    }
    if member {
        out.push(b.to_owned());
    }
    out
}

fn kind_of(id: &str) -> BoxKind {
    if id.starts_with("actor:") {
        BoxKind::Actor
    } else if id == SYSTEM {
        BoxKind::System
    } else if id.starts_with("group:") {
        BoxKind::Group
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
        BoxKind::Actor => id.strip_prefix("actor:").unwrap_or(id).to_owned(),
        BoxKind::System => system.to_owned(),
        BoxKind::UseCase => id.strip_prefix("case:").unwrap_or(id).to_owned(),
        BoxKind::Group => id.rsplit_once('|').map_or(id, |(_, s)| s).to_owned(),
        BoxKind::Function | BoxKind::Store => id.split_once('#').map_or(id, |(_, m)| m).to_owned(),
        BoxKind::Folder => id.trim_end_matches('/').rsplit('/').next().unwrap_or(id).to_owned() + "/",
        BoxKind::File => id.rsplit('/').next().unwrap_or(id).to_owned(),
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
    #[must_use]
    pub fn from_trace(trace: &Trace, system: &str) -> Self {
        Self::grouped(trace, system, Groups::default())
    }

    /// The tree with `groups` (already as seen from the analyzed folder: `Groups::for_source`) between their
    /// parents and the children they hold.
    ///
    /// # Panics
    ///
    /// If a box's parent is not in the tree, which building it from `trace` rules out.
    #[must_use]
    pub fn grouped(trace: &Trace, system: &str, groups: Groups) -> Self {
        let mut t = Self { nodes: BTreeMap::new(), groups, holders: BTreeMap::new() };
        t.add(SYSTEM, system);
        for l in &trace.lines {
            for b in boxes_of(&l.fact, l.kind) {
                t.add(b, system);
            }
        }
        let parents: Vec<Option<String>> = t.nodes.values().filter(|n| n.kind == BoxKind::Function).map(|n| n.parent.clone()).collect();
        for mut p in parents {
            while let Some(id) = p.take() {
                #[expect(clippy::expect_used, reason = "`add` puts every box's parents in the tree")]
                let n = t.nodes.get_mut(&id).expect("parent exists");
                n.functions += 1;
                p.clone_from(&n.parent);
            }
        }
        t
    }

    /// The groups this tree was built with.
    #[must_use]
    pub const fn groups(&self) -> &Groups {
        &self.groups
    }

    /// The chain of containers from the system down to `b`, `b` included, each group between its parent and
    /// the child it holds.
    #[must_use]
    pub fn chain(&self, b: &str) -> Vec<String> {
        let plain = chain(b);
        if self.groups.is_empty() {
            return plain;
        }
        let mut out = Vec::with_capacity(plain.len() + 1);
        let mut prev: Option<&str> = None;
        for id in &plain {
            if let Some(p) = prev
                && holdable(p, id)
                && let Some(g) = self.holders.get(id).map_or_else(|| self.groups.holder(p, id).map(|g| g.id.as_str()), Option::as_deref)
            {
                out.push(g.to_owned());
            }
            out.push(id.clone());
            prev = Some(id);
        }
        out
    }

    /// Works out once which group holds each box of `b`'s plain chain that one could hold.
    fn learn_holders(&mut self, b: &str) {
        if self.groups.is_empty() {
            return;
        }
        let plain = chain(b);
        for pair in plain.windows(2) {
            if let [p, id] = pair
                && holdable(p, id)
                && !self.holders.contains_key(id)
            {
                let holder = self.groups.holder(p, id).map(|g| g.id.clone());
                self.holders.insert(id.clone(), holder);
            }
        }
    }

    fn add(&mut self, b: &str, system: &str) {
        self.learn_holders(b);
        let mut parent: Option<String> = None;
        for id in self.chain(b) {
            if self.nodes.contains_key(&id) {
                parent = Some(id);
                continue;
            }
            if let Some(p) = &parent {
                #[expect(clippy::expect_used, reason = "the chain is walked from the root, so the parent was added on the step before")]
                let kids = &mut self.nodes.get_mut(p).expect("parent added first").children;
                kids.push(id.clone());
                kids.sort();
            }
            let group = self.groups.get(&id);
            let label = group.map_or_else(|| label_of(&id, system), |g| g.name.clone());
            let note = group.and_then(|g| g.note.clone());
            self.nodes.insert(
                id.clone(),
                TreeNode {
                    id: id.clone(),
                    kind: kind_of(&id),
                    label,
                    parent: parent.replace(id),
                    children: Vec::new(),
                    functions: 0,
                    note,
                },
            );
        }
    }

    /// Opens `id`, and with it every chain of boxes below that each hold one box
    /// (design: Expansion). Functions and stores have nothing to open.
    pub fn open(&self, open: &mut BTreeSet<String>, id: &str) {
        let mut cur = id.to_owned();
        loop {
            let Some(n) = self.nodes.get(&cur) else {
                return;
            };
            if n.children.is_empty() {
                return;
            }
            open.insert(cur.clone());
            match n.children.as_slice() {
                [only] if self.nodes.get(only).is_some_and(|o| !o.children.is_empty()) => cur = only.clone(),
                _ => return,
            }
        }
    }

    /// Closes `id` and everything inside it.
    pub fn close(&self, open: &mut BTreeSet<String>, id: &str) {
        open.retain(|o| !self.chain(o).iter().any(|c| c == id));
    }

    /// The box that shows `b` when `open` are the open boxes: `b` itself if every container
    /// above it is open, else the outermost closed one.
    #[must_use]
    pub fn fold(&self, b: &str, open: &BTreeSet<String>) -> String {
        let c = self.chain(b);
        // A chain starts at the system, or is an actor on its own: never empty.
        let Some((mut cur, below)) = c.split_first() else {
            return b.to_owned();
        };
        for next in below {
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
    /// A group's note (Rule 10.6).
    pub note: Option<String>,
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
    /// Each group on screen and the folders and files it holds (Rule 10.6): what an id alone does not say.
    pub members: Vec<(String, Vec<String>)>,
}

/// The view for one set of open boxes.
pub fn view(model: &Model, tree: &Tree, open: &BTreeSet<String>) -> View {
    let trace = model.trace(&|b: &str| tree.fold(b, open));
    let mut v = View {
        actors: Vec::new(),
        boxes: Vec::new(),
        exchanges: Vec::new(),
        notes: Vec::new(),
        gaps: Vec::new(),
        parts: Vec::new(),
        names: Vec::new(),
        members: Vec::new(),
    };
    let mut visible: BTreeSet<String> = BTreeSet::new();
    for l in &trace.lines {
        let f = &l.fact;
        let rest = f.split_once(' ').map_or("", |(_, r)| r);
        let (head, tail) = rest.split_once(" : ").unwrap_or((rest, ""));
        match l.kind {
            // An actor has a line per fact (`entry`, `answers`, `receives`): it is named once.
            Kind::Actor if v.actors.iter().any(|a| a == head) => {}
            Kind::Actor => v.actors.push(head.to_owned()),
            Kind::Exchange => {
                let (asker, answerer) = head.split_once(" -> ").unwrap_or((head, ""));
                let Some((given, r)) = split_set(tail) else {
                    continue;
                };
                let Some((got, rest)) = r.strip_prefix(" -> ").and_then(split_set) else {
                    continue;
                };
                let when = rest.strip_prefix(" when ").map(str::to_owned);
                visible.insert(asker.to_owned());
                visible.insert(answerer.to_owned());
                v.exchanges.push(Exchange {
                    id: v.exchanges.len(),
                    asker: asker.to_owned(),
                    answerer: answerer.to_owned(),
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
                let from = r.strip_prefix(" from ").and_then(split_set).map(|(s, _)| s).unwrap_or_default();
                visible.insert(head.to_owned());
                v.notes.push(Note { box_id: head.to_owned(), verb, data, from });
            }
            Kind::Gap => {
                visible.insert(head.to_owned());
                v.gaps.push(Gap { box_id: head.to_owned(), text: tail.to_owned() });
            }
            Kind::Part => {
                if let Some((p, w)) = rest.split_once(" of ") {
                    v.parts.push((p.to_owned(), w.to_owned()));
                }
            }
            Kind::Name => {
                let mut at = None;
                let mut locals = Vec::new();
                for (b, n) in tail.split(' ').filter_map(|kv| kv.split_once('=')) {
                    if b == "at" {
                        at = Some(n.to_owned());
                    } else {
                        locals.push((b.to_owned(), n.to_owned()));
                    }
                }
                v.names.push(Name { datum: head.to_owned(), at, locals });
            }
        }
    }
    shown_boxes(tree, open, &visible, &mut v);
    v
}

/// Every box of the tree whose container is open, with or without lines, and each group's members.
fn shown_boxes(tree: &Tree, open: &BTreeSet<String>, visible: &BTreeSet<String>, v: &mut View) {
    for n in tree.nodes.values() {
        let shown = n
            .parent
            .as_ref()
            .map_or_else(|| n.kind != BoxKind::Actor || visible.contains(&n.id), |p| open.contains(p) && tree.fold(p, open) == *p);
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
            note: n.note.clone(),
        });
        if n.kind == BoxKind::Group {
            v.members.push((n.id.clone(), n.children.clone()));
        }
    }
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
        let c = self.chain(id);
        let containers = c.split_last().map(|(_, up)| up).unwrap_or_default();
        for a in containers {
            if self.nodes.get(a).is_some_and(|n| !n.children.is_empty()) {
                open.insert(a.clone());
            }
        }
    }
}

/// Boxes and data whose name holds `query`, ignoring case, best first; at most `limit`.
///
/// First a whole-name match, then a name that starts with it, then one that holds it, then a match in
/// the box's path or in a name the code gives a datum.
#[must_use]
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
        let method = n.label.rsplit_once('.').map(|(_, m)| m).filter(|_| n.kind == BoxKind::Function);
        let score = [Some(n.label.as_str()), method]
            .into_iter()
            .flatten()
            .filter_map(rank)
            .min()
            .or_else(|| path.to_lowercase().contains(&q).then_some(3));
        if let Some(score) = score {
            let detail = n
                .parent
                .as_ref()
                .and_then(|p| tree.nodes.get(p))
                .filter(|p| p.kind != BoxKind::System)
                // A group's id is not a path: it is named by its label.
                .map(|p| if p.kind == BoxKind::Group { p.label.clone() } else { p.id.clone() })
                .unwrap_or_default();
            hits.push((score, Hit { kind: HitKind::Box, box_id: n.id.clone(), label: n.label.clone(), detail, datum: None }));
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
            let b = if code(&x.asker) { &x.asker } else { &x.answerer };
            home.entry(d).or_insert(b);
        }
        for d in &x.got {
            let b = if code(&x.answerer) { &x.answerer } else { &x.asker };
            home.entry(d).or_insert(b);
        }
    }
    let locals: BTreeMap<&str, &Vec<(String, String)>> = v.names.iter().map(|n| (n.datum.as_str(), &n.locals)).collect();
    for (d, b) in home {
        let bare = d.split('#').next().unwrap_or(d);
        let label_of = |b: &str| tree.nodes.get(b).map_or_else(|| b.to_owned(), |n| n.label.clone());
        let (score, detail) = if let Some(s) = rank(bare).or_else(|| rank(d)) {
            (s, format!("in {}", label_of(b)))
        } else {
            let Some((lb, ln)) = locals.get(d).into_iter().flat_map(|ls| ls.iter()).find(|(_, n)| n.to_lowercase().contains(&q)) else {
                continue;
            };
            (3, format!("{ln} in {}", label_of(lb)))
        };
        hits.push((score, Hit { kind: HitKind::Datum, box_id: b.to_owned(), label: d.to_owned(), detail, datum: Some(d.to_owned()) }));
    }
    hits.sort_by(|(a, x), (b, y)| {
        a.cmp(b).then(x.label.len().cmp(&y.label.len())).then(x.label.cmp(&y.label)).then(x.box_id.cmp(&y.box_id))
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

#[must_use]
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
    Path { upstream: walk(&up), downstream: walk(&down) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Parts;

    #[test]
    fn chains_run_from_the_system_down() {
        assert_eq!(chain("a/b/c.ts#f"), [".", "a/", "a/b/", "a/b/c.ts", "a/b/c.ts#f"]);
        assert_eq!(chain("store:c.ts#S.x"), [".", "c.ts", "store:c.ts#S.x"]);
        assert_eq!(chain("a/"), [".", "a/"]);
        assert_eq!(chain("actor:User"), ["actor:User"]);
        assert_eq!(chain("group:a/|ui"), [".", "a/", "group:a/|ui"]);
        assert_eq!(chain("group:.|ui"), [".", "group:.|ui"]);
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
        let t = tree();
        let open: BTreeSet<String> = [".".into(), "a/".into()].into();
        assert_eq!(t.fold("a/b/x.ts#f", &open), "a/b/");
        assert_eq!(t.fold("a/c.ts#g", &open), "a/c.ts");
        assert_eq!(t.fold("a/c.ts#g", &BTreeSet::new()), ".");
        assert_eq!(t.fold("actor:User", &BTreeSet::new()), "actor:User");
    }

    #[test]
    fn opening_follows_single_child_chains() {
        let t = tree();
        let mut open = BTreeSet::new();
        t.open(&mut open, ".");
        // The system holds only a/, which holds b/ and c.ts: stop there.
        assert_eq!(open, [".".to_owned(), "a/".to_owned()].into());
        t.open(&mut open, "a/b/");
        assert!(open.contains("a/b/x.ts"));
        t.close(&mut open, "a/");
        assert_eq!(open, [".".to_owned()].into());
        assert_eq!(t.nodes["."].functions, 2);
        assert_eq!(t.nodes["a/b/"].label, "b/");
    }

    #[test]
    fn an_actor_with_several_facts_is_named_once() {
        let model = Model::new(Parts {
            actors: vec![
                "actor User : entry a.ts#f".into(),
                "actor User : answers env.args".into(),
                "actor Terminal : receives print!".into(),
                "actor Terminal : receives println!".into(),
            ],
            ..Parts::default()
        });
        let t = Tree::from_trace(&model.trace(&|b: &str| b.to_owned()), "demo");
        assert_eq!(view(&model, &t, &BTreeSet::new()).actors, ["Terminal", "User"]);
    }

    fn grouped() -> Tree {
        let t = Trace::parse(
            "actor User : entry a/b/x.ts#f\n\
             exchange actor:User -> a/b/x.ts#f : {Click} -> {blob}\n\
             exchange a/b/x.ts#f -> a/c.ts#g : {canvas} -> {blob}\n\
             exchange a/c.ts#g -> a/d.ts#h : {canvas} -> {blob}\n\
             annotate a/d.ts#h : creates {blob} from {canvas}",
        )
        .unwrap();
        let g = Groups::parse("[[group]]\nname = \"Drawing\"\nnote = \"Makes the blob\"\nparent = \"a/\"\nmembers = [\"c.ts\", \"d.*\"]")
            .unwrap();
        Tree::grouped(&t, "demo", g)
    }

    #[test]
    fn a_group_sits_between_its_parent_and_the_children_it_holds() {
        let t = grouped();
        assert_eq!(t.chain("a/c.ts#g"), [".", "a/", "group:a/|drawing", "a/c.ts", "a/c.ts#g"]);
        assert_eq!(t.chain("a/b/x.ts#f"), [".", "a/", "a/b/", "a/b/x.ts", "a/b/x.ts#f"]);
        // A box the tree has not seen is still placed by the globs.
        assert_eq!(t.chain("a/d.js#z"), [".", "a/", "group:a/|drawing", "a/d.js", "a/d.js#z"]);
        let g = &t.nodes["group:a/|drawing"];
        assert_eq!((g.kind, g.label.as_str(), g.note.as_deref()), (BoxKind::Group, "Drawing", Some("Makes the blob")));
        assert_eq!(g.children, ["a/c.ts", "a/d.ts"]);
        assert_eq!(g.functions, 2);
        assert_eq!(t.nodes["a/"].children, ["a/b/", "group:a/|drawing"]);
        let open: BTreeSet<String> = [".".into(), "a/".into()].into();
        assert_eq!(t.fold("a/d.ts#h", &open), "group:a/|drawing");
        let mut closing = open.clone();
        closing.insert("group:a/|drawing".into());
        closing.insert("a/c.ts".into());
        t.close(&mut closing, "group:a/|drawing");
        assert_eq!(closing, open);
        let mut shown = BTreeSet::new();
        t.reveal(&mut shown, "a/d.ts#h");
        assert!(shown.contains("group:a/|drawing") && shown.contains("a/d.ts"));
    }

    #[test]
    fn a_closed_group_is_drawn_as_one_box_with_its_lines_redrawn_to_it() {
        let t = grouped();
        let trace = Trace::parse(
            "actor User : entry a/b/x.ts#f\n\
             exchange actor:User -> a/b/x.ts#f : {Click} -> {blob}\n\
             exchange a/b/x.ts#f -> a/c.ts#g : {canvas} -> {blob}\n\
             exchange a/c.ts#g -> a/d.ts#h : {canvas} -> {blob}\n\
             annotate a/d.ts#h : creates {blob} from {canvas}",
        )
        .unwrap();
        // Folding by the tree: the exchange inside the group disappears, the one crossing it is redrawn.
        let open: BTreeSet<String> = [".".into(), "a/".into()].into();
        let folded: BTreeSet<(String, String)> = trace
            .lines
            .iter()
            .filter(|l| l.kind == Kind::Exchange)
            .filter_map(|l| {
                boxes_of(&l.fact, l.kind).split_first().map(|(a, b)| (t.fold(a, &open), t.fold(b.first().copied().unwrap_or(""), &open)))
            })
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(folded, [("a/b/".to_owned(), "group:a/|drawing".to_owned()), ("actor:User".to_owned(), "a/b/".to_owned())].into());
    }
}
