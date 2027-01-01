//! What one use case's analysis found, in no language's terms: the data, exchanges and annotations a
//! frontend reports, and how they are written as a trace for any set of open boxes (Rules 1–10).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::Level;
use crate::arena::Arena;
use crate::trace::{EMPTY_SET, Trace};

/// A datum's index in the model's data.
pub type D = usize;

/// One datum (Rule 2): where it came from, what it is made from, and what each box calls it.
#[derive(Clone, Debug, Default)]
pub struct Datum {
    /// Name from the first binding along the flow (Rule 2.2, 2.3).
    pub name: Option<String>,
    /// Source text of a literal; names it when nothing binds it (Rule 2.4).
    pub literal: Option<String>,
    /// `Some((parent, is_element))` for projections (Rule 4.4).
    pub part_of: Option<(D, bool)>,
    /// Box that created it; `None` when an actor gave it or a store holds it.
    pub created_in: Option<String>,
    /// Use case in which it was created.
    pub case: usize,
    pub deps: BTreeSet<D>,
    pub optional: bool,
    /// Each box's own name for it, first binding per box (Rule 2.8).
    pub locals: Vec<(String, String)>,
    /// The store box holding it, for store data and their parts (Rule 3).
    pub store: Option<String>,
    /// The constant value of a literal, for slicing (Rule 8.2).
    pub constant: Option<String>,
    /// The result of a call no tier could resolve: nothing created it (Rule 9.3).
    pub opaque: bool,
    /// `callee()`, the name of a call result that nothing binds (Rule 2.6).
    pub hint: Option<String>,
    /// A nested object literal passed in a call: one datum, named by its key, holding these (Rule 2.5).
    pub members: BTreeSet<D>,
    /// Where it was made, `file:line`, for telling same-name data apart (Rule 2.7).
    pub at: Option<String>,
    /// The expression that made it, without the call path: data made at one site by
    /// different callers share a label (Rule 2.12).
    pub site: Option<String>,
    /// The return statements that returned it, by box and where the statement starts: twins
    /// that a box returns from different statements are alternatives (Rule 2.12).
    pub returns: Vec<(String, u32)>,
    /// For a part: its key in the parent, `orderCrmSync` of `fastify.queues`.
    pub part_key: Option<String>,
    /// An output field made for the use case's actor: it takes the plain name (Rule 2.13).
    pub output: bool,
    /// For an object literal made into one datum: its keys and what each held (Rule 2.13).
    pub fields: Vec<(String, BTreeSet<D>)>,
    /// The name the code gives it, while a name from the app replaces it (Rule 2.11).
    /// `None`: no name from the app; `Some(None)`: one replaced a datum the code gave no name.
    pub code_name: Option<Option<String>>,
    /// `n` when it shares its name with another datum in some box: written `name#n` (Rule 2.7).
    pub number: usize,
}

/// One exchange (Rule 1): what the asker gave the answerer, and what it got back.
#[derive(Clone, Debug)]
pub struct Exchange {
    pub asker: String,
    pub answerer: String,
    pub given: BTreeSet<D>,
    pub got: BTreeSet<D>,
    pub case: usize,
    /// The undecided conditions of the asker's own branches it ran in (Rule 8.6).
    pub when: Option<String>,
    /// For a store write: the store's datum.
    pub written: Option<D>,
    /// The call in the code, for a call to a box: the same call reached by several
    /// callers is one line (Rule 1.19).
    pub site: Option<(usize, u32)>,
    /// For an exchange with an actor: the catalog function it was, such as
    /// `PrismaClient.orderReview.create` (design: System view).
    pub function: Option<String>,
    /// What the actor's side is called, when the code says: the queue a job is added to,
    /// `order-crm-sync` (design: System view).
    pub target: Option<String>,
    /// For a call to the Database: the table it reads or writes, when the code names it (a Rails model, `Order`;
    /// design: System view).
    pub model: Option<String>,
    /// The call it was made in, while the run goes on: the frontend's own place, which the model does not read.
    pub at: Option<(usize, u32)>,
    /// The call it was made in, `rel:line` (design: Jumping to the code).
    pub line: Option<String>,
}

/// Everything a frontend found for one use case, to make a [`Model`] of (`Model::new`).
///
/// Data are referred to by their index in `data` ([`D`]). Box ids are the trace's: `file#function`,
/// `store:file#name`, `actor:Name`.
#[derive(Debug, Default)]
pub struct Parts {
    /// Data the use case called on: an actor's sink took them.
    pub called: BTreeSet<D>,
    /// Unbalanced boxes and what they lack (Rule 9).
    pub gaps: BTreeSet<(String, String)>,
    /// Calls into outside packages no catalog entry covers (Rule 1.6).
    pub unknown: Vec<crate::unknown::UnknownCall>,
    /// The catalog entries the walk applied.
    pub hits: Vec<crate::catalog::Hit>,
    pub data: Vec<Datum>,
    pub exchanges: Vec<Exchange>,
    pub actors: Vec<String>,
    /// Data handed to an actor's sink.
    pub sink_inputs: BTreeSet<D>,
    /// For a site's use case: what each box of the setup had for the handler from outside it (the entry's
    /// parameters, replies and store reads the setup's own effects were, dropped with them).
    pub setup_given: Option<BTreeMap<String, BTreeSet<D>>>,
    /// A schedule the setup made (Rule 6.18): its calls that lead to the add are kept.
    pub scheduled: bool,
    /// What each box reads (`reads {x}`).
    pub reads: BTreeMap<String, BTreeSet<D>>,
    /// What each box updates, and from what (`updates {x} from {y}`).
    pub updates: BTreeMap<(String, D), BTreeSet<D>>,
    /// Store writes: each store datum and what it was written from.
    pub store_updates: BTreeMap<(String, D), BTreeSet<D>>,
    /// What each box delivers to an actor (`delivers {x}`).
    pub delivers: BTreeMap<String, BTreeSet<D>>,
    /// Fields only their constructor writes: kept only when the use case reads them.
    pub init_only: BTreeSet<(String, D)>,
    /// For a Queue use case: the queue its stage runs from (design: System view).
    pub consumes: Option<String>,
    /// Where each box of the code is written, `rel:line` (design: Jumping to the code).
    pub code: BTreeMap<String, String>,
}

/// What a run found: the exchanges, data and annotations of the use case, before any box
/// is closed. `trace` writes it for one view, so a view never re-runs the analysis (Rule 10).
#[derive(Debug)]
pub struct Model {
    called: BTreeSet<D>,
    gaps: BTreeSet<(String, String)>,
    unknown: Vec<crate::unknown::UnknownCall>,
    hits: Vec<crate::catalog::Hit>,
    data: Arena<Datum>,
    exchanges: Vec<Exchange>,
    actors: Vec<String>,
    sink_inputs: BTreeSet<D>,
    setup_given: Option<BTreeMap<String, BTreeSet<D>>>,
    /// A schedule the setup made (Rule 6.18): its calls that lead to the add are kept.
    scheduled: bool,
    reads: BTreeMap<String, BTreeSet<D>>,
    updates: BTreeMap<(String, D), BTreeSet<D>>,
    store_updates: BTreeMap<(String, D), BTreeSet<D>>,
    delivers: BTreeMap<String, BTreeSet<D>>,
    /// Fields only their constructor writes: kept only when the use case reads them.
    init_only: BTreeSet<(String, D)>,
    /// What the run says about itself: files, syntax errors, imports, timings.
    pub diagnostics: crate::diagnostics::Diagnostics,
    /// For a Queue use case: the queue its stage runs from (design: System view).
    consumes: Option<String>,
    /// Where each box of the code is written, `rel:line` (design: Jumping to the code).
    code: BTreeMap<String, String>,
}

/// Maps a box to the box that shows it: itself when open, else its nearest closed ancestor.
pub type Fold<'f> = &'f dyn Fn(&str) -> String;

/// The box containing `b` at `level` (Rule 10.1): a file holds its functions and stores,
/// a folder its files. Actors stay themselves.
#[must_use]
pub fn container(b: &str, level: Level) -> String {
    if level == Level::Function || b.starts_with("actor:") {
        return b.to_owned();
    }
    let file = b.strip_prefix("store:").unwrap_or(b);
    let file = file.split_once('#').map_or(file, |(f, _)| f);
    match level {
        Level::File => file.to_owned(),
        _ => match file.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/"),
            None => "./".to_owned(),
        },
    }
}

/// Names a person gave data in the app, keyed `box=local`: the datum that box calls that
/// (Rule 2.11). A rename holds on every line, like the name it replaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names(pub BTreeMap<String, String>);

impl Names {
    /// Reads one use case's names: a flat TOML table of `"box=local" = "name"`.
    ///
    /// # Errors
    ///
    /// When `text` is not TOML, or `from_table` refuses an entry.
    pub fn parse(text: &str) -> Result<Self, String> {
        let t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        Self::from_table(&t)
    }

    /// Reads `"box=local" = "name"` pairs from a TOML table. A key without `=` or a name
    /// the trace cannot hold is refused.
    ///
    /// # Errors
    ///
    /// When a name is not a string, a key has no `=`, or a name is one the trace cannot hold.
    pub fn from_table(t: &toml::Table) -> Result<Self, String> {
        let mut out = BTreeMap::new();
        for (k, v) in t {
            let Some(name) = v.as_str() else {
                return Err(format!("name for {k} must be a string"));
            };
            if !k.contains('=') {
                return Err(format!("{k}: a key is box=local"));
            }
            if !valid_name(name) {
                return Err(format!("{name:?} is not a name the trace can hold"));
            }
            out.insert(k.clone(), name.to_owned());
        }
        Ok(Self(out))
    }
}

/// Whether a name can be written in the trace: letters, digits, `_`, `$` and `.`, not
/// starting with a digit or `.`, at most 64 characters.
#[must_use]
pub fn valid_name(n: &str) -> bool {
    let mut cs = n.chars();
    let Some(first) = cs.next() else { return false };
    n.chars().count() <= 64
        && (first.is_alphabetic() || first == '_' || first == '$')
        && cs.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

/// One exchange of a use case with an actor, for the system view: the actor, the catalog
/// function when there is one, and the labels given and got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touch {
    pub actor: String,
    pub function: Option<String>,
    /// The actor asked the use case (its entry), rather than being asked.
    pub from_actor: bool,
    /// What the actor's side is called: the queue a job goes to, or the queue a stage runs
    /// from.
    pub target: Option<String>,
    /// The table a Database call reads or writes, when the code names it.
    pub model: Option<String>,
    pub given: BTreeSet<String>,
    pub got: BTreeSet<String>,
}

impl Model {
    /// The model of what a frontend found: its data numbered where names repeat (Rule 2.7). No diagnostics yet.
    #[must_use]
    pub fn new(p: Parts) -> Self {
        let mut m = Self {
            called: p.called,
            gaps: p.gaps,
            unknown: p.unknown,
            hits: p.hits,
            data: p.data.into_iter().collect(),
            exchanges: p.exchanges,
            actors: p.actors,
            sink_inputs: p.sink_inputs,
            setup_given: p.setup_given,
            scheduled: p.scheduled,
            reads: p.reads,
            updates: p.updates,
            store_updates: p.store_updates,
            delivers: p.delivers,
            init_only: p.init_only,
            diagnostics: crate::diagnostics::Diagnostics::default(),
            consumes: p.consumes,
            code: p.code,
        };
        m.number();
        m
    }

    /// Calls out of the workspace that no catalog entry covers, by site (design: Teaching Flowmap).
    #[must_use]
    pub fn unknown_calls(&self) -> &[crate::unknown::UnknownCall] {
        &self.unknown
    }

    /// The catalog entries the run applied, by site (design: Teaching Flowmap).
    #[must_use]
    pub fn catalog_hits(&self) -> &[crate::catalog::Hit] {
        &self.hits
    }

    /// Whether box `id` delivers anything to an actor in the use case: setup's deliveries are dropped.
    #[must_use]
    pub fn delivers_from(&self, id: &str) -> bool {
        self.delivers.get(id).is_some_and(|ds| !ds.is_empty())
    }

    /// Where box `id` is written, `rel:line` relative to the source folder: a function
    /// where it starts, a store where its name is first written, a file at its top. A
    /// closed folder or an actor has none.
    #[must_use]
    pub fn code_of(&self, id: &str) -> Option<String> {
        if let Some(at) = self.code.get(id) {
            return Some(at.clone());
        }
        // A file shown closed: its top, if a box of the code is in it.
        let file = id.strip_prefix("store:").unwrap_or(id);
        (!file.ends_with('/') && !id.starts_with("actor:") && !file.is_empty() && file != ".")
            .then(|| {
                self.code.keys().any(|b| b.strip_prefix("store:").unwrap_or(b).split('#').next() == Some(file)).then(|| format!("{file}:1"))
            })
            .flatten()
    }

    /// The calls in the code that the line from `asker` to `answerer` stands for, with the
    /// boxes folded by `fold`, each `rel:line` once, by file and line.
    pub fn calls_between(&self, fold: Fold<'_>, asker: &str, answerer: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for x in &self.exchanges {
            if fold(&x.asker) == asker
                && fold(&x.answerer) == answerer
                && let Some(l) = &x.line
                && !out.contains(l)
            {
                out.push(l.clone());
            }
        }
        let key = |l: &String| {
            let (f, n) = l.rsplit_once(':').unwrap_or((l, "0"));
            (f.to_owned(), n.parse::<u32>().unwrap_or(0))
        };
        out.sort_by_key(key);
        out
    }

    /// Every kept exchange with an actor (design: System view).
    #[must_use]
    pub fn touches(&self) -> Vec<Touch> {
        let (_, kept) = self.lineage();
        let labels =
            |ds: &BTreeSet<D>| -> BTreeSet<String> { ds.iter().filter(|d| !self.called.contains(d)).map(|d| self.label(*d)).collect() };
        let mut out = Vec::new();
        for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
            let (actor, from_actor) = match (x.asker.strip_prefix("actor:"), x.answerer.strip_prefix("actor:")) {
                (_, Some(a)) => (a, false),
                (Some(a), None) => (a, true),
                (None, None) => continue,
            };
            let target = if from_actor && actor == "Queue" { self.consumes.clone() } else { x.target.clone() };
            out.push(Touch {
                actor: actor.to_owned(),
                function: x.function.clone(),
                from_actor,
                target,
                model: x.model.clone(),
                given: labels(&x.given),
                got: labels(&x.got),
            });
        }
        out
    }

    /// Gives data the names in `names`, the whole set for this use case: a datum renamed
    /// before and not in `names` gets its code's name back. Then numbers them again (Rule 2.7).
    pub fn rename(&mut self, names: &Names) {
        let mut changed = false;
        for d in &mut self.data {
            if let Some(code) = d.code_name.take() {
                d.name = code;
                changed = true;
            }
        }
        for (key, name) in &names.0 {
            let Some((b, local)) = key.split_once('=') else {
                continue;
            };
            if !valid_name(name) {
                continue;
            }
            for d in &mut self.data {
                if d.locals.iter().any(|(db, dl)| db == b && dl == local) {
                    if d.code_name.is_none() {
                        d.code_name = Some(d.name.clone());
                    }
                    d.name = Some(name.clone());
                    changed = true;
                }
            }
        }
        if changed {
            for d in &mut self.data {
                d.number = 0;
            }
            self.number();
        }
    }

    /// The label of the datum a `box=local` key picks out, after names are given.
    #[must_use]
    pub fn label_of(&self, key: &str) -> Option<String> {
        let (b, l) = key.split_once('=')?;
        (0..self.data.len())
            .find(|d| self.data.at(*d).part_of.is_none() && self.data.at(*d).locals.iter().any(|(db, dl)| db == b && dl == l))
            .map(|d| self.base_label(d))
    }

    /// The key a rename of the datum labelled `label` is saved under: a box and that box's
    /// name for it that no other datum shares, so the rename finds it again after the code
    /// changes, and every `box=local` it goes by, so older keys for it can be dropped.
    /// `None` when no box names it on its own.
    #[must_use]
    pub fn name_key(&self, label: &str) -> Option<(String, Vec<String>)> {
        let d = (0..self.data.len())
            .find(|d| !self.called.contains(d) && self.data.at(*d).part_of.is_none() && self.base_label(*d) == label)?;
        let shared = |b: &str, l: &str| {
            self.data
                .iter()
                .enumerate()
                // Twins share a label and every local name (Rule 2.12): they are one datum here.
                .filter(|(i, x)| *i != d && self.base_label(*i) != label && x.locals.iter().any(|(xb, xl)| xb == b && xl == l))
                .count()
        };
        let all = self.data.at(d).locals.iter().map(|(b, l)| format!("{b}={l}")).collect();
        self.data.at(d).locals.iter().find(|(b, l)| shared(b, l) == 0).map(|(b, l)| (format!("{b}={l}"), all))
    }

    /// The trace at one of the fixed levels.
    #[must_use]
    pub fn trace_at(&self, level: Level) -> Trace {
        self.trace(&|b: &str| container(b, level))
    }

    // ----- writing the trace -----

    fn plain_label(&self, d: D) -> String {
        let datum = self.data.at(d);
        datum
            .name
            .clone()
            .or_else(|| datum.literal.as_deref().map(safe_literal))
            .or_else(|| datum.hint.clone())
            .unwrap_or_else(|| "_".into())
    }

    fn base_label(&self, d: D) -> String {
        match self.data.at(d).number {
            0 | 1 => self.plain_label(d),
            n => format!("{}#{n}", self.plain_label(d)),
        }
    }

    /// Numbers data that share a name with another datum in some function box, in the
    /// order they were made: `fileHandle`, `fileHandle#2` (Rule 2.7). Numbers hold in
    /// every view, so a datum keeps its label when boxes close.
    #[expect(clippy::too_many_lines, reason = "the numbering steps share the joined sets they build")]
    fn number(&mut self) {
        fn root(parent: &mut HashMap<D, D>, d: D) -> D {
            let p = *parent.get(&d).unwrap_or(&d);
            if p == d {
                return d;
            }
            let r = root(parent, p);
            parent.insert(d, r);
            r
        }
        let (_, kept) = self.lineage();
        let mut held: BTreeMap<&str, BTreeSet<D>> = BTreeMap::new();
        for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
            for b in [&x.asker, &x.answerer] {
                held.entry(b).or_default().extend(x.given.iter().chain(&x.got));
            }
        }
        for (b, ds) in self.reads.iter().chain(&self.delivers) {
            held.entry(b).or_default().extend(ds);
        }
        for ((b, d), from) in self.updates.iter().chain(&self.store_updates) {
            held.entry(b).or_default().extend(from.iter().chain([d]));
        }
        // Creations as the trace shows them: of data that cross an exchange.
        let crossing: BTreeSet<D> = held.values().flatten().copied().collect();
        for d in crossing {
            if let Some(b) = &self.data.at(d).created_in {
                held.entry(b).or_default().extend(self.data.at(d).deps.iter().chain([&d]));
            }
        }
        // Data that meet under one name in some box are joined; each joined set is numbered
        // on its own, so numbers stay small. Only named data: literals and unbound call
        // results read as what they are.
        let mut parent: HashMap<D, D> = HashMap::new();
        // One site reached by several call paths: one label, so a box's work shows once
        // however many callers reach it (Rule 2.12). Twins that some box holds together stay
        // apart: summary and topics, both made by one provider call, both reach the stage.
        let site_key: Arena<Option<(String, Option<String>)>> =
            self.data.iter().map(|x| x.name.as_ref().and_then(|_| x.site.clone()).map(|s| (s, x.name.clone()))).collect();
        let mut by_site: BTreeMap<(String, Option<String>), Vec<D>> = BTreeMap::new();
        for d in held.values().flatten().filter(|d| !self.called.contains(d)) {
            if let Some(k) = site_key.at(*d) {
                by_site.entry(k.clone()).or_default().push(*d);
            }
        }
        // Twins that one line holds together stay apart: the same exchange, or what one
        // datum is made from.
        let mut together: HashSet<(D, D)> = HashSet::new();
        // What an exchange gets back may list alternatives: twins its answerer returns from
        // different return statements (`return a ? profile(x) : null` in twenty places) can
        // share a label there, unlike twins one statement returns together.
        let mut facts: Vec<(Vec<D>, Option<&str>)> = Vec::new();
        for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
            facts.push((x.given.iter().copied().collect(), None));
            facts.push((x.got.iter().copied().collect(), Some(x.answerer.as_str())));
        }
        for d in held.values().flatten() {
            facts.push((self.data.at(*d).deps.iter().copied().collect(), None));
        }
        // Two data some box returns only from different statements are outcomes of different
        // paths: they never hold together, so above that box they can share a label too.
        let alternatives = |a: D, b: D, _bx: &str| {
            let boxes = |d: D| -> BTreeSet<&str> { self.data.at(d).returns.iter().map(|(rb, _)| rb.as_str()).collect() };
            boxes(a).intersection(&boxes(b)).any(|bx| {
                let at = |d: D| -> Vec<u32> { self.data.at(d).returns.iter().filter(|(rb, _)| rb == bx).map(|(_, s)| *s).collect() };
                let (sa, sb) = (at(a), at(b));
                sa.iter().all(|x| !sb.contains(x))
            })
        };
        for (ds, answerer) in &facts {
            let mut in_fact: HashMap<&(String, Option<String>), Vec<D>> = HashMap::new();
            for d in ds {
                if let Some(k) = site_key.at(*d) {
                    in_fact.entry(k).or_default().push(*d);
                }
            }
            for same in in_fact.values().filter(|s| s.len() > 1) {
                for a in same {
                    for b in same {
                        if a != b && !answerer.is_some_and(|bx| alternatives(*a, *b, bx)) {
                            together.insert((*a, *b));
                        }
                    }
                }
            }
        }
        // Each twin joins the first class of its site that holds nothing it meets.
        let mut class_of: HashMap<D, (String, Option<String>, usize)> = HashMap::new();
        for (k, same) in &mut by_site {
            same.sort_unstable();
            same.dedup();
            let mut classes: Vec<Vec<D>> = Vec::new();
            for d in same.iter() {
                let free = classes.iter_mut().enumerate().find(|(_, c)| c.iter().all(|o| !together.contains(&(*d, *o))));
                let i = if let Some((i, c)) = free {
                    c.push(*d);
                    i
                } else {
                    classes.push(vec![*d]);
                    classes.len() - 1
                };
                class_of.insert(*d, (k.0.clone(), k.1.clone(), i));
            }
            for c in classes.iter().filter(|c| c.len() > 1) {
                let Some(&first) = c.first() else { continue };
                for d in c {
                    let (a, b) = (root(&mut parent, first), root(&mut parent, *d));
                    parent.insert(a.max(b), a.min(b));
                }
            }
        }
        let twin = |d: D| class_of.get(&d).cloned();
        for ds in held.values() {
            let mut by: BTreeMap<&str, Vec<D>> = BTreeMap::new();
            for d in ds.iter().filter(|d| !self.called.contains(d)) {
                if let Some(n) = &self.data.at(*d).name {
                    by.entry(n).or_default().push(*d);
                }
            }
            for same in by.values().filter(|s| s.len() > 1) {
                let Some(&first) = same.first() else { continue };
                for d in same {
                    let (a, b) = (root(&mut parent, first), root(&mut parent, *d));
                    parent.insert(a.max(b), a.min(b));
                }
            }
        }
        let mut sets: BTreeMap<D, Vec<D>> = BTreeMap::new();
        #[expect(clippy::needless_collect, reason = "root() changes parent inside the loop")]
        for d in parent.keys().copied().collect::<Vec<_>>() {
            let r = root(&mut parent, d);
            sets.entry(r).or_default().push(d);
        }
        let mut numbered = Vec::new();
        for mut same in sets.into_values() {
            same.sort_unstable();
            same.dedup();
            // An output field comes first, so it keeps the plain name (Rule 2.13).
            same.sort_by_key(|d| !self.data.at(*d).output);
            // Twins take one number: the order their first member was made. A set of
            // twins only is not numbered at all.
            let distinct: HashSet<_> = same.iter().map(|d| twin(*d).ok_or(*d)).collect();
            if distinct.len() < 2 {
                continue;
            }
            let mut numbers: HashMap<(String, Option<String>, usize), usize> = HashMap::new();
            let mut next = 0;
            for d in same {
                let n = if let Some(k) = twin(d) {
                    *numbers.entry(k).or_insert_with(|| {
                        next += 1;
                        next
                    })
                } else {
                    next += 1;
                    next
                };
                numbered.push((d, n));
            }
        }
        for (d, n) in numbered {
            self.data.at_mut(d).number = n;
        }
    }

    fn label(&self, d: D) -> String {
        let base = self.base_label(d);
        if self.data.at(d).optional { format!("{base}?") } else { base }
    }

    /// A label where the trace needs one word: whitespace becomes `_`.
    fn word(&self, d: D) -> String {
        self.base_label(d).split_whitespace().collect::<Vec<_>>().join("_")
    }

    fn set(&self, ds: &BTreeSet<D>) -> String {
        let labels: BTreeSet<String> = ds.iter().filter(|d| !self.called.contains(d)).map(|d| self.label(*d)).collect();
        if labels.is_empty() { EMPTY_SET.to_owned() } else { format!("{{{}}}", labels.into_iter().collect::<Vec<_>>().join(", ")) }
    }

    /// Dependencies of a creation, traced through data local to `cont` to box-level data
    /// (Rule 4.1). A loop element is traced to its collection unless it crosses an exchange
    /// in the use case where the creation happened (Rule 4.4).
    #[expect(
        clippy::too_many_arguments,
        reason = "one step of a recursive walk: the dependency, its owner and container, the fold, what is shown, what was seen, and the output"
    )]
    fn resolve(&self, dep: D, owner: D, cont: &str, fold: Fold<'_>, ctx: &Shown, seen: &mut BTreeSet<D>, out: &mut BTreeSet<D>) {
        if dep == owner || !seen.insert(dep) || self.called.contains(&dep) {
            return;
        }
        let datum = self.data.at(dep);
        let case = self.data.at(owner).case;
        if let Some((parent, true)) = datum.part_of
            && !ctx.by_case.get(case).is_some_and(|c| c.contains(&dep))
        {
            return self.resolve(parent, owner, cont, fold, ctx, seen, out);
        }
        if datum.literal.is_some() && datum.name.is_none() {
            return;
        }
        let local = datum.part_of.is_none() && datum.created_in.as_deref().is_some_and(|b| fold(b) == cont) && !ctx.any.contains(&dep);
        if local {
            for d in datum.deps.clone() {
                self.resolve(d, owner, cont, fold, ctx, seen, out);
            }
            return;
        }
        out.insert(dep);
    }

    /// Rule 8.4: the data on the lineage of the use cases' outputs (what actors get back,
    /// deliveries, store writes), and which exchanges carry them or lead to a box that does.
    fn lineage(&self) -> (BTreeSet<D>, Vec<bool>) {
        let mut todo: Vec<D> = Vec::new();
        for x in &self.exchanges {
            if x.asker.starts_with("actor:") {
                todo.extend(&x.got);
            }
            // What an actor is asked is an output, as a store write is: a query reaches
            // the Database whatever its answer is used for (Rule 8.4).
            if x.answerer.starts_with("actor:") {
                todo.extend(&x.given);
            }
        }
        for ds in self.delivers.values() {
            todo.extend(ds);
        }
        for (key, from) in &self.store_updates {
            if self.init_only.contains(key) {
                continue;
            }
            todo.push(key.1);
            todo.extend(from);
        }
        todo.extend(&self.sink_inputs);
        let mut made_from: HashMap<D, Vec<D>> = HashMap::new();
        for ((_, d), from) in self.updates.iter().chain(&self.store_updates) {
            made_from.entry(*d).or_default().extend(from);
        }
        let mut lin = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if !lin.insert(d) {
                continue;
            }
            let datum = self.data.at(d);
            todo.extend(&datum.deps);
            if let Some((parent, _)) = datum.part_of {
                todo.push(parent);
            }
            if let Some(from) = made_from.get(&d) {
                todo.extend(from);
            }
        }
        let keep_all = std::env::var_os("FLOWMAP_NO_SLICE").is_some();
        // An exchange is on the slice when what it gets back is.
        let carries = |x: &Exchange| keep_all || x.got.iter().any(|d| lin.contains(d) && !self.called.contains(d));
        // A handler's setup (case 0 of a site entry) is kept only for what it computes for
        // the handler, never for its own effects (Rule 6.10). A schedule's exchanges with
        // actors (the Scheduler's start, the add) and the store writes it kept (those feeding the
        // add, `keep_schedules`) are its work, not setup (Rule 6.18).
        let write = |x: &Exchange| self.scheduled && x.answerer.starts_with("store:") && !x.given.is_empty();
        let setup = |x: &Exchange| {
            self.setup_given.is_some() && x.case == 0 && !x.asker.starts_with("actor:") && !x.answerer.starts_with("actor:") && !write(x)
        };
        let mut kept: Vec<bool> = self
            .exchanges
            .iter()
            .map(|x| {
                if setup(x) {
                    return carries(x);
                }
                x.asker.starts_with("actor:")
                    || (x.answerer.starts_with("actor:") && !x.given.is_empty())
                    || (x.answerer.starts_with("store:")
                        && !x.given.is_empty()
                        && x.written.is_none_or(|d| !self.init_only.contains(&(x.answerer.clone(), d)) || lin.contains(&d)))
                    || carries(x)
            })
            .collect();
        // A call leading to a box that does kept work is kept too.
        let mut busy: HashSet<String> = self.delivers.keys().cloned().collect();
        for (d, datum) in self.data.iter().enumerate() {
            if let Some(b) = &datum.created_in
                && lin.contains(&d)
            {
                busy.insert(b.clone());
            }
        }
        for (b, _) in self.updates.keys() {
            busy.insert(b.clone());
        }
        // Boxes whose kept work reaches outside: they ask an actor or write a store, or
        // call a box that does. A call to one is kept whatever its result (Rule 8.4).
        let mut effects: HashSet<String> = HashSet::new();
        loop {
            for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
                busy.insert(x.asker.clone());
                if x.answerer.starts_with("actor:")
                    || (x.answerer.starts_with("store:") && !x.given.is_empty())
                    || effects.contains(&x.answerer)
                {
                    effects.insert(x.asker.clone());
                }
            }
            let mut changed = false;
            for (x, k) in self.exchanges.iter().zip(&mut kept) {
                // Only a call that gets nothing back is kept for its effects alone. Of a
                // schedule's setup, only a call leading to the add is.
                let open = !setup(x) || (self.scheduled && effects.contains(&x.answerer));
                if !*k && open && (x.got.is_empty() || effects.contains(&x.answerer)) && busy.contains(&x.answerer) {
                    *k = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        (lin, kept)
    }

    /// Rule 9.1: for each function box, Out ⊆ In ∪ Reads ∪ Creates ∪ Updates.
    fn balance(&self, kept: &[bool]) -> BTreeSet<(String, String)> {
        let mut ins: BTreeMap<&str, BTreeSet<D>> = BTreeMap::new();
        let mut outs: BTreeMap<&str, BTreeSet<D>> = BTreeMap::new();
        // In comes from every exchange, so slicing never makes a gap; Out only from kept ones.
        for x in &self.exchanges {
            ins.entry(&x.answerer).or_default().extend(&x.given);
            ins.entry(&x.asker).or_default().extend(&x.got);
        }
        for (b, given) in self.setup_given.iter().flatten() {
            ins.entry(b).or_default().extend(given);
        }
        for (x, _) in self.exchanges.iter().zip(kept).filter(|(_, k)| **k) {
            outs.entry(&x.asker).or_default().extend(&x.given);
            outs.entry(&x.answerer).or_default().extend(&x.got);
        }
        for (b, ds) in &self.delivers {
            outs.entry(b).or_default().extend(ds);
        }
        let mut gaps = BTreeSet::new();
        for (b, out) in &outs {
            if b.starts_with("actor:") || b.starts_with("store:") {
                continue;
            }
            let empty = BTreeSet::new();
            let inset = ins.get(b).unwrap_or(&empty);
            let reads = self.reads.get(*b).unwrap_or(&empty);
            // A member of a group the box was given came with it, at any depth (Rule 2.5).
            let mut held = BTreeSet::new();
            let mut todo: Vec<D> = inset.iter().flat_map(|g| self.data.at(*g).members.iter().copied()).collect();
            while let Some(m) = todo.pop() {
                if held.insert(m) {
                    todo.extend(&self.data.at(m).members);
                }
            }
            let covered = |d: D| {
                let mut cur = Some(d);
                while let Some(c) = cur {
                    let datum = self.data.at(c);
                    if held.contains(&c)
                        || inset.contains(&c)
                        || reads.contains(&c)
                        || datum.created_in.as_deref() == Some(*b)
                        || self.updates.contains_key(&(b.to_string(), c))
                        || (datum.literal.is_some() && datum.name.is_none())
                    {
                        return true;
                    }
                    cur = datum.part_of.map(|(p, _)| p);
                }
                false
            };
            let missing: BTreeSet<D> = out.iter().copied().filter(|d| !self.called.contains(d) && !covered(*d)).collect();
            if !missing.is_empty() {
                gaps.insert((b.to_string(), format!("unbalanced {}", self.set(&missing))));
            }
        }
        gaps
    }

    /// The trace with every box shown as `fold` maps it. A box that maps to itself is open
    /// (function level); others are closed into their container (Rule 10).
    ///
    /// # Panics
    ///
    /// If the model's data and exchanges do not refer to each other consistently, which `run`
    /// ensures, or if a line it writes is not in the trace format (an analyzer bug).
    #[expect(clippy::too_many_lines, reason = "the trace's sections share one lineage and one fold")]
    pub fn trace(&self, fold: Fold<'_>) -> Trace {
        type Merged = BTreeMap<(String, String, Option<String>, (usize, u32)), (BTreeSet<D>, BTreeSet<D>)>;
        let c = |b: &str| fold(b);
        let (lin, kept) = self.lineage();
        // An actor met inside the walk is listed only when one of its exchanges is kept.
        let met: BTreeSet<&str> =
            self.exchanges.iter().zip(&kept).filter(|(_, k)| **k).flat_map(|(x, _)| [x.asker.as_str(), x.answerer.as_str()]).collect();
        let mut lines: Vec<String> = self
            .actors
            .iter()
            .filter(|l| {
                let (name, reason) = l.strip_prefix("actor ").unwrap_or(l).split_once(" : ").unwrap_or(("", ""));
                !(reason.starts_with("answers ") || reason.starts_with("render ")) || met.contains(format!("actor:{name}").as_str())
            })
            .cloned()
            .collect();
        let mut ctx = Shown::default();
        // One call in the code reached by several callers is one line, holding what each
        // call gave and got (Rule 1.19).
        let mut merged: Merged = BTreeMap::new();
        for (x, _) in self.exchanges.iter().zip(&kept).filter(|(_, k)| **k) {
            let (asker, answerer) = (c(&x.asker), c(&x.answerer));
            if asker == answerer {
                continue;
            }
            if ctx.by_case.len() <= x.case {
                ctx.by_case.resize(x.case + 1, BTreeSet::new());
            }
            #[expect(clippy::indexing_slicing, reason = "resized above to reach x.case")]
            let in_case = &mut ctx.by_case[x.case];
            for d in x.given.iter().chain(&x.got).filter(|d| !self.called.contains(d)) {
                in_case.insert(*d);
                ctx.any.insert(*d);
            }
            let when = x.when.as_ref().map(|w| format!(" when {w}")).unwrap_or_default();
            if let Some(site) = x.site {
                let e = merged.entry((asker.clone(), answerer.clone(), x.when.clone(), site)).or_default();
                e.0.extend(&x.given);
                e.1.extend(&x.got);
                continue;
            }
            lines.push(format!("exchange {asker} -> {answerer} : {} -> {}{when}", self.set(&x.given), self.set(&x.got)));
        }
        for ((asker, answerer, when, _), (given, got)) in &merged {
            let when = when.as_ref().map(|w| format!(" when {w}")).unwrap_or_default();
            lines.push(format!("exchange {asker} -> {answerer} : {} -> {}{when}", self.set(given), self.set(got)));
        }
        for ds in self.delivers.values() {
            ctx.any.extend(ds);
        }
        // A datum whose part crosses counts as crossing for its own creation (Rule 4.2).
        for d in ctx.any.clone() {
            let mut p = self.data.at(d).part_of;
            while let Some((parent, _)) = p {
                ctx.any.insert(parent);
                p = self.data.at(parent).part_of;
            }
        }
        let mut shown: BTreeSet<D> = ctx.by_case.iter().flatten().copied().collect();
        for (d, datum) in self.data.iter().enumerate() {
            let Some(b) = &datum.created_in else { continue };
            if !ctx.any.contains(&d)
                || !lin.contains(&d)
                || datum.part_of.is_some()
                || !datum.members.is_empty()
                || datum.opaque
                || self.called.contains(&d)
                || (datum.literal.is_some() && datum.name.is_none())
            {
                continue;
            }
            let cont = c(b);
            let mut deps = datum.deps.clone();
            if cont != *b {
                // Created and updated inside one closed box: one creation (Rule 10.4).
                for ((ub, ud), from) in &self.updates {
                    if *ud == d && c(ub) == cont {
                        deps.extend(from);
                    }
                }
            }
            let mut from = BTreeSet::new();
            let mut seen = BTreeSet::new();
            for dep in &deps {
                self.resolve(*dep, d, &cont, fold, &ctx, &mut seen, &mut from);
            }
            shown.insert(d);
            shown.extend(&from);
            let one = self.set(&BTreeSet::from([d]));
            lines.push(if from.is_empty() {
                format!("annotate {cont} : creates {one}")
            } else {
                format!("annotate {cont} : creates {one} from {}", self.set(&from))
            });
        }
        let mut reads: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
        for (b, ds) in &self.reads {
            let cont = c(b);
            for d in ds {
                let inside = self.data.at(*d).store.as_deref().is_some_and(|s| c(s) == cont);
                if lin.contains(d) && !inside {
                    reads.entry(cont.clone()).or_default().insert(*d);
                }
            }
        }
        for (b, ds) in &reads {
            shown.extend(ds);
            lines.push(format!("annotate {b} : reads {}", self.set(ds)));
        }
        let mut delivers: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
        for (b, ds) in &self.delivers {
            delivers.entry(c(b)).or_default().extend(ds);
        }
        for (b, ds) in &delivers {
            shown.extend(ds);
            lines.push(format!("annotate {b} : delivers {}", self.set(ds)));
        }
        let mut updates: BTreeMap<(String, D), BTreeSet<D>> = BTreeMap::new();
        for ((b, d), from) in self.updates.iter().chain(&self.store_updates) {
            let cont = c(b);
            if !lin.contains(d) {
                continue;
            }
            let created_here = self.data.at(*d).created_in.as_deref().map(&c) == Some(cont.clone());
            if cont != *b && created_here {
                continue;
            }
            let entry = updates.entry((cont.clone(), *d)).or_default();
            if cont == *b {
                entry.extend(from);
            } else {
                let mut seen = BTreeSet::new();
                for f in from {
                    self.resolve(*f, *d, &cont, fold, &ctx, &mut seen, entry);
                }
            }
        }
        for ((b, d), from) in &updates {
            shown.insert(*d);
            shown.extend(from);
            lines.push(format!("annotate {b} : updates {} from {}", self.set(&BTreeSet::from([*d])), self.set(from)));
        }
        for d in &shown {
            let datum = self.data.at(*d);
            if let Some((parent, _)) = datum.part_of {
                lines.push(format!("part {} of {}", self.word(*d), self.word(parent)));
            }
            for m in &datum.members {
                lines.push(format!("part {} of {}", self.word(*m), self.word(*d)));
            }
            // A numbered datum says where it was made (Rule 2.7).
            let at = datum.at.as_ref().filter(|_| datum.number > 0);
            let Some(name) = &datum.name else {
                if let Some(at) = at {
                    lines.push(format!("name {} : at={at}", self.word(*d)));
                }
                continue;
            };
            // Local names are shown only for open boxes (Rule 2.7).
            let open: Vec<_> = datum.locals.iter().filter(|(b, _)| c(b) == **b).collect();
            if at.is_some() || open.iter().any(|(_, l)| l != name) {
                let mut pairs: Vec<String> = open.iter().map(|(b, l)| format!("{b}={l}")).collect();
                if let Some(at) = at {
                    pairs.push(format!("at={at}"));
                }
                pairs.sort();
                lines.push(format!("name {} : {}", self.word(*d), pairs.join(" ")));
            }
        }
        let gaps: BTreeSet<String> =
            self.gaps.iter().chain(&self.balance(&kept)).map(|(b, rest)| format!("gap {} : {rest}", c(b))).collect();
        lines.extend(gaps);
        let text = lines.join("\n");
        #[expect(clippy::expect_used, reason = "each line above is written in the trace format; a failure is an analyzer bug")]
        let trace = Trace::parse(&text).expect("analyzer wrote an invalid trace line");
        trace.canonical()
    }
}

/// Which data cross an exchange: in each use case, and in any (with the parents of parts).
#[derive(Default)]
struct Shown {
    by_case: Vec<BTreeSet<D>>,
    any: BTreeSet<D>,
}

/// A literal's source text as the trace can hold it (Rule 2.4): a `"…"` string as written,
/// unless a quote inside it would end it early; otherwise quotes become `'` and braces become
/// parentheses, so `/[",\r\n]/u` reads `/[',\r\n]/u` and the line still parses.
fn safe_literal(text: &str) -> String {
    let inner_ok = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).is_some_and(|inner| !inner.contains('"'));
    if inner_ok {
        return text.replace('\n', " ");
    }
    text.chars()
        .map(|c| match c {
            '"' => '\'',
            '{' => '(',
            '}' => ')',
            '\n' => ' ',
            c => c,
        })
        .collect()
}
