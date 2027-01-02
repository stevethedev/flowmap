//! Finding the method a call reaches, by what the code says statically: a constant's class methods
//! (`Store.save`), `self`'s methods for a call with no receiver, and an object's methods when the walk knows its
//! class (`Mailer.new(…).deliver`). A method is looked up through the owner's ancestors as Ruby does: modules
//! it prepends, itself, modules it includes (the last first), then its superclass's; a class's own methods
//! through the modules it extends and its superclass's own. Only what the facts say is followed: a superclass or
//! module the code does not define ends the chain, and `method_missing` is not followed, so such calls leave the
//! code (Rule 1.6).

use std::collections::{BTreeMap, BTreeSet};

use crate::facts::{AssocFact, CallbackFact, FileFacts, HOOKS, Link, MethodFact, Named, is_rubys_global};

/// A method a call reaches: its box id, its file and its facts, and what `self` is in it: the class the call
/// was looked up on (`on`, an inherited method runs on the subclass's objects) and whether `self` is that class
/// itself (`own`), not one of its objects.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Callee<'c> {
    pub(crate) file: &'c str,
    pub(crate) fact: &'c MethodFact,
    pub(crate) on: Option<&'c str>,
    pub(crate) own: bool,
}

impl<'c> Callee<'c> {
    /// A method run on its own owner, as an entry's is.
    pub(crate) fn defined(file: &'c str, fact: &'c MethodFact) -> Self {
        Self { file, fact, on: fact.owner.as_deref(), own: fact.singleton }
    }
}

impl Callee<'_> {
    pub(crate) fn id(&self) -> String {
        format!("{}#{}", self.file, self.fact.local_id())
    }
}

/// A callback on a chain: the file that declares it, the callback, the method it runs (`None` for its block or
/// lambda), and the `skip_`s of it with `if:` or `unless:`, which skip it only when their conditions say so.
#[derive(Clone, Debug)]
pub(crate) struct Hooked<'c> {
    pub(crate) file: &'c str,
    pub(crate) fact: &'c CallbackFact,
    pub(crate) method: Option<&'c Named>,
    pub(crate) skips: Vec<Self>,
}

/// Where something is written, for ordering a class body's callbacks and mixins: its file's place in path order, then
/// its byte offset.
type Place = (usize, u32);

/// What a class body writes that puts callbacks on its chain: a callback, with its file, or a module it mixes in.
enum Written<'c> {
    Callback(&'c str, &'c CallbackFact),
    Mixin(&'c str),
}

/// What a call's name finds.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Found<'c> {
    /// One method, in one file.
    One(Callee<'c>),
    /// Definitions in several files: which one runs depends on load order, which nothing here knows.
    Several(usize),
    None,
}

/// The classes `new` makes a field's objects of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made<'c> {
    One(&'c str),
    /// Only classes the code doesn't define (`Set.new`, `[]`): their objects' methods are never the code's.
    Outside,
    /// Two or more, the code's among them: which one a read gets depends on what ran last.
    Several,
}

/// Every method and class of the code, for lookups.
#[derive(Debug, Default)]
pub(crate) struct Index<'c> {
    /// By owner (`None` at the top level), whether it is the owner's own, and name; each file's last
    /// definition, as Ruby keeps the last.
    methods: BTreeMap<(Option<&'c str>, bool, &'c str), BTreeMap<&'c str, &'c MethodFact>>,
    /// Every class and module some file opens, with the first such file (in path order): its home, where its
    /// fields' stores are.
    owners: BTreeMap<&'c str, &'c str>,
    /// The classes `new` makes each field's objects of, across all its writes (Rule 1.16): by owner, whether the
    /// field is the owner's own, and name.
    fields: BTreeMap<(&'c str, bool, &'c str), Made<'c>>,
    /// The fields some write gives a value of no class the facts can tell (a parameter): they may hold the code's
    /// objects, whatever `fields` says.
    unknown: BTreeSet<(&'c str, bool, &'c str)>,
    /// The fields `attr_*` make methods for: by owner, whether they are its own (`class << self`), and name
    /// without the `@`; whether they are read and written.
    attrs: BTreeMap<(&'c str, bool, &'c str), Access>,
    /// The Active Record associations a class declares, by owner and name: the last of a name, as Rails keeps it.
    associations: BTreeMap<(&'c str, &'c str), &'c AssocFact>,
    /// The names of instance methods, `attr_*` ones included (`items`, `items=`), for telling a call on a value
    /// of no known class that it may reach the code.
    instance_names: BTreeSet<String>,
    /// Each class's superclass and the modules each class or module mixes in, where the code defines them.
    links: BTreeMap<&'c str, Links<'c>>,
    /// The same, where the code does not define them (`ActiveRecord::Base`, `Sidekiq::Job`), as written.
    outside: BTreeMap<&'c str, Links<'c>>,
    /// The constants the code gives a value, by their full names (`App::LIMIT = 5`).
    values: BTreeSet<&'c str>,
    /// Each of the code's global variables, with its home: the first file (in path order) that writes it, else the
    /// first that reads it. Its store is there. An alias's reads and writes are its global's.
    globals: BTreeMap<&'c str, &'c str>,
    /// The Rails callbacks each class or module declares, in the order written, with their files and places.
    callbacks: BTreeMap<&'c str, Vec<(Place, &'c str, &'c CallbackFact)>>,
    /// `alias $new $old`: the global each new name is, by its new name. A name aliased again is the last alias's (in
    /// path order, then the order written), as Ruby points it there from then on.
    global_aliases: BTreeMap<&'c str, &'c str>,
}

/// A class's or module's links to the code's other classes and modules, each list in the order it is written.
#[derive(Debug, Default)]
struct Links<'c> {
    superclass: Option<&'c str>,
    includes: Vec<&'c str>,
    prepends: Vec<&'c str>,
    extends: Vec<&'c str>,
    /// The modules it includes or prepends, with where each is written: their callbacks join its chain there.
    mixed: Vec<(Place, &'c str)>,
}

/// What `attr_*` methods there are for a field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Access {
    reads: bool,
    writes: bool,
}

/// A call an `attr_*` method answers: the field, as written with its `@`, and whether the call writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttrCall {
    pub(crate) field: String,
    pub(crate) writes: bool,
}

/// A call an association answers: its model, when the code defines the class it names, and whether it is a relation
/// of the model's records (`has_many`) or one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Association<'c> {
    pub(crate) model: Option<&'c str>,
    pub(crate) many: bool,
}

impl<'c> Index<'c> {
    pub(crate) fn new(facts: &'c BTreeMap<String, FileFacts>) -> Self {
        let mut index = Self::default();
        for (rank, (file, f)) in facts.iter().enumerate() {
            for owner in &f.owners {
                index.owners.entry(owner.as_str()).or_insert(file.as_str());
            }
            index.values.extend(f.values.iter().map(String::as_str));
            for m in &f.methods {
                let key = (m.owner.as_deref(), m.singleton, m.name.as_str());
                index.methods.entry(key).or_default().insert(file.as_str(), m);
                if !m.singleton && m.owner.is_some() {
                    index.instance_names.insert(m.name.clone());
                }
            }
            for c in &f.callbacks {
                index.callbacks.entry(c.owner.as_str()).or_default().push(((rank, c.at), file.as_str(), c));
            }
            for a in &f.associations {
                index.associations.insert((a.owner.as_str(), a.name.as_str()), a);
                index.instance_names.insert(a.name.clone());
            }
            for a in &f.attrs {
                let access = index.attrs.entry((a.owner.as_str(), a.singleton, a.name.as_str())).or_default();
                access.reads |= a.reads;
                access.writes |= a.writes;
                if !a.singleton {
                    index.instance_names.extend(a.reads.then(|| a.name.clone()));
                    index.instance_names.extend(a.writes.then(|| format!("{}=", a.name)));
                }
            }
        }
        for (new, old) in facts.values().flat_map(|f| &f.global_aliases) {
            index.global_aliases.insert(new.as_str(), old.as_str());
        }
        for writes in [true, false] {
            for (file, f) in facts {
                for (name, _) in f.globals.iter().filter(|(_, w)| **w == writes) {
                    let global = aliased(&index.global_aliases, name);
                    if !is_rubys_global(global) {
                        index.globals.entry(global).or_insert(file.as_str());
                    }
                }
            }
        }
        // Classes are looked up once every file's owners are known.
        for (rank, l) in facts.values().enumerate().flat_map(|(rank, f)| f.links.iter().map(move |l| (rank, l))) {
            let Some((&owner, _)) = index.owners.get_key_value(l.owner.as_str()) else { continue };
            let (target, links) = match index.constant(l.nesting.as_deref(), &l.written) {
                Some(target) => (target, index.links.entry(owner).or_default()),
                None => (l.written.strip_prefix("::").unwrap_or(&l.written), index.outside.entry(owner).or_default()),
            };
            match l.kind {
                // A class has one superclass; Ruby refuses a second, so the first written is it.
                Link::Superclass => {
                    links.superclass.get_or_insert(target);
                }
                Link::Include => {
                    links.includes.push(target);
                    links.mixed.push(((rank, l.at), target));
                }
                Link::Prepend => {
                    links.prepends.push(target);
                    links.mixed.push(((rank, l.at), target));
                }
                Link::Extend => links.extends.push(target),
            }
        }
        for w in facts.values().flat_map(|f| &f.fields) {
            let key = (w.owner.as_str(), w.own, aliased(&index.global_aliases, &w.name));
            let Some(class) = &w.class else {
                index.unknown.insert(key);
                continue;
            };
            let made = index.constant(w.scope.as_deref(), class).map_or(Made::Outside, Made::One);
            index
                .fields
                .entry(key)
                .and_modify(|held| {
                    if *held != made {
                        *held = Made::Several;
                    }
                })
                .or_insert(made);
        }
        index
    }

    /// Where `owner`'s methods are looked up, in order: for its instances (`own` false) the modules it prepends,
    /// itself, the modules it includes (the last first), then its superclass's; for itself, its own methods, the
    /// modules it extends (theirs are instance methods, so `false`), then its superclass's own. A module already
    /// in the superclass's chain is not mixed in again, as Ruby skips it, nor is one met twice.
    pub(crate) fn ancestors<'s>(&'s self, owner: &'s str, own: bool) -> Vec<(&'s str, bool)> {
        self.chain(owner, own, &mut BTreeSet::new())
    }

    /// `ancestors`, with the classes whose chains are being made, so a class that is its own superclass in the
    /// facts stops.
    fn chain<'s>(&'s self, class: &'s str, own: bool, classes: &mut BTreeSet<&'s str>) -> Vec<(&'s str, bool)> {
        if !classes.insert(class) {
            return Vec::new();
        }
        let links = self.links.get(class);
        let above = links.and_then(|l| l.superclass).map(|s| self.chain(s, own, classes)).unwrap_or_default();
        let mut seen: BTreeSet<&str> = above.iter().filter(|(_, s)| !s).map(|(m, _)| *m).collect();
        let mut chain = Vec::new();
        if own {
            chain.push((class, true));
            for m in links.iter().flat_map(|l| l.extends.iter().rev()) {
                self.mixin(m, &mut chain, &mut seen);
            }
        } else {
            for m in links.iter().flat_map(|l| l.prepends.iter().rev()) {
                self.mixin(m, &mut chain, &mut seen);
            }
            chain.push((class, false));
            for m in links.iter().flat_map(|l| l.includes.iter().rev()) {
                self.mixin(m, &mut chain, &mut seen);
            }
        }
        chain.extend(above);
        chain
    }

    /// The callbacks Rails runs on `class`'s objects, in the order it chains them: the superclass's, then the class
    /// body's in the order written, a module's (a concern's `included` block) where it is included or prepended. A
    /// module already on the chain is not added again, as Ruby mixes it in once.
    fn callback_chain(&self, class: &str) -> Vec<(&'c str, &'c CallbackFact)> {
        let mut chain = Vec::new();
        self.chain_callbacks(class, &mut chain, &mut BTreeSet::new());
        chain
    }

    /// `callback_chain`, adding to `chain`; `seen` holds the classes and modules already on it, so a module the
    /// superclass mixed in is not chained again, and a class that is its own superclass stops.
    fn chain_callbacks(&self, class: &str, chain: &mut Vec<(&'c str, &'c CallbackFact)>, seen: &mut BTreeSet<&'c str>) {
        let Some((&class, _)) = self.owners.get_key_value(class) else { return };
        if !seen.insert(class) {
            return;
        }
        let links = self.links.get(class);
        if let Some(above) = links.and_then(|l| l.superclass) {
            self.chain_callbacks(above, chain, seen);
        }
        // What the body writes, in order: its callbacks and the modules it mixes in. A sort keeps `include A, B`'s
        // facts in their order, `B` first, as Ruby includes it first.
        let mut body: Vec<(Place, Written<'c>)> = Vec::new();
        body.extend(self.callbacks.get(class).into_iter().flatten().map(|&(at, file, fact)| (at, Written::Callback(file, fact))));
        body.extend(links.into_iter().flat_map(|l| &l.mixed).map(|&(at, module)| (at, Written::Mixin(module))));
        body.sort_by_key(|(at, _)| *at);
        for (_, written) in body {
            match written {
                Written::Callback(file, fact) => chain.push((file, fact)),
                Written::Mixin(module) => self.chain_callbacks(module, chain, seen),
            }
        }
    }

    /// The filters a controller `class` runs around its `action`: those before it (`before_action`, `around_action`)
    /// and those after it, in order. A `prepend_` one goes before all others so far, and a `skip_` one takes the earlier ones of its
    /// methods off, both for the actions their `only:` and `except:` name; a `skip_` with `if:` or `unless:` leaves them
    /// on, as filters that may not run.
    pub(crate) fn filters(&self, class: &str, action: &str) -> (Vec<Hooked<'c>>, Vec<Hooked<'c>>) {
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for (file, fact) in self.callback_chain(class) {
            let applies = (fact.only.is_empty() || fact.only.iter().any(|a| a == action)) && !fact.except.iter().any(|a| a == action);
            let list = match fact.hook.as_str() {
                "before_action" | "around_action" => &mut before,
                "after_action" => &mut after,
                _ => continue,
            };
            if !applies {
                continue;
            }
            if fact.skip {
                let skipped =
                    |h: &Hooked<'c>| h.fact.hook == fact.hook && h.method.is_some_and(|m| fact.methods.iter().any(|s| s.name == m.name));
                if fact.conditional() {
                    let skip = Hooked { file, fact, method: None, skips: Vec::new() };
                    list.iter_mut().filter(|h| skipped(h)).for_each(|h| h.skips.push(skip.clone()));
                } else {
                    list.retain(|h| !skipped(h));
                }
                continue;
            }
            let hooked = Self::hooked(file, fact);
            if fact.prepend {
                list.splice(0..0, hooked);
            } else {
                list.extend(hooked);
            }
        }
        (before, after)
    }

    /// A callback's methods, or its block or lambda.
    fn hooked(file: &'c str, fact: &'c CallbackFact) -> Vec<Hooked<'c>> {
        if fact.body.is_some() {
            vec![Hooked { file, fact, method: None, skips: Vec::new() }]
        } else {
            fact.methods.iter().map(|m| Hooked { file, fact, method: Some(m), skips: Vec::new() }).collect()
        }
    }

    /// The callbacks a model `class` runs on a call that may do any of `events` (`create`, `update`, `destroy`,
    /// `validate`), in the order Rails runs them on one: validations, saves, then commits. A callback's `on:` narrows
    /// its events. A block or lambda is among them, though the walk does not run it.
    pub(crate) fn model_hooks(&self, class: &str, events: &[&str]) -> Vec<Hooked<'c>> {
        let mut out: Vec<(usize, Hooked<'c>)> = Vec::new();
        for (file, fact) in self.callback_chain(class) {
            let Some(order) = HOOKS.iter().position(|(h, _)| *h == fact.hook) else { continue };
            let Some((_, runs_on)) = HOOKS.get(order) else { continue };
            let runs = |e: &&str| runs_on.contains(e) && (fact.on.is_empty() || fact.on.iter().any(|o| o == e));
            if fact.skip || !events.iter().any(runs) {
                continue;
            }
            out.extend(Self::hooked(file, fact).into_iter().map(|h| (order, h)));
        }
        out.sort_by_key(|(order, _)| *order);
        out.into_iter().map(|(_, h)| h).collect()
    }

    /// Whether `owner` is a Rails controller: one of its ancestors the code doesn't define is `ActionController`'s
    /// (`ActionController::Base`, `ActionController::API`).
    pub(crate) fn controller(&self, owner: &str) -> bool {
        self.outside_ancestors(owner, false).iter().any(|a| a.starts_with("ActionController::"))
    }

    /// Whether `owner` is an Active Record model: one of its outside ancestors is `ActiveRecord`'s.
    pub(crate) fn record(&self, owner: &str) -> bool {
        self.outside_ancestors(owner, false).iter().any(|a| a.starts_with("ActiveRecord::"))
    }

    /// The outside classes and modules `owner`'s methods (its own when `own`) may come from, nearest first, as
    /// written: for each of its ancestors, what it extends (for its own) or prepends and includes, the last first,
    /// then its outside superclass. `class Order < ApplicationRecord` with `ApplicationRecord < ActiveRecord::Base`
    /// is `ActiveRecord::Base`'s.
    pub(crate) fn outside_ancestors(&self, owner: &str, own: bool) -> Vec<&'c str> {
        let mut out: Vec<&'c str> = Vec::new();
        for (o, s) in self.ancestors(owner, own) {
            let Some(links) = self.outside.get(o) else { continue };
            // A module an outside one includes may give the class its own methods too, by a hook Ruby runs then
            // (`include Sidekiq::Job` gives `perform_async`).
            let mixed: Vec<&'c str> = if s {
                links.extends.iter().rev().chain(links.includes.iter().rev()).copied().collect()
            } else {
                links.prepends.iter().rev().chain(links.includes.iter().rev()).copied().collect()
            };
            for x in mixed.into_iter().chain(links.superclass) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        out
    }

    /// A module mixed in: the modules it prepends, itself, the modules it includes. One already `seen` is not met
    /// again, so a module that mixes itself in stops there.
    fn mixin<'s>(&'s self, module: &'s str, chain: &mut Vec<(&'s str, bool)>, seen: &mut BTreeSet<&'s str>) {
        if !seen.insert(module) {
            return;
        }
        let links = self.links.get(module);
        for m in links.iter().flat_map(|l| l.prepends.iter().rev()) {
            self.mixin(m, chain, seen);
        }
        chain.push((module, false));
        for m in links.iter().flat_map(|l| l.includes.iter().rev()) {
            self.mixin(m, chain, seen);
        }
    }

    /// Whether some write gives the field a value of no class the facts can tell. An instance variable is the
    /// object's, so a write in any of its class's ancestors counts; a class variable is the class's it is written
    /// in.
    pub(crate) fn field_unknown(&self, owner: &str, own: bool, name: &str) -> bool {
        self.field_keys(owner, own, name).iter().any(|key| self.unknown.contains(key))
    }

    /// The classes of the objects `new` writes to a field, if any write makes one: across its class's ancestors,
    /// as `field_unknown`.
    pub(crate) fn field_class(&self, owner: &str, own: bool, name: &str) -> Option<Made<'c>> {
        let made = self.field_keys(owner, own, name).into_iter().filter_map(|key| self.fields.get(&key).copied());
        made.reduce(|a, b| if a == b { a } else { Made::Several })
    }

    /// The keys a field's facts are under: the owner's alone for a class variable (a global's owner is empty), each
    /// ancestor's for an instance variable.
    fn field_keys<'s>(&'s self, owner: &'s str, own: bool, name: &'s str) -> Vec<(&'s str, bool, &'s str)> {
        if name.starts_with('$') {
            return vec![(owner, own, self.global_name(name))];
        }
        if name.starts_with("@@") {
            return vec![(owner, own, name)];
        }
        self.ancestors(owner, own).into_iter().map(|(o, s)| (o, s, name)).collect()
    }

    /// The method `name` of `owner`: its own when `singleton`, its instances' otherwise, looked up through its
    /// ancestors. An `attr_*` method met first in the chain answers instead: none then.
    pub(crate) fn method(&self, owner: Option<&str>, singleton: bool, name: &str) -> Found<'c> {
        let Some(owner) = owner else { return self.defined(None, false, name, None, false) };
        let on = self.on(owner);
        self.ancestors(owner, singleton)
            .into_iter()
            .find_map(|(o, s)| self.answers(o, s, name).then(|| self.defined(Some(o), s, name, on, singleton)))
            .unwrap_or(Found::None)
    }

    /// The files that define `owner`'s method `name` themselves, not through its ancestors, with each file's last
    /// definition: its own when `singleton`.
    pub(crate) fn defined_in(&self, owner: &str, singleton: bool, name: &str) -> Vec<(&'c str, &'c MethodFact)> {
        self.methods.get(&(Some(owner), singleton, name)).into_iter().flatten().map(|(file, fact)| (*file, *fact)).collect()
    }

    /// The method `super` reaches from the method `name` of `defined_on` (and whether it is its owner's own),
    /// running on `owner` (its own when `singleton`): the next in `owner`'s chain after it.
    pub(crate) fn above(&self, owner: &str, singleton: bool, defined_on: (&str, bool), name: &str) -> Found<'c> {
        let chain = self.ancestors(owner, singleton);
        let Some(at) = chain.iter().position(|link| *link == defined_on) else { return Found::None };
        let on = self.on(owner);
        chain
            .iter()
            .skip(at + 1)
            .find_map(|&(o, s)| self.answers(o, s, name).then(|| self.defined(Some(o), s, name, on, singleton)))
            .unwrap_or(Found::None)
    }

    /// The class `owner` names, as the facts keep it; `None` for one no file opens.
    fn on(&self, owner: &str) -> Option<&'c str> {
        self.owners.get_key_value(owner).map(|(name, _)| *name)
    }

    /// Whether `owner` (its own when `singleton`) has a method `name` itself: a `def`, or an `attr_*` one.
    fn answers(&self, owner: &str, singleton: bool, name: &str) -> bool {
        self.methods.contains_key(&(Some(owner), singleton, name)) || self.own_attr(owner, singleton, name).is_some()
    }

    /// The association `name` of `owner`'s objects, when `owner` is an Active Record model, looked up as Rails
    /// places its readers: in a module each class includes first, so after the class's prepends, itself and its
    /// includes, and before its superclass's. A `def` or `attr_*` of that name among those wins (the walk looks for
    /// associations first); otherwise the association the class or one of its modules (a concern's `included do` or
    /// `prepended do`) declares, its model named from that class, as Rails declares it there.
    pub(crate) fn association(&self, owner: &str, name: &str) -> Option<Association<'c>> {
        self.association_after(owner, None, name)
    }

    /// The association `super` reaches from the instance method `name` of `defined_on`, on one of `owner`'s objects:
    /// as `association`, but only what follows that method in the ancestors.
    pub(crate) fn association_above(&self, owner: &str, defined_on: &str, name: &str) -> Option<Association<'c>> {
        self.association_after(owner, Some(defined_on), name)
    }

    /// `association`, looked up after `after` when it is given: a class's share before the one holding it is passed
    /// over, and in that share only what follows it answers before the association.
    fn association_after(&self, owner: &str, mut after: Option<&str>, name: &str) -> Option<Association<'c>> {
        if !self.record(owner) {
            return None;
        }
        let mut class = owner;
        let mut seen = BTreeSet::new();
        while seen.insert(class) {
            let above = self.links.get(class).and_then(|l| l.superclass);
            let chain = self.ancestors(class, false);
            let theirs = above.map_or(0, |s| self.ancestors(s, false).len());
            let own: Vec<&str> = chain.iter().take(chain.len().saturating_sub(theirs)).map(|&(o, _)| o).collect();
            let answering = match after {
                None => own.as_slice(),
                Some(method) => {
                    let Some(at) = own.iter().position(|o| *o == method) else {
                        class = above?;
                        continue;
                    };
                    after = None;
                    own.get(at + 1..).unwrap_or_default()
                }
            };
            if answering.iter().any(|o| self.answers(o, false, name)) {
                return None;
            }
            if let Some(fact) = own.iter().find_map(|o| self.associations.get(&(*o, name))) {
                let model = fact.class.as_deref().and_then(|c| self.constant(Some(class), c));
                return Some(Association { model, many: fact.many });
            }
            class = above?;
        }
        None
    }

    /// The `def`s of `name` on `owner` itself, as a call running on `on` reaches them.
    fn defined(&self, owner: Option<&str>, singleton: bool, name: &str, on: Option<&'c str>, own: bool) -> Found<'c> {
        match self.methods.get(&(owner, singleton, name)) {
            None => Found::None,
            Some(defs) if defs.len() > 1 => Found::Several(defs.len()),
            Some(defs) => defs.iter().next().map_or(Found::None, |(file, fact)| {
                // A class no file opens has only methods written on it, so their owner names it.
                let on = on.or(fact.owner.as_deref());
                Found::One(Callee { file, fact, on, own })
            }),
        }
    }

    /// The global variable `name` is, through aliases (`alias $new $old` makes `$new` `$old`), with the file its store
    /// is in; none for one of Ruby's own, or an alias of one.
    pub(crate) fn global(&self, name: &str) -> Option<(&'c str, &'c str)> {
        self.globals.get_key_value(self.global_name(name)).map(|(global, home)| (*global, *home))
    }

    /// The name a global goes by through aliases (`aliased`).
    pub(crate) fn global_name<'s>(&'s self, name: &'s str) -> &'s str {
        aliased(&self.global_aliases, name)
    }

    /// The file a class or module is first opened in.
    pub(crate) fn home(&self, owner: &str) -> Option<&'c str> {
        self.owners.get(owner).copied()
    }

    /// The class or module a constant written inside `nesting` names: the innermost that some file opens,
    /// as Ruby looks a constant up through the lexical scope (`Store` inside `App` is `App::Store`, else `Store`).
    pub(crate) fn constant(&self, nesting: Option<&str>, written: &str) -> Option<&'c str> {
        lexical(nesting, written).into_iter().find_map(|full| self.owners.get_key_value(full.as_str()).map(|(name, _)| *name))
    }

    /// Whether the constant written inside `nesting` is one the code gives a value (`LIMIT = 5`), looked up as Ruby
    /// looks a constant up: it is then no class.
    pub(crate) fn is_value(&self, nesting: Option<&str>, written: &str) -> bool {
        lexical(nesting, written).iter().any(|full| self.values.contains(full.as_str()))
    }

    /// The field the `attr_*` method `name` of `owner` reads or, named `x=`, writes: its own when `singleton`.
    /// Looked up through the ancestors: a `def` met first answers instead, and so does one of the same name beside
    /// the `attr_*` in one class.
    pub(crate) fn attr(&self, owner: &str, singleton: bool, name: &str) -> Option<AttrCall> {
        let (o, s) = self.ancestors(owner, singleton).into_iter().find(|&(o, s)| self.answers(o, s, name))?;
        if self.methods.contains_key(&(Some(o), s, name)) {
            return None;
        }
        self.own_attr(o, s, name)
    }

    /// The field `owner`'s own `attr_*` method `name` reads or writes.
    fn own_attr(&self, owner: &str, singleton: bool, name: &str) -> Option<AttrCall> {
        let (field, writes) = name.strip_suffix('=').map_or((name, false), |field| (field, true));
        let access = self.attrs.get(&(owner, singleton, field))?;
        (if writes { access.writes } else { access.reads }).then(|| AttrCall { field: format!("@{field}"), writes })
    }

    /// Whether some class of the code has an instance method called `name`.
    pub(crate) fn has_instance_method(&self, name: &str) -> bool {
        self.instance_names.contains(name)
    }
}

/// The full names a constant written inside `nesting` may have, innermost first, as Ruby looks it up through the
/// lexical scope (`Store` inside `App` is `App::Store`, else `Store`); `::X` is written from the top.
fn lexical(nesting: Option<&str>, written: &str) -> Vec<String> {
    if let Some(top) = written.strip_prefix("::") {
        return vec![top.to_owned()];
    }
    let mut names = Vec::new();
    let mut scope = nesting.unwrap_or_default();
    loop {
        names.push(if scope.is_empty() { written.to_owned() } else { format!("{scope}::{written}") });
        if scope.is_empty() {
            return names;
        }
        scope = scope.rsplit_once("::").map_or("", |(outer, _)| outer);
    }
}

/// The name a global goes by through `aliases`: the one the last alias names. Aliases that name one another end where
/// one is met again.
fn aliased<'a>(aliases: &BTreeMap<&'a str, &'a str>, name: &'a str) -> &'a str {
    let mut seen = BTreeSet::new();
    let mut at = name;
    while seen.insert(at)
        && let Some(&old) = aliases.get(at)
    {
        at = old;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_global_goes_by_the_name_its_last_alias_names_and_aliases_of_one_another_end() {
        let aliases = BTreeMap::from([("$newer", "$new"), ("$new", "$old"), ("$a", "$b"), ("$b", "$a")]);
        assert_eq!(aliased(&aliases, "$newer"), "$old");
        assert_eq!(aliased(&aliases, "$old"), "$old");
        assert_eq!(aliased(&aliases, "$a"), "$a");
    }
    use crate::facts;

    fn read(list: &[(&str, &str)]) -> BTreeMap<String, FileFacts> {
        list.iter().map(|(rel, text)| ((*rel).to_owned(), facts::read(text).unwrap())).collect()
    }

    #[test]
    fn constants_are_looked_up_from_the_innermost_scope() {
        let code = read(&[("a.rb", "module App\n  module Store; end\nend\nmodule Store; end\nmodule Other; end\n")]);
        let index = Index::new(&code);
        assert_eq!(index.constant(Some("App"), "Store"), Some("App::Store"));
        assert_eq!(index.constant(Some("App::Deep"), "Other"), Some("Other"));
        assert_eq!(index.constant(Some("App"), "::Store"), Some("Store"));
        assert_eq!(index.constant(None, "Missing"), None);
    }

    #[test]
    fn ancestors_are_prepends_the_class_includes_last_first_then_the_superclass_s() {
        let code = read(&[(
            "a.rb",
            "module A; end\nmodule B; include A; end\nmodule P; end\nmodule E; end\nclass Base; include A; end\nclass C < Base\n  include A, B\n  prepend P\n  extend E\n  include Comparable\nend\n",
        )]);
        let index = Index::new(&code);
        let names =
            |chain: Vec<(&str, bool)>| chain.into_iter().map(|(o, s)| format!("{o}{}", if s { "." } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(index.ancestors("C", false)), ["P", "C", "B", "Base", "A"]);
        assert_eq!(names(index.ancestors("C", true)), ["C.", "E", "Base."]);
    }

    #[test]
    fn modules_that_mix_each_other_in_are_met_once() {
        let code =
            read(&[("a.rb", "module A; include B; prepend B; end\nmodule B; include A; end\nclass C; include A; end\nclass D < D; end\n")]);
        let index = Index::new(&code);
        let chain: Vec<&str> = index.ancestors("C", false).into_iter().map(|(o, _)| o).collect();
        assert_eq!(chain, ["C", "B", "A"]);
        assert_eq!(index.ancestors("D", false), [("D", false)]);
    }

    // Rails chains a controller's filters from the superclass down, each class body's in the order written, a
    // concern's where it is included and a `prepend_` one first; `skip_` and `except:` take some off for an action.
    // A model's run in Rails' order whatever order they are written in, blocks and lambdas among them.
    #[test]
    fn callbacks_chain_in_the_order_rails_runs_them() {
        let code = read(&[
            ("app/controllers/concerns/auth.rb", "module Auth\n  included do\n    before_action :auth\n  end\nend\n"),
            (
                "app/controllers/base.rb",
                "class Base\n  before_action :first\n  include Auth\n  before_action :last\n  prepend_before_action :boot\n  after_action :track, except: [:index]\nend\n",
            ),
            ("app/controllers/posts.rb", "class Posts < Base\n  skip_before_action :first, only: :index\n  before_action :mine\nend\n"),
            (
                "app/models/story.rb",
                "class Story\n  after_commit :sync\n  before_validation :clean\n  after_create -> { x }\n  after_save do\n  end\nend\n",
            ),
        ]);
        let index = Index::new(&code);
        let names =
            |hs: Vec<Hooked<'_>>| hs.iter().map(|h| h.method.map_or_else(|| h.fact.hook.clone(), |m| m.name.clone())).collect::<Vec<_>>();
        let (before, after) = index.filters("Posts", "show");
        assert_eq!(names(before), ["boot", "first", "auth", "last", "mine"]);
        assert_eq!(names(after), ["track"]);
        let (before, after) = index.filters("Posts", "index");
        assert_eq!(names(before), ["boot", "auth", "last", "mine"]);
        assert!(after.is_empty());
        assert_eq!(names(index.model_hooks("Story", &["create"])), ["clean", "after_create", "after_save", "sync"]);
        assert_eq!(names(index.model_hooks("Story", &["validate"])), ["clean"]);
    }

    #[test]
    fn methods_by_owner_kind_and_name_and_ones_defined_twice() {
        let code = read(&[
            ("a.rb", "class A\n  def self.make; end\n  def run; end\n  def run(x); end\nend\ndef helper; end\n"),
            ("b.rb", "class B\n  def go; end\nend\n"),
            ("c.rb", "class B\n  def go; end\nend\n"),
        ]);
        let index = Index::new(&code);
        assert!(matches!(index.method(Some("A"), true, "make"), Found::One(c) if c.id() == "a.rb#A.make"));
        assert!(matches!(index.method(Some("A"), false, "make"), Found::None));
        assert!(matches!(index.method(Some("A"), false, "run"), Found::One(c) if c.fact.line == 4));
        assert!(matches!(index.method(None, false, "helper"), Found::One(c) if c.id() == "a.rb#helper"));
        assert!(matches!(index.method(Some("B"), false, "go"), Found::Several(2)));
        assert!(index.has_instance_method("run") && !index.has_instance_method("make"));
    }
}
