//! Function summaries (Rule 5.1): what entering a box from one call made, kept for the next
//! call like it.
//!
//! The walk enters a box once per call path. Without summaries a function reached by many
//! paths (a compiler's `typesEqual`, `some`, `ok`) is walked once per path, which grows
//! exponentially with the depth of the call graph. A call that reaches a box from the same
//! site, in the same use case, with arguments made at the same places as an earlier call,
//! makes data at the same sites, so it shows the same lines (Rule 2.12). Such a call reuses
//! the earlier walk instead of walking again.

use super::{Chain, Closure, D, Datum, Ty, Val};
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
    users: HashMap<D, BTreeSet<D>>,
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
    /// The data's idents, each with how it dispatches as the call begins ([`dispatch`]).
    Data(Vec<(Ident, u64)>),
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
pub(super) const MAX_SHAPE_DEPTH: usize = 4;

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
        memo.users.entry(*x).or_default().insert(d);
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

pub(super) fn hash_of<T: std::hash::Hash + ?Sized>(x: &T) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// Items kept once each and named by number. Summaries hold the numbers: a walk that gives
/// again what a walk below it gave keeps the same items, not copies of them.
#[derive(Clone)]
pub(super) struct Table<T> {
    items: Arena<T>,
    /// Each item's number by its hash, or by the next free one after it when hashes collide.
    ids: HashMap<u64, u32>,
}

impl<T: std::hash::Hash + Eq + Clone> Table<T> {
    pub(super) fn new() -> Self {
        Self { items: Arena::new(), ids: HashMap::new() }
    }

    /// The number of `item`, kept now if it was not yet.
    pub(super) fn id(&mut self, item: &T) -> u32 {
        let mut h = hash_of(item);
        loop {
            match self.ids.get(&h) {
                Some(id) if self.get(*id) == item => return *id,
                Some(_) => h = h.wrapping_add(1),
                None => break,
            }
        }
        #[expect(clippy::cast_possible_truncation, reason = "a run keeps far fewer than 2^32 effects")]
        let id = self.items.len() as u32;
        self.items.push(item.clone());
        self.ids.insert(h, id);
        id
    }

    /// The item a number this table gave out names.
    pub(super) fn get(&self, id: u32) -> &T {
        self.items.at(id as usize)
    }
}

/// A box id as [`Summary::entered`] keeps it.
pub(super) fn box_hash(box_id: &str) -> u64 {
    hash_of(box_id)
}

/// `hs` sorted, without repeats.
pub(super) fn sorted(hs: &[u64]) -> Box<[u64]> {
    let mut v = hs.to_vec();
    v.sort_unstable();
    v.dedup();
    v.into_boxed_slice()
}

/// Each datum in `reads` with what was noted of it when first read.
pub(super) fn first_seen<T: Clone>(reads: &[(D, T)]) -> Box<[(D, T)]> {
    let mut seen = std::collections::HashSet::new();
    reads.iter().filter(|(d, _)| seen.insert(*d)).cloned().collect()
}

/// What decides how calls on a datum dispatch: its learned type (catalog lookups, sinks), its
/// class (methods) and whether it is a 2D context (drawing). Data made alike but learned apart
/// are walked apart.
pub(super) fn dispatch(d: &Datum) -> u64 {
    hash_of(&(&d.ty, &d.class, d.context))
}

/// [`dispatch`] of a datum nothing was learned of: a part not made yet.
pub(super) fn unlearned() -> u64 {
    dispatch(&Datum::default())
}

/// The shape of `v`; `None` when a call given it cannot reuse a summary: a promise's
/// `resolve` belongs to one call path.
pub(super) fn shape(data: &Arena<Datum>, closures: &Closures<'_>, v: &Val, depth: usize, memo: &mut Memo) -> Option<Shape> {
    Some(match v {
        Val::Data(ds) => {
            // In the data's order: which of them dispatches first decides a method (Rule 1.7).
            Shape::Data(ds.iter().map(|d| (ident(data, *d, memo), dispatch(data.at(*d)))).collect())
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

/// What makes two calls of a box alike: the box and the function in it, the call, the use
/// case, the shapes of the arguments and of the function's environment, which of their data
/// are one datum, and the names the arguments were read by (design: System view).
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) box_id: String,
    /// The function's file and where its definition starts: the closures of one box share
    /// its id.
    pub(super) def: (usize, u32),
    /// The call, and the calls on the way to it, innermost last: at most [`CONTEXT`].
    pub(super) sites: Vec<(usize, u32)>,
    pub(super) case: usize,
    pub(super) args: Vec<Shape>,
    pub(super) env: Vec<(String, Shape)>,
    pub(super) paths: Option<Vec<Option<String>>>,
    pub(super) field_paths: Vec<Option<Vec<(String, String)>>>,
    /// [`aliases`] of the arguments and the environment.
    pub(super) aliases: Vec<u32>,
}

/// Which of `vals`' data are one datum, the values functions among them close over too, and
/// in what order they were made: for each datum, in order, its rank among them by number.
/// `f(a, a)` is `[0, 0]` and `f(b, c)` is `[0, 1]`, so a walk of one is not reused for the
/// other: its data would pair with two data at once. `f(c, b)` is `[1, 0]`: a union the walk
/// forms of them lists b first, and the first datum with a class picks a method (Rule 1.15).
pub(super) fn aliases(data: &[D]) -> Vec<u32> {
    let mut sorted = data.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    // Every datum is in `sorted`: either result is its rank.
    #[expect(clippy::cast_possible_truncation, reason = "a call is given far fewer than 2^32 data")]
    data.iter().map(|d| sorted.binary_search(d).unwrap_or_else(|at| at) as u32).collect()
}

/// The data of `vals`, in order, each followed by the data it is a part of, those of the
/// functions among them too: what [`aliases`] and [`idents`] are worked out from. A walk given
/// a part changes its whole (Rule 5.2), so the wholes pair too.
pub(super) fn data_of<'v>(data: &Arena<Datum>, closures: &Closures<'_>, vals: impl Iterator<Item = &'v Val>) -> Vec<D> {
    fn collect(data: &Arena<Datum>, closures: &Closures<'_>, v: &Val, depth: usize, out: &mut Vec<D>) {
        match v {
            Val::Data(ds) => {
                for d in ds {
                    out.push(*d);
                    let mut x = *d;
                    while let Some((p, _)) = data.at(x).part_of {
                        out.push(p);
                        x = p;
                    }
                }
            }
            Val::Group(items, ..) => items.iter().for_each(|(_, v)| collect(data, closures, v, depth, out)),
            Val::Closure(c) if depth < MAX_SHAPE_DEPTH => {
                let env = &closures.at(*c).env;
                let mut names: Vec<&String> = env.keys().collect();
                names.sort();
                for v in names.into_iter().filter_map(|n| env.get(n)) {
                    collect(data, closures, v, depth + 1, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for v in vals {
        collect(data, closures, v, 0, &mut out);
    }
    out
}

/// The idents of `ds` as they are now, by datum: a call's data as it began, which [`pair`]
/// goes by. Its data may be changed later, and their idents with them.
pub(super) fn idents(data: &Arena<Datum>, ds: &[D], memo: &mut Memo) -> Idents {
    let mut out: Vec<(D, Ident)> = ds.iter().map(|d| (*d, ident(data, *d, memo))).collect();
    out.sort_unstable_by_key(|(d, _)| *d);
    out.dedup_by_key(|(d, _)| *d);
    out.into()
}

/// Idents of a call's data as it began, sorted by datum.
pub(super) type Idents = Box<[(D, Ident)]>;

/// The idents of the earlier call's data and of the later call's, as each began.
#[derive(Clone, Copy)]
pub(super) struct Began<'i> {
    pub(super) old: &'i [(D, Ident)],
    pub(super) new: &'i [(D, Ident)],
}

fn ident_in(ids: &[(D, Ident)], d: D) -> Option<Ident> {
    ids.binary_search_by_key(&d, |(x, _)| *x).ok().and_then(|i| ids.get(i)).map(|(_, id)| *id)
}

/// Whether `v` holds a function deeper than [`pair`] and a reuse's remap look: a walk that
/// returns one is not kept, since that function would close over the first call's data.
/// `env` gives a function's environment by its index.
pub(super) fn too_deep<'e>(env: &impl Fn(usize) -> &'e HashMap<String, Val>, v: &Val, depth: usize) -> bool {
    match v {
        Val::Group(items, ..) => items.iter().any(|(_, v)| too_deep(env, v, depth)),
        Val::Closure(_) if depth >= MAX_SHAPE_DEPTH => true,
        Val::Closure(c) => env(*c).values().any(|v| too_deep(env, v, depth + 1)),
        _ => false,
    }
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

/// Spans of data, `start..end`, kept merged: the data some walks made.
#[derive(Clone, Default)]
pub(super) struct Spans(BTreeMap<D, D>);

impl Spans {
    /// Adds `start..end`, merged with the spans it touches.
    pub(super) fn insert(&mut self, (mut start, mut end): (D, D)) {
        if start >= end {
            return;
        }
        if let Some((&s, &e)) = self.0.range(..=start).next_back()
            && e >= start
        {
            start = s;
            end = end.max(e);
        }
        let touched: Vec<(D, D)> = self.0.range(start..=end).map(|(s, e)| (*s, *e)).collect();
        for (s, e) in touched {
            self.0.remove(&s);
            end = end.max(e);
        }
        self.0.insert(start, end);
    }

    pub(super) fn contains(&self, d: D) -> bool {
        self.0.range(..=d).next_back().is_some_and(|(_, e)| d < *e)
    }

    /// Adds every span of `other`, keeping the larger set and adding the smaller one to it.
    pub(super) fn absorb(&mut self, mut other: Self) {
        if other.0.len() > self.0.len() {
            std::mem::swap(self, &mut other);
        }
        for (s, e) in other.0 {
            self.insert((s, e));
        }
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
    /// The data reused walks below it made (`born` of each), which a reuse of this walk gives
    /// again too: they are made below the call (Rule 5.6).
    pub(super) made_below: Spans,
    /// Boxes running above it whose recursion cut-offs the walk met (Rule 1.12): a call
    /// reuses it only while they run too.
    pub(super) needs: BTreeSet<String>,
    /// The boxes the walk entered, itself included, sorted ([`box_hash`]): a call reuses it only
    /// while none of them runs.
    pub(super) entered: Box<[u64]>,
    /// The stores the walk read, each with how it dispatched and the key of the queue it held
    /// when first read (`Run::store_state`): a call reuses it only while they are so.
    pub(super) reads: Box<[(D, u64)]>,
    /// What the walk recorded on the run about data it was given, and the lines below it that
    /// carry them, one per line (`Effect::Line`), by their numbers in `Run::effects`: a later
    /// call gets them for its own data.
    pub(super) effects: Box<[u32]>,
    pub(super) exchanges: Box<[u32]>,
    /// The idents of its arguments' data as the call began.
    pub(super) idents: Idents,
    /// The stores sinks below it named a queue by, each with the queue it named first: a call
    /// reuses it only while they name those.
    pub(super) queues: Box<[(D, Option<String>)]>,
    /// The parts of data it was given that the walk reached: a call reuses it only while each
    /// dispatches as the walk found it.
    pub(super) parts_read: Box<[(D, Found)]>,
    /// How the parts a reuse may make again dispatched once the walk was done, for those that
    /// dispatch otherwise than a new part: a remade part dispatches so.
    pub(super) parts: HashMap<D, Dispatch>,
    /// Data the walk made from data it was given, and what of those each was made from
    /// (`Effect::Inputs`, by number): a later call's data are added, so the one datum both
    /// calls share is made from both.
    pub(super) inputs: Box<[u32]>,
    /// How deep below the call the walk went: a call reuses it only where a walk would not
    /// meet a limit there.
    pub(super) reach: Reach,
    /// What it made that its result carries, each with how it dispatched once the walk was
    /// done (`Run::made_state`): a call reuses it only while each still does.
    pub(super) made: Box<[(D, u64)]>,
    /// Whether constants pruned a branch below the call, outside the entry (`Run::decided`): a
    /// reuse decides the boxes running above it then (Rule 6.16).
    pub(super) decides: bool,
}

/// How many calls, and how many inlined functions, deeper than the call a walk checked the
/// limits at (`MAX_DEPTH`, `MAX_INLINE`): `None` when it inlined none.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    pub(super) calls: usize,
    pub(super) inlined: Option<usize>,
}

impl Reach {
    /// Whether a walk from a call with `stack` boxes running and `inline` functions inlined
    /// stays under the limits, as the walk it reached so did.
    pub(super) const fn fits(self, stack: usize, inline: usize, max_depth: usize, max_inline: usize) -> bool {
        stack.saturating_add(self.calls) < max_depth
            && match self.inlined {
                Some(n) => inline.saturating_add(n) < max_inline,
                None => true,
            }
    }
}

/// A part of data a walk was given, as the walk first found it: how it dispatched then
/// ([`dispatch`]), and whether the walk made it (then as it was made).
#[derive(Clone, Copy)]
pub(super) struct Found {
    pub(super) state: u64,
    pub(super) made: bool,
}

/// How calls on a part dispatch: its learned type, 2D context and class ([`dispatch`]).
#[derive(Clone, Default)]
pub(super) struct Dispatch {
    pub(super) ty: Ty,
    pub(super) context: bool,
    pub(super) class: Option<(usize, String)>,
}

/// Pairs the data of an earlier call's value with the data of a later call's value of the
/// same shape, earlier datum to later datum, by their idents as each call began (`old` and
/// `new`). False when a datum finds no partner: the later call is walked.
pub(super) fn pair(
    data: &Arena<Datum>,
    closures: &Closures<'_>,
    (a, b): (&Val, &Val),
    ids: Began<'_>,
    out: &mut HashMap<D, D>,
    depth: usize,
) -> bool {
    match (a, b) {
        (Val::Data(a), Val::Data(b)) => {
            // Data made at one place pair in order: a set holds at most a few twins.
            let mut by_ident: BTreeMap<Ident, Vec<D>> = BTreeMap::new();
            for d in b {
                let Some(id) = ident_in(ids.new, *d) else { return false };
                by_ident.entry(id).or_default().push(*d);
            }
            let mut taken: BTreeMap<Ident, usize> = BTreeMap::new();
            for d in a {
                let Some(id) = ident_in(ids.old, *d) else { return false };
                let n = taken.entry(id).or_default();
                let Some(x) = by_ident.get(&id).and_then(|v| v.get(*n)) else { return false };
                if !pair_wholes(data, *d, *x, out) {
                    return false;
                }
                *n += 1;
            }
            true
        }
        (Val::Group(a, ..), Val::Group(b, ..)) => a.iter().zip(b).all(|((_, x), (_, y))| pair(data, closures, (x, y), ids, out, depth)),
        (Val::Closure(a), Val::Closure(b)) if depth < MAX_SHAPE_DEPTH => {
            pair_env(data, closures, (&closures.at(*a).env, &closures.at(*b).env), ids, out, depth + 1)
        }
        _ => true,
    }
}

/// Pairs `old` with `new`, and the data each is a part of with the other's, up to the whole:
/// an update a walk gave a part is recorded on its whole. False when one of them is paired
/// with another datum already.
fn pair_wholes(data: &Arena<Datum>, mut old: D, mut new: D, out: &mut HashMap<D, D>) -> bool {
    loop {
        match out.get(&old) {
            Some(x) if *x != new => return false,
            None if old != new => {
                out.insert(old, new);
            }
            Some(_) | None => {}
        }
        match (data.at(old).part_of, data.at(new).part_of) {
            (Some((a, _)), Some((b, _))) => (old, new) = (a, b),
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// [`pair`] for two environments of one function.
pub(super) fn pair_env(
    data: &Arena<Datum>,
    closures: &Closures<'_>,
    (a, b): (&HashMap<String, Val>, &HashMap<String, Val>),
    ids: Began<'_>,
    out: &mut HashMap<D, D>,
    depth: usize,
) -> bool {
    a.iter().all(|(k, x)| b.get(k).is_none_or(|y| pair(data, closures, (x, y), ids, out, depth)))
}

#[cfg(test)]
mod tests {
    use super::{Arena, Datum, HashMap, Key, MAX_SHAPE_DEPTH, Memo, Reach, Spans, Table, Val, aliases, hash_of, ident, too_deep};

    fn key(def: (usize, u32), aliases: Vec<u32>) -> Key {
        Key {
            box_id: "a.ts#main".into(),
            def,
            sites: vec![(0, 10)],
            case: 0,
            args: vec![],
            env: vec![],
            paths: None,
            field_paths: vec![],
            aliases,
        }
    }

    #[test]
    fn closures_of_one_box_are_told_apart_by_their_definition() {
        assert_ne!(key((0, 40), vec![]).digest(), key((0, 80), vec![]).digest());
        assert_eq!(key((0, 40), vec![]).digest(), key((0, 40), vec![]).digest());
    }

    #[test]
    fn aliases_say_which_arguments_are_one_datum() {
        assert_eq!(aliases(&[1, 1]), vec![0, 0]);
        assert_eq!(aliases(&[2, 3]), vec![0, 1]);
        let (same, apart) = (aliases(&[1, 1]), aliases(&[2, 3]));
        assert_ne!(key((0, 40), same).digest(), key((0, 40), apart).digest());
    }

    #[test]
    fn aliases_keep_the_order_of_data_across_arguments() {
        // A union formed inside the walk lists its data by number: `(a1, b1)` and `(a2, b2)` with
        // b2 made before a2 put them in other orders.
        assert_eq!(aliases(&[2, 5]), vec![0, 1]);
        assert_eq!(aliases(&[5, 2]), vec![1, 0]);
        assert_eq!(aliases(&[5, 2, 5]), vec![1, 0, 1]);
    }

    #[test]
    fn functions_deeper_than_a_remap_looks_are_too_deep() {
        // Function i closes over function i + 1; the last closes over a datum.
        let n = MAX_SHAPE_DEPTH + 1;
        let envs: Vec<HashMap<String, Val>> =
            (0..n).map(|i| HashMap::from([("x".to_owned(), if i + 1 < n { Val::Closure(i + 1) } else { Val::one(7) })])).collect();
        let env = |i: usize| &envs[i];
        assert!(too_deep(&env, &Val::Closure(0), 0));
        assert!(!too_deep(&env, &Val::Closure(1), 0));
        assert!(!too_deep(&env, &Val::one(7), 0));
    }

    #[test]
    fn spans_merge_what_they_touch_and_hold_only_their_data() {
        let mut s = Spans::default();
        s.insert((10, 20));
        s.insert((30, 40));
        s.insert((5, 5));
        assert!(s.contains(10) && s.contains(19) && !s.contains(20) && !s.contains(5) && !s.contains(25));
        s.insert((15, 32));
        assert_eq!(s.0.into_iter().collect::<Vec<_>>(), vec![(10, 40)]);
        let (mut a, mut b) = (Spans::default(), Spans::default());
        a.insert((1, 2));
        b.insert((3, 4));
        b.insert((6, 8));
        a.absorb(b);
        assert!(a.contains(1) && a.contains(3) && a.contains(7) && !a.contains(5));
    }

    #[test]
    fn an_ident_worked_out_again_is_one_user_of_its_inputs() {
        let (input, made) = (0, 1);
        let mut data = Arena::new();
        data.push(Datum::default());
        data.push(Datum { site: Some("a.ts:1".into()), deps: [input].into(), ..Datum::default() });
        let mut memo = Memo::new();
        for _ in 0..3 {
            ident(&data, made, &mut memo);
            memo.forget(made);
        }
        assert_eq!(memo.users[&input], [made].into());
    }

    #[test]
    fn a_table_keeps_each_item_once_and_finds_it_again_past_a_collision() {
        let mut t: Table<String> = Table::new();
        let (a, b) = (t.id(&"a".to_owned()), t.id(&"b".to_owned()));
        assert_ne!(a, b);
        assert_eq!(t.id(&"a".to_owned()), a);
        assert_eq!(t.get(b), "b");
        // Another item already holding the hash `c` would take: `c` goes past it, and is found there.
        let c = "c".to_owned();
        t.ids.insert(hash_of(&c), a);
        let id = t.id(&c);
        assert_ne!(id, a);
        assert_eq!(t.id(&c), id);
        assert_eq!(t.get(id), "c");
        assert_eq!(t.id(&"a".to_owned()), a);
    }

    #[test]
    fn a_walk_fits_only_where_its_depth_below_the_call_stays_under_the_limits() {
        let reach = Reach { calls: 4, inlined: Some(2) };
        assert!(reach.fits(59, 29, 64, 32));
        assert!(!reach.fits(60, 0, 64, 32), "four calls below a call with 60 running reach the limit");
        assert!(!reach.fits(0, 30, 64, 32), "two inlined below 30 reach the limit");
        let none = Reach { calls: 0, inlined: None };
        assert!(none.fits(63, 32, 64, 32), "a walk that inlined nothing does not meet the inline limit");
    }
}
