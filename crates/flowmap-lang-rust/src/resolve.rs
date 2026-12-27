//! What a name in Rust code stands for, read from the facts alone: a path such as `cards::make_card`,
//! `crate::store::save`, `Self::new` or `Order::total` to a function of the workspace, through `use`
//! declarations, module trees and the crates a package depends on. Nothing is expanded: a name a macro
//! makes is not found.

use std::collections::BTreeMap;

use crate::facts::{FnFact, TypeFact, TypeKind};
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

/// What a path names.
enum Named<'w> {
    Fn(Callee<'w>),
    /// A struct, enum or trait, by name, and the module it was found in.
    Type(String, ModKey),
    Module(ModKey),
}

/// `use` chains longer than this are given up on: a glob importing itself would not end.
const MAX_STEPS: usize = 16;

/// The modules of a workspace, for looking names up.
pub(crate) struct Index<'w> {
    ws: &'w Workspace,
    places: BTreeMap<ModKey, Place>,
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
        Self { ws, places }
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
            Named::Type(..) | Named::Module(_) => None,
        }
    }

    /// Whether `segments` names a type of the workspace (a tuple struct's constructor, `Wrapper(x)`).
    pub(crate) fn is_type(&self, at: &ModKey, owner: Option<&str>, segments: &[String]) -> bool {
        matches!(self.path(at, owner, segments, 0), Some(Named::Type(..)))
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
            "Self" => Named::Type(owner?.to_owned(), at.clone()),
            _ => {
                return self
                    .descend(Named::Module(at.clone()), segments, owner, steps)
                    .or_else(|| self.descend(Named::Module(self.extern_root(at.krate, first)?), rest, owner, steps))
                    .or_else(|| self.through_globs(at, owner, segments, steps));
            }
        };
        self.descend(start, rest, owner, steps)
    }

    /// `segments` read from `from` on: a child module, a function or type the module declares, or a name
    /// it brings in with `use`.
    fn descend(&self, from: Named<'w>, segments: &[String], owner: Option<&str>, steps: usize) -> Option<Named<'w>> {
        let Some((next, rest)) = segments.split_first() else { return Some(from) };
        match from {
            Named::Module(m) => {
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
                if facts.types.iter().any(|t| t.scope == place.scope && t.name == *next) {
                    return self.descend(Named::Type(next.clone(), m), rest, owner, steps);
                }
                let used = facts.uses.iter().find(|u| u.scope == place.scope && u.alias == *next)?;
                let path: Vec<String> = used.path.iter().chain(rest).cloned().collect();
                self.path(&m, owner, &path, steps + 1)
            }
            Named::Type(name, m) => match rest {
                [] => self.method(&name, m.krate, next).map(Named::Fn),
                _ => None,
            },
            Named::Fn(_) => None,
        }
    }

    /// `segments` through each `use … ::*` of module `at`.
    fn through_globs(&self, at: &ModKey, owner: Option<&str>, segments: &[String], steps: usize) -> Option<Named<'w>> {
        let place = self.places.get(at)?;
        let facts = self.ws.facts.get(&place.file)?;
        facts.uses.iter().filter(|u| u.scope == place.scope && u.alias == "*").find_map(|u| {
            let (_, base) = u.path.split_last()?;
            let path: Vec<String> = base.iter().chain(segments).cloned().collect();
            self.path(at, owner, &path, steps + 1)
        })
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

    /// The method `name` of the type `ty`: defined in crate `near` first, then anywhere in the workspace.
    pub(crate) fn method(&self, ty: &str, near: usize, name: &str) -> Option<Callee<'w>> {
        let mut found = self
            .ws
            .facts
            .iter()
            .flat_map(|(file, facts)| facts.fns.iter().map(move |f| (file, f)))
            .filter(|(_, f)| f.owner.as_deref() == Some(ty) && f.name == name && !f.test)
            .filter_map(|(file, f)| Some(callee(file, f, self.module_of(file, &f.scope)?)));
        let first = found.next()?;
        if first.module.krate == near {
            return Some(first);
        }
        Some(found.find(|c| c.module.krate == near).unwrap_or(first))
    }

    /// Whether some type of the workspace has a method `name`: a call by that name on a value of unknown type
    /// may be one of them.
    pub(crate) fn has_method(&self, name: &str) -> bool {
        self.ws.facts.values().flat_map(|f| &f.fns).any(|f| f.owner.is_some() && f.name == name)
    }

    /// The struct, enum or trait `name`: declared in crate `near` first, then anywhere in the workspace.
    pub(crate) fn type_named(&self, name: &str, near: usize) -> Option<&'w TypeFact> {
        let mut found = self
            .ws
            .facts
            .iter()
            .flat_map(|(file, facts)| facts.types.iter().map(move |t| (file, t)))
            .filter(|(_, t)| t.name == name)
            .map(|(file, t)| (self.module_of(file, &t.scope).map(|m| m.krate), t));
        let (krate, first) = found.next()?;
        if krate == Some(near) {
            return Some(first);
        }
        Some(found.find(|(k, _)| *k == Some(near)).map_or(first, |(_, t)| t))
    }

    /// Whether `name` is a trait of the workspace.
    pub(crate) fn is_trait(&self, name: &str, near: usize) -> bool {
        self.type_named(name, near).is_some_and(|t| t.kind == TypeKind::Trait)
    }
}

fn callee<'w>(file: &'w str, fact: &'w FnFact, module: ModKey) -> Callee<'w> {
    Callee { id: format!("{file}#{}", fact.local_id()), file, fact, module }
}
