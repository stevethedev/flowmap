//! What a name in Rust code stands for, read from the facts alone: a path such as `cards::make_card`,
//! `crate::store::save`, `Self::new` or `Order::total` to a function of the workspace, through `use`
//! declarations, module trees and the crates a package depends on. Nothing is expanded: a name a macro
//! makes is not found.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::facts::{FnFact, StaticFact, TypeFact, TypeKind, UseFact};
use crate::workspace::{RootKind, Workspace};

/// A module: its crate and root (indexes into the workspace's), and its path from the root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ModKey {
    pub(crate) krate: usize,
    pub(crate) root: usize,
    pub(crate) path: Vec<String>,
}

impl ModKey {
    fn child(&self, name: &str) -> Self {
        Self { krate: self.krate, root: self.root, path: self.path.iter().cloned().chain([name.to_owned()]).collect() }
    }

    fn parent(&self) -> Option<Self> {
        let (_, up) = self.path.split_last()?;
        Some(Self { krate: self.krate, root: self.root, path: up.to_vec() })
    }

    const fn top(&self) -> Self {
        Self { krate: self.krate, root: self.root, path: Vec::new() }
    }
}

/// Where a module's items are written: a file, and the inline modules around them in it.
#[derive(Clone, Debug)]
struct Place {
    file: String,
    scope: Vec<String>,
}

/// A workspace function a name stands for.
#[derive(Clone, Debug)]
pub(crate) struct Callee<'w> {
    /// Its box: `file#local id`.
    pub(crate) id: String,
    pub(crate) file: &'w str,
    pub(crate) fact: &'w FnFact,
    /// The module it is written in, which names in its body are read from.
    pub(crate) module: ModKey,
}

/// A `static` of the workspace a name stands for: a store (Rule 3).
#[derive(Clone, Debug)]
pub(crate) struct Store<'w> {
    /// Its box: `store:file#local id`.
    pub(crate) id: String,
    pub(crate) fact: &'w StaticFact,
    /// The module it is declared in, which the names in its type are read from.
    pub(crate) module: ModKey,
}

/// Where a struct, enum or trait is declared: two types of one name in different modules are told apart.
#[derive(Clone, Debug)]
pub(crate) struct Decl {
    /// The module it is declared in, which the names in its fields are read from.
    pub(crate) module: ModKey,
    file: String,
    scope: Vec<String>,
    pub(crate) name: String,
}

impl Decl {
    /// The same declaration, whichever module tree its file was reached through.
    fn same(&self, other: &Self) -> bool {
        self.file == other.file && self.scope == other.scope && self.name == other.name
    }
}

/// What a path names.
enum Named<'w> {
    Fn(Callee<'w>),
    Static(Store<'w>),
    /// A struct, enum or trait, by name, and the module it was found in.
    Type(String, ModKey),
    Module(ModKey),
}

/// The crates every Rust program has, which no manifest names.
pub(crate) const STANDARD: [&str; 3] = ["std", "core", "alloc"];

/// `use` chains longer than this are given up on: a glob importing itself would not end.
const MAX_STEPS: usize = 16;

/// The primitive types: a glob import never names them.
const PRIMITIVES: [&str; 17] =
    ["bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize"];

/// Names the prelude brings into every module: a glob import never names them.
const PRELUDE: [&str; 39] = [
    "AsMut",
    "AsRef",
    "Box",
    "Clone",
    "Copy",
    "Default",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "Err",
    "ExactSizeIterator",
    "Extend",
    "Fn",
    "FnMut",
    "FnOnce",
    "From",
    "FromIterator",
    "Into",
    "IntoIterator",
    "Iterator",
    "None",
    "Ok",
    "Option",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Result",
    "Send",
    "Sized",
    "Some",
    "String",
    "Sync",
    "ToOwned",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "Vec",
    "drop",
];

/// The modules of a workspace, for looking names up.
pub(crate) struct Index<'w> {
    ws: &'w Workspace,
    places: BTreeMap<ModKey, Place>,
    /// The modules whose globs are being searched for a name, so that globs importing each other end.
    globbing: RefCell<BTreeSet<(ModKey, String)>>,
    /// The names of every method a type or trait of the workspace has.
    methods: BTreeSet<&'w str>,
}

impl<'w> Index<'w> {
    pub(crate) fn new(ws: &'w Workspace) -> Self {
        let mut places = BTreeMap::new();
        for m in &ws.modules {
            let key = ModKey { krate: m.krate, root: m.root, path: m.path.clone() };
            places.entry(key.clone()).or_insert_with(|| Place { file: m.file.clone(), scope: Vec::new() });
            for inline in ws.facts.get(&m.file).into_iter().flat_map(|f| &f.mods).filter(|d| d.inline) {
                let scope: Vec<String> = inline.scope.iter().cloned().chain([inline.name.clone()]).collect();
                let path = m.path.iter().cloned().chain(scope.iter().cloned()).collect();
                places.entry(ModKey { path, ..key.clone() }).or_insert_with(|| Place { file: m.file.clone(), scope });
            }
        }
        let own = ws.facts.values().flat_map(|f| f.fns.iter().filter(|m| m.owner.is_some()).map(|m| m.name.as_str()));
        let declared = ws.facts.values().flat_map(|f| f.types.iter().flat_map(|t| t.methods.iter().map(String::as_str)));
        Self { ws, places, globbing: RefCell::new(BTreeSet::new()), methods: own.chain(declared).collect() }
    }

    /// The module that `scope` (inline modules) of `file` is, in the first tree that holds the file.
    pub(crate) fn module_of(&self, file: &str, scope: &[String]) -> Option<ModKey> {
        let m = self.ws.modules.iter().find(|m| m.file == file)?;
        Some(ModKey { krate: m.krate, root: m.root, path: m.path.iter().cloned().chain(scope.iter().cloned()).collect() })
    }

    /// The function `segments` names in module `at`, where `Self` is `owner`.
    pub(crate) fn function(&self, at: &ModKey, owner: Option<&str>, segments: &[String]) -> Option<Callee<'w>> {
        match self.path(at, owner, segments, 0)? {
            Named::Fn(f) => Some(f),
            Named::Static(_) | Named::Type(..) | Named::Module(_) => None,
        }
    }

    /// The `static` `segments` names in module `at`.
    pub(crate) fn store(&self, at: &ModKey, segments: &[String]) -> Option<Store<'w>> {
        match self.path(at, None, segments, 0)? {
            Named::Static(s) => Some(s),
            Named::Fn(_) | Named::Type(..) | Named::Module(_) => None,
        }
    }

    /// Whether `segments` names a type of the workspace (a tuple struct's constructor, `Wrapper(x)`).
    pub(crate) fn is_type(&self, at: &ModKey, owner: Option<&str>, segments: &[String]) -> bool {
        matches!(self.path(at, owner, segments, 0), Some(Named::Type(..)))
    }

    /// Where the type `segments` names (its own name, without arguments) is declared, read in module `at`.
    pub(crate) fn declared(&self, at: &ModKey, owner: Option<&str>, segments: &[String]) -> Option<Decl> {
        match self.path(at, owner, segments, 0)? {
            Named::Type(name, m) => self.decl(name, m),
            Named::Fn(_) | Named::Static(_) | Named::Module(_) => None,
        }
    }

    fn decl(&self, name: String, module: ModKey) -> Option<Decl> {
        let place = self.places.get(&module)?;
        Some(Decl { file: place.file.clone(), scope: place.scope.clone(), name, module })
    }

    fn path(&self, at: &ModKey, owner: Option<&str>, segments: &[String], steps: usize) -> Option<Named<'w>> {
        if steps > MAX_STEPS {
            return None;
        }
        let (first, rest) = segments.split_first()?;
        let start = match first.as_str() {
            "crate" => Named::Module(at.top()),
            "self" => Named::Module(at.clone()),
            "super" => Named::Module(at.parent()?),
            // `Self` is the type the impl names, found from the impl's module.
            "Self" => {
                let owner = owner?;
                match self.path(at, None, &[owner.to_owned()], steps + 1) {
                    Some(found @ Named::Type(..)) => found,
                    _ => Named::Type(owner.to_owned(), at.clone()),
                }
            }
            _ => {
                return self
                    .descend(Named::Module(at.clone()), segments, owner, steps)
                    .or_else(|| self.descend(Named::Module(self.extern_root(at.krate, first)?), rest, owner, steps));
            }
        };
        self.descend(start, rest, owner, steps)
    }

    /// `segments` read from `from` on: `super` or `self`, a child module, a function or type the module
    /// declares, or a name it brings in with `use`, by name or through a glob.
    fn descend(&self, from: Named<'w>, segments: &[String], owner: Option<&str>, steps: usize) -> Option<Named<'w>> {
        let Some((next, rest)) = segments.split_first() else { return Some(from) };
        match from {
            Named::Module(m) => {
                match next.as_str() {
                    "super" => return self.descend(Named::Module(m.parent()?), rest, owner, steps),
                    "self" => return self.descend(Named::Module(m), rest, owner, steps),
                    _ => {}
                }
                let child = m.child(next);
                if self.places.contains_key(&child) {
                    return self.descend(Named::Module(child), rest, owner, steps);
                }
                let place = self.places.get(&m)?;
                let (file, facts) = self.ws.facts.get_key_value(&place.file)?;
                if rest.is_empty()
                    && let Some(f) = facts.fns.iter().find(|f| f.scope == place.scope && f.owner.is_none() && f.name == *next && !f.test)
                {
                    return Some(Named::Fn(callee(file, f, m.clone())));
                }
                if rest.is_empty()
                    && let Some(fact) = facts.statics.iter().find(|st| st.scope == place.scope && st.name == *next)
                {
                    let local = if fact.scope.is_empty() { fact.name.clone() } else { format!("{}::{}", fact.scope.join("::"), fact.name) };
                    return Some(Named::Static(Store { id: format!("store:{file}#{local}"), fact, module: m.clone() }));
                }
                if facts.types.iter().any(|t| t.scope == place.scope && t.name == *next) {
                    return self.descend(Named::Type(next.clone(), m), rest, owner, steps);
                }
                let used = facts.uses.iter().find(|u| u.scope == place.scope && u.alias == *next).and_then(|used| {
                    let path: Vec<String> = used.path.iter().chain(rest).cloned().collect();
                    self.path(&m, owner, &path, steps + 1)
                });
                used.or_else(|| self.through_globs(&m, &place.scope, &facts.uses, segments, owner, steps))
            }
            Named::Type(name, m) => match rest {
                [] => {
                    let near = m.krate;
                    let decl = self.decl(name.clone(), m);
                    self.method(&name, decl.as_ref(), near, next).map(Named::Fn)
                }
                _ => None,
            },
            Named::Fn(_) | Named::Static(_) => None,
        }
    }

    /// `segments` through each `use … ::*` of module `m`, unless that search is already under way.
    fn through_globs(
        &self,
        m: &ModKey,
        scope: &[String],
        uses: &'w [UseFact],
        segments: &[String],
        owner: Option<&str>,
        steps: usize,
    ) -> Option<Named<'w>> {
        let key = (m.clone(), segments.first()?.clone());
        if !self.globbing.borrow_mut().insert(key.clone()) {
            return None;
        }
        let found = uses.iter().filter(|u| u.scope == scope && u.alias == "*").find_map(|u| {
            let (_, base) = u.path.split_last()?;
            let path: Vec<String> = base.iter().chain(segments).cloned().collect();
            self.path(m, owner, &path, steps + 1)
        });
        self.globbing.borrow_mut().remove(&key);
        found
    }

    /// The library root of the crate `name` stands for in crate `krate`: a dependency, or its own package's
    /// library (a binary naming it).
    fn extern_root(&self, krate: usize, name: &str) -> Option<ModKey> {
        let here = self.ws.crates.get(krate)?;
        let target = if here.lib == *name {
            krate
        } else {
            let package = here.deps.get(name)?;
            self.ws.crates.iter().position(|c| c.name == *package)?
        };
        let root = self.ws.crates.get(target)?.roots.iter().position(|r| r.kind == RootKind::Lib)?;
        Some(ModKey { krate: target, root, path: Vec::new() })
    }

    /// The method `name` of the type `ty`, defined in crate `near` first. When `decl` says where the type is
    /// declared, an impl of another type of that name is not it; an impl whose type does not resolve may be.
    pub(crate) fn method(&self, ty: &str, decl: Option<&Decl>, near: usize, name: &str) -> Option<Callee<'w>> {
        let found = self
            .ws
            .facts
            .iter()
            .flat_map(|(file, facts)| facts.fns.iter().map(move |f| (file, f)))
            .filter(|(_, f)| f.owner.as_deref() == Some(ty) && f.name == name && !f.test)
            .filter_map(|(file, f)| Some(callee(file, f, self.module_of(file, &f.scope)?)));
        let found: Vec<Callee<'w>> = match decl {
            None => found.collect(),
            Some(decl) => {
                let (mut mine, mut unknown) = (Vec::new(), Vec::new());
                for c in found {
                    match self.declared(&c.module, None, &[ty.to_owned()]) {
                        Some(d) if d.same(decl) => mine.push(c),
                        Some(_) => {}
                        None => unknown.push(c),
                    }
                }
                if mine.is_empty() { unknown } else { mine }
            }
        };
        // An inherent method is called before a trait's of the same name.
        let (inherent, traits): (Vec<Callee<'w>>, Vec<Callee<'w>>) = found.into_iter().partition(|c| c.fact.trait_name.is_none());
        let found = if inherent.is_empty() { traits } else { inherent };
        nearest(found.into_iter().map(|c| (Some(c.module.krate), c)), near).or_else(|| self.provided(ty, near, name))
    }

    /// The body a trait `ty` implements provides for the method `name`, when `ty` does not override it.
    fn provided(&self, ty: &str, near: usize, name: &str) -> Option<Callee<'w>> {
        let traits: BTreeSet<&str> =
            self.ws.facts.values().flat_map(|f| &f.impls).filter(|i| i.owner == ty && !i.test).map(|i| i.trait_name.as_str()).collect();
        let found = self
            .ws
            .facts
            .iter()
            .flat_map(|(file, facts)| facts.fns.iter().map(move |f| (file, f)))
            .filter(|(_, f)| f.owner == f.trait_name && f.owner.as_deref().is_some_and(|t| traits.contains(t)) && f.name == name && !f.test)
            .filter_map(|(file, f)| Some(callee(file, f, self.module_of(file, &f.scope)?)));
        nearest(found.map(|c| (Some(c.module.krate), c)), near)
    }

    /// The struct, enum or trait `decl` names, else the one called `name`, declared in crate `near` first; and
    /// the module it is declared in.
    pub(crate) fn type_fact(&self, decl: Option<&Decl>, name: &str, near: usize) -> Option<(&'w TypeFact, Option<ModKey>)> {
        if let Some(d) = decl {
            let t = self.ws.facts.get(&d.file)?.types.iter().find(|t| t.scope == d.scope && t.name == d.name)?;
            return Some((t, Some(d.module.clone())));
        }
        let found =
            self.ws.facts.iter().flat_map(|(file, facts)| facts.types.iter().map(move |t| (file, t))).filter(|(_, t)| t.name == name).map(
                |(file, t)| {
                    let module = self.module_of(file, &t.scope);
                    (module.as_ref().map(|m| m.krate), (t, module))
                },
            );
        nearest(found, near)
    }

    /// The whole path of the outside item `segments` names in module `at`, read through the module's `use`
    /// declarations: `fs::read` after `use std::fs;` is `std::fs::read`. It starts at the standard library or a
    /// crate the package depends on; none when it names something of the workspace, a crate the workspace
    /// builds, or anything else (a primitive's method, a name a `use` in a body brings in).
    pub(crate) fn outside(&self, at: &ModKey, segments: &[String]) -> Option<Vec<String>> {
        self.outside_from(at, segments, 0, true)
    }

    /// As `outside`, but never through a glob import: for a macro, which a glob of an outside crate would claim
    /// from the standard library's (`println!` after `use std::io::*`).
    pub(crate) fn outside_named(&self, at: &ModKey, segments: &[String]) -> Option<Vec<String>> {
        self.outside_from(at, segments, 0, false)
    }

    /// `globs`: whether a name may be a glob import's; a glob's own path may not, so globs are never chained.
    fn outside_from(&self, at: &ModKey, segments: &[String], steps: usize, globs: bool) -> Option<Vec<String>> {
        let (first, rest) = segments.split_first()?;
        let relative = matches!(first.as_str(), "crate" | "self" | "super" | "Self");
        if steps > MAX_STEPS || relative || self.path(at, None, segments, 0).is_some() || self.extern_root(at.krate, first).is_some() {
            return None;
        }
        let uses: Vec<_> = self
            .places
            .get(at)
            .and_then(|place| Some(self.ws.facts.get(&place.file)?.uses.iter().filter(|u| u.scope == place.scope).collect()))
            .unwrap_or_default();
        // `use reqwest;` and `use reqwest::{self, …}` name the crate itself.
        let alias = uses.iter().find(|u| u.alias == *first && u.path.as_slice() != std::slice::from_ref(first));
        if let Some(u) = alias {
            return self.outside_from(at, &u.path.iter().chain(rest).cloned().collect::<Vec<_>>(), steps + 1, globs);
        }
        if STANDARD.contains(&first.as_str()) {
            return Some(segments.to_vec());
        }
        // A dependency is its package's crate, whatever the manifest renames it to (`http = { package = "reqwest" }`).
        if let Some(package) = self.ws.crates.get(at.krate).and_then(|c| c.deps.get(first.as_str())) {
            return Some(std::iter::once(package.replace('-', "_")).chain(rest.iter().cloned()).collect());
        }
        // A name only one outside glob can bring in is that glob's: with two, which one is not known.
        if !globs || PRELUDE.contains(&first.as_str()) || PRIMITIVES.contains(&first.as_str()) {
            return None;
        }
        let mut found = uses.iter().filter_map(|u| {
            let prefix = u.path.strip_suffix(&["*".to_owned()])?;
            self.outside_from(at, prefix, steps + 1, false)
        });
        let (Some(glob), None) = (found.next(), found.next()) else { return None };
        Some(glob.into_iter().chain(segments.iter().cloned()).collect())
    }

    /// Whether some type or trait of the workspace has a method `name`: a call by that name on a value of
    /// unknown type may be one of them. A name none has is the standard library's or a dependency's.
    pub(crate) fn has_method(&self, name: &str) -> bool {
        self.methods.contains(name)
    }

    /// Whether `name` is a trait of the workspace.
    pub(crate) fn is_trait(&self, name: &str, near: usize) -> bool {
        self.type_fact(None, name, near).is_some_and(|(t, _)| t.kind == TypeKind::Trait)
    }
}

/// The first of `found` in crate `near`, else the first.
fn nearest<T>(mut found: impl Iterator<Item = (Option<usize>, T)>, near: usize) -> Option<T> {
    let (krate, first) = found.next()?;
    if krate == Some(near) {
        return Some(first);
    }
    Some(found.find(|(k, _)| *k == Some(near)).map_or(first, |(_, t)| t))
}

fn callee<'w>(file: &'w str, fact: &'w FnFact, module: ModKey) -> Callee<'w> {
    Callee { id: format!("{file}#{}", fact.local_id()), file, fact, module }
}
