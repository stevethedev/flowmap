//! Finding the method a call reaches, by what the code says statically: a constant's class methods
//! (`Store.save`), `self`'s methods for a call with no receiver, and an object's methods when the walk knows its
//! class (`Mailer.new(…).deliver`). Nothing about Ruby's run-time lookup is guessed: superclasses, modules
//! mixed in and `method_missing` are not followed yet, so such calls leave the code (Rule 1.6).

use std::collections::{BTreeMap, BTreeSet};

use crate::facts::{FileFacts, MethodFact};

/// A method a call reaches: its box id, its file and its facts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Callee<'c> {
    pub(crate) file: &'c str,
    pub(crate) fact: &'c MethodFact,
}

impl Callee<'_> {
    pub(crate) fn id(&self) -> String {
        format!("{}#{}", self.file, self.fact.local_id())
    }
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
    /// The names of instance methods, `attr_*` ones included (`items`, `items=`), for telling a call on a value
    /// of no known class that it may reach the code.
    instance_names: BTreeSet<String>,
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

impl<'c> Index<'c> {
    pub(crate) fn new(facts: &'c BTreeMap<String, FileFacts>) -> Self {
        let mut index = Self::default();
        for (file, f) in facts {
            for owner in &f.owners {
                index.owners.entry(owner.as_str()).or_insert(file.as_str());
            }
            for m in &f.methods {
                let key = (m.owner.as_deref(), m.singleton, m.name.as_str());
                index.methods.entry(key).or_default().insert(file.as_str(), m);
                if !m.singleton && m.owner.is_some() {
                    index.instance_names.insert(m.name.clone());
                }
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
        // Classes are looked up once every file's owners are known.
        for w in facts.values().flat_map(|f| &f.fields) {
            let key = (w.owner.as_str(), w.own, w.name.as_str());
            let Some(class) = &w.class else {
                index.unknown.insert(key);
                continue;
            };
            let made = index.constant(Some(&w.owner), class).map_or(Made::Outside, Made::One);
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

    /// Whether some write gives the field a value of no class the facts can tell.
    pub(crate) fn field_unknown(&self, owner: &str, own: bool, name: &str) -> bool {
        self.unknown.contains(&(owner, own, name))
    }

    /// The classes of the objects `new` writes to a field, if any write makes one.
    pub(crate) fn field_class(&self, owner: &str, own: bool, name: &str) -> Option<Made<'c>> {
        self.fields.get(&(owner, own, name)).copied()
    }

    /// The method `name` of `owner`: its own when `singleton`, its instances' otherwise.
    pub(crate) fn method(&self, owner: Option<&str>, singleton: bool, name: &str) -> Found<'c> {
        match self.methods.get(&(owner, singleton, name)) {
            None => Found::None,
            Some(defs) if defs.len() > 1 => Found::Several(defs.len()),
            Some(defs) => defs.iter().next().map_or(Found::None, |(file, fact)| Found::One(Callee { file, fact })),
        }
    }

    /// The file a class or module is first opened in.
    pub(crate) fn home(&self, owner: &str) -> Option<&'c str> {
        self.owners.get(owner).copied()
    }

    /// The class or module a constant written inside `nesting` names: the innermost that some file opens,
    /// as Ruby looks a constant up through the lexical scope (`Store` inside `App` is `App::Store`, else `Store`).
    pub(crate) fn constant(&self, nesting: Option<&str>, written: &str) -> Option<&'c str> {
        if let Some(top) = written.strip_prefix("::") {
            return self.owners.get_key_value(top).map(|(name, _)| *name);
        }
        let mut scope = nesting.unwrap_or_default();
        loop {
            let full = if scope.is_empty() { written.to_owned() } else { format!("{scope}::{written}") };
            if let Some((found, _)) = self.owners.get_key_value(full.as_str()) {
                return Some(found);
            }
            if scope.is_empty() {
                return None;
            }
            scope = scope.rsplit_once("::").map_or("", |(outer, _)| outer);
        }
    }

    /// The field the `attr_*` method `name` of `owner` reads or, named `x=`, writes: its own when `singleton`.
    pub(crate) fn attr(&self, owner: &str, singleton: bool, name: &str) -> Option<AttrCall> {
        let (field, writes) = name.strip_suffix('=').map_or((name, false), |field| (field, true));
        let access = self.attrs.get(&(owner, singleton, field))?;
        (if writes { access.writes } else { access.reads }).then(|| AttrCall { field: format!("@{field}"), writes })
    }

    /// Whether some class of the code has an instance method called `name`.
    pub(crate) fn has_instance_method(&self, name: &str) -> bool {
        self.instance_names.contains(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
