//! Function summaries (Rule 5.1): what entering a box from one call made, kept for the next
//! call like it.
//!
//! The walk enters a box once per call path. Without summaries a function reached by many
//! paths (a compiler's `typesEqual`, `some`, `ok`) is walked once per path, which grows
//! exponentially with the depth of the call graph. A call that reaches a box from the same
//! site, in the same use case, with arguments made at the same places as an earlier call,
//! makes data at the same sites, so it shows the same lines (Rule 2.12). Such a call reuses
//! the earlier walk instead of walking again.

use super::{Chain, Closure, D, Datum, Val};
use crate::arena::Arena;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A datum as a summary key sees it: how it was made, without the call path, or the datum
/// itself when its identity holds no call path (an actor's datum, a store).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Ident {
    /// A hash of where it was made and, the same way, of what it was made from.
    Made(u64),
    Fixed(D),
}

/// Idents already worked out, kept while what they were worked out from stays the same.
#[derive(Clone, Default)]
pub(super) struct Memo {
    known: HashMap<D, Ident>,
    /// For each datum, the data whose idents were worked out from it.
    users: HashMap<D, Vec<D>>,
}

impl Memo {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// `d` was made from something more, or became a part: its ident, and every ident worked
    /// out from it, are worked out again when next asked for.
    pub(super) fn forget(&mut self, d: D) {
        let mut todo = vec![d];
        while let Some(x) = todo.pop() {
            if self.known.remove(&x).is_some() {
                todo.extend(self.users.remove(&x).unwrap_or_default());
            }
        }
    }
}

/// A value as a summary key sees it: the same shape and the data made at the same places.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Shape {
    Data(Vec<Ident>),
    Group(Vec<(String, Self)>, usize, u32),
    Func(usize, String),
    Closure(usize, u32, Vec<(String, Self)>),
    StoreRef(Chain),
    Setter(Chain),
    Module(usize),
    OneOf(Vec<(usize, String)>, bool),
    Unknown,
}

/// How many calls on the way to a call a reuse needs to share with it. More keeps apart
/// data the walk cannot tell apart by value (`record["decisionMaker"]` and
/// `record["mediaOutlet"]` both read `record`); each one more multiplies the walks.
pub(super) const CONTEXT: usize = 3;

/// Closures nested this deep in an argument are not looked into: such a call is walked.
const MAX_SHAPE_DEPTH: usize = 4;

/// The datum as a summary key sees it. Two data made at one place from data made alike are
/// alike: a call given either makes the same lines. Made at one place from different data
/// (`trimmed` from `title`, and from `body`), they are not.
pub(super) fn ident(data: &Arena<Datum>, d: D, memo: &mut Memo) -> Ident {
    use std::hash::{Hash, Hasher};
    if let Some(i) = memo.known.get(&d) {
        return *i;
    }
    let datum = data.at(d);
    let Some(site) = &datum.site else {
        memo.known.insert(d, Ident::Fixed(d));
        return Ident::Fixed(d);
    };
    // A datum made from itself, through others, stops there.
    memo.known.insert(d, Ident::Fixed(d));
    let inputs: Vec<D> = datum.deps.iter().chain(&datum.members).copied().chain(datum.part_of.map(|(p, _)| p)).collect();
    for x in &inputs {
        memo.users.entry(*x).or_default().push(d);
    }
    let mut from: Vec<Ident> = datum.deps.iter().chain(&datum.members).map(|x| ident(data, *x, memo)).collect();
    from.sort();
    let parent = datum.part_of.map(|(p, elem)| (ident(data, p, memo), elem));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (site, &datum.literal, &from, parent).hash(&mut h);
    let i = Ident::Made(h.finish());
    memo.known.insert(d, i);
    i
}

type Closures<'a> = Arena<Closure<'a>>;

/// The shape of `v`; `None` when a call given it cannot reuse a summary: a promise's
/// `resolve` belongs to one call path.
pub(super) fn shape(data: &Arena<Datum>, closures: &Closures<'_>, v: &Val, depth: usize, memo: &mut Memo) -> Option<Shape> {
    Some(match v {
        Val::Data(ds) => {
            let mut ids: Vec<Ident> = ds.iter().map(|d| ident(data, *d, memo)).collect();
            ids.sort();
            Shape::Data(ids)
        }
        Val::Group(items, file, start) => Shape::Group(
            items.iter().map(|(k, v)| Some((k.clone(), shape(data, closures, v, depth, memo)?))).collect::<Option<_>>()?,
            *file,
            *start,
        ),
        Val::Func(file, name) => Shape::Func(*file, name.clone()),
        Val::Closure(idx) => {
            if depth >= MAX_SHAPE_DEPTH {
                return None;
            }
            let c = closures.at(*idx);
            Shape::Closure(c.file, c.def.span_start(), env_shape(data, closures, &c.env, depth + 1, memo)?)
        }
        Val::StoreRef(c) => Shape::StoreRef(c.clone()),
        Val::Setter(c) => Shape::Setter(c.clone()),
        Val::Resolver(_) => return None,
        Val::Module(m) => Shape::Module(*m),
        Val::OneOf(fs, more) => Shape::OneOf(fs.clone(), *more),
        Val::Unknown => Shape::Unknown,
    })
}

/// The shape of a function's environment, in name order.
pub(super) fn env_shape(
    data: &Arena<Datum>,
    closures: &Closures<'_>,
    env: &HashMap<String, Val>,
    depth: usize,
    memo: &mut Memo,
) -> Option<Vec<(String, Shape)>> {
    let mut out: Vec<(String, Shape)> =
        env.iter().map(|(k, v)| Some((k.clone(), shape(data, closures, v, depth, memo)?))).collect::<Option<_>>()?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Some(out)
}

/// What makes two calls of a box alike: the box, the call, the use case, the shapes of the
/// arguments and of the function's environment, and the names the arguments were read by
/// (design: System view).
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) box_id: String,
    /// The call, and the calls on the way to it, innermost last: at most [`CONTEXT`].
    pub(super) sites: Vec<(usize, u32)>,
    pub(super) case: usize,
    pub(super) args: Vec<Shape>,
    pub(super) env: Vec<(String, Shape)>,
    pub(super) paths: Option<Vec<Option<String>>>,
    pub(super) field_paths: Vec<Option<Vec<(String, String)>>>,
}

/// A key as it is kept: two hashes of it, salted apart. Keys hold the shapes of every argument,
/// some of them thousands of data long, and a run keeps hundreds of thousands of summaries.
pub(super) type Digest = (u64, u64);

impl Key {
    pub(super) fn digest(&self) -> Digest {
        use std::hash::{Hash, Hasher};
        let salted = |salt: u8| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (salt, self).hash(&mut h);
            h.finish()
        };
        (salted(1), salted(2))
    }
}

/// What one walk of a box gave its caller.
#[derive(Clone)]
pub(super) struct Summary {
    /// The arguments it was walked with, to map onto a later call's.
    pub(super) args: Vec<Val>,
    pub(super) env: HashMap<String, Val>,
    pub(super) result: Val,
    pub(super) updated: BTreeMap<D, BTreeSet<D>>,
    pub(super) delivered: BTreeSet<D>,
    /// The data the walk made: `born.0..born.1`.
    pub(super) born: (D, D),
    /// Boxes running above it whose recursion cut-offs the walk met (Rule 1.12): a call
    /// reuses it only while they run too.
    pub(super) needs: BTreeSet<String>,
}

/// Pairs the data of an earlier call's value with the data of a later call's value of the
/// same shape: earlier datum to later datum.
pub(super) fn pair(
    data: &Arena<Datum>,
    closures: &Closures<'_>,
    old: &Val,
    new: &Val,
    out: &mut HashMap<D, D>,
    depth: usize,
    memo: &mut Memo,
) {
    match (old, new) {
        (Val::Data(a), Val::Data(b)) => {
            // Data made at one place pair in order: a set holds at most a few twins.
            let mut by_ident: BTreeMap<Ident, Vec<D>> = BTreeMap::new();
            for d in b {
                by_ident.entry(ident(data, *d, memo)).or_default().push(*d);
            }
            let mut taken: BTreeMap<Ident, usize> = BTreeMap::new();
            for d in a {
                let id = ident(data, *d, memo);
                let n = taken.entry(id).or_default();
                if let Some(x) = by_ident.get(&id).and_then(|v| v.get(*n)) {
                    if x != d {
                        out.insert(*d, *x);
                    }
                    *n += 1;
                }
            }
        }
        (Val::Group(a, ..), Val::Group(b, ..)) => {
            for ((_, x), (_, y)) in a.iter().zip(b) {
                pair(data, closures, x, y, out, depth, memo);
            }
        }
        (Val::Closure(a), Val::Closure(b)) if depth < MAX_SHAPE_DEPTH => {
            pair_env(data, closures, &closures.at(*a).env, &closures.at(*b).env, out, depth + 1, memo);
        }
        _ => {}
    }
}

/// [`pair`] for two environments of one function.
pub(super) fn pair_env(
    data: &Arena<Datum>,
    closures: &Closures<'_>,
    old: &HashMap<String, Val>,
    new: &HashMap<String, Val>,
    out: &mut HashMap<D, D>,
    depth: usize,
    memo: &mut Memo,
) {
    for (k, x) in old {
        if let Some(y) = new.get(k) {
            pair(data, closures, x, y, out, depth, memo);
        }
    }
}
