//! One Ruby file's facts, read with prism and never run: the methods it defines, where, on what, and with
//! which parameters.
//!
//! A method's owner is the class or module it is written in, by its constant path joined from the outermost
//! (`Admin::User`), or the written expression when the path is not constant. `def self.x` and methods in
//! `class << self` belong to the owner itself; `def obj.x` and `class << obj` to what is written there.
//! Methods made at run time (`define_method`, `method_missing`, `Class.new do … end`) are not facts: nothing
//! here runs, so they are what the walk will report as gaps. A class's superclass and the modules a body mixes in
//! (`include`, `prepend`, `extend`) are facts too (`LinkFact`), for looking methods up through ancestors.

use std::collections::{BTreeMap, BTreeSet};

use ruby_prism::{ConstantId, FullName, Node, ParametersNode, Visit};

/// What a file defines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileFacts {
    /// In the order they are written.
    pub(crate) methods: Vec<MethodFact>,
    /// The classes and modules it opens, by their full names.
    pub(crate) owners: BTreeSet<String>,
    /// Fields written with a new object (`@client = Client.new`, `@items = []`), in the order they are written.
    pub(crate) fields: Vec<FieldNew>,
    /// Fields `attr_reader`, `attr_writer`, `attr_accessor` and `attr` make methods for, in the order they are
    /// written.
    pub(crate) attrs: Vec<AttrFact>,
    /// Active Record associations class bodies declare (`has_many :comments`), in the order they are written.
    pub(crate) associations: Vec<AssocFact>,
    /// Superclasses and modules mixed in, in the order they are written.
    pub(crate) links: Vec<LinkFact>,
    /// Rails callbacks class and module bodies declare, in the order they are written.
    pub(crate) callbacks: Vec<CallbackFact>,
    /// The code's global variables it reads or writes (not Ruby's own: `is_rubys_global`), with their `$`, and
    /// whether it writes them.
    pub(crate) globals: BTreeMap<String, bool>,
    /// `alias $new $old`, as `($new, $old)`, in the order they are written: the new name is the old global.
    pub(crate) global_aliases: Vec<(String, String)>,
    /// The constants it gives a value, by their full names (`LIMIT = 5` in `module App` is `App::LIMIT`,
    /// `Config::LIMIT ||= 5` there `App::Config::LIMIT`): no class the catalog keys calls by.
    pub(crate) values: BTreeSet<String>,
}

/// A class's superclass (`class Cart < Base`), or a module a class or module body mixes in: `include M` and
/// `prepend M` for its instances' methods, `extend M` for its own (`include M` in `class << self` too). Only
/// constants are facts (and `extend self`); `include Comparable` is one, though the code does not define it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LinkFact {
    /// The class or module whose ancestors it adds to.
    pub(crate) owner: String,
    pub(crate) kind: Link,
    /// The constant as written (`Base`, `Api::Base`), looked up from `nesting`.
    pub(crate) written: String,
    /// The scope it is written in: the one around the `class` for a superclass, the owner for a mixin; `None` at
    /// the top.
    pub(crate) nesting: Option<String>,
    /// Where the `class` or the mixin's call starts, a byte offset: a concern's callbacks join the class's chain
    /// where it is included.
    pub(crate) at: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    Superclass,
    Include,
    Prepend,
    Extend,
}

/// A field an `attr_*` call in a class body names: `attr_reader :items` reads `@items` as `items`,
/// `attr_writer :items` writes it as `items=`, `attr_accessor` does both. The field is the owner's own in
/// `class << self`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttrFact {
    pub(crate) owner: String,
    pub(crate) singleton: bool,
    /// Without the `@`.
    pub(crate) name: String,
    pub(crate) reads: bool,
    pub(crate) writes: bool,
}

/// An Active Record association a class body declares: `has_many :comments` reads the records of `Comment` that
/// belong to one of the owner's, `belongs_to :user` and `has_one :cover` one record. The model is named by
/// `class_name:`, else by Rails' rule from the name (`comments` is `Comment`); a polymorphic `belongs_to` names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssocFact {
    pub(crate) owner: String,
    pub(crate) name: String,
    /// As written, looked up from the owner.
    pub(crate) class: Option<String>,
    /// `has_many` and `has_and_belongs_to_many`: a relation of the model, not one of its objects.
    pub(crate) many: bool,
}

/// A Rails callback a class or module body declares, a concern's `included do` block too: a controller's filter
/// (`before_action :find_story, only: [:show]`, `skip_after_action`, `prepend_before_action`, or one given a block) or
/// a model's (`after_commit :sync, on: :create`). Rails runs its methods on the object, or its block, around an action
/// or a save. One given a lambda (`after_create -> { … }`) is a fact the walk cannot run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallbackFact {
    pub(crate) owner: String,
    /// The callback as Rails names it, without `skip_`, `prepend_` or `append_`: `before_action`, `after_save`.
    pub(crate) hook: String,
    /// `skip_before_action`: it takes earlier callbacks of its methods off the chain.
    pub(crate) skip: bool,
    /// `prepend_before_action`: it runs before the chain's others.
    pub(crate) prepend: bool,
    pub(crate) methods: Vec<Named>,
    /// What runs instead of a method, if anything: a block, or a lambda.
    pub(crate) body: Option<Body>,
    /// `only:`, `except:` and `on:`, each a name or an array of them; empty when not given.
    pub(crate) only: Vec<String>,
    pub(crate) except: Vec<String>,
    pub(crate) on: Vec<String>,
    /// What `if:` and `unless:` name: the methods Rails calls to decide whether the callback runs, and whether one
    /// is something else (a lambda, a string), which the walk does not run.
    pub(crate) tests: Vec<Named>,
    pub(crate) unseen_test: bool,
    /// Where the call starts, a byte offset: its place among the class body's callbacks and mixins, and how its
    /// block is found again.
    pub(crate) at: u32,
}

impl CallbackFact {
    /// Whether an `if:` or `unless:` may keep it from running.
    pub(crate) const fn conditional(&self) -> bool {
        !self.tests.is_empty() || self.unseen_test
    }
}

/// What a callback runs in place of methods: a block (`before_action do … end`) or a lambda (`after_create -> { … }`),
/// which the walk does not run (procs held as values are not followed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    Block,
    Lambda,
}

/// A method a callback names, with where its name is written (a byte offset, and the line from 1): the exchange that
/// runs it is placed there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) name: String,
    pub(crate) at: u32,
    pub(crate) line: u32,
}

/// The callbacks Rails runs: a controller's filters, then a model's, each with the events it runs on (a filter on
/// none). A model's are in the order Rails runs them on a save.
pub(crate) const HOOKS: &[(&str, &[&str])] = &[
    ("before_action", &[]),
    ("around_action", &[]),
    ("after_action", &[]),
    ("before_validation", &["create", "update", "validate"]),
    ("after_validation", &["create", "update", "validate"]),
    ("before_save", &["create", "update"]),
    ("around_save", &["create", "update"]),
    ("before_create", &["create"]),
    ("around_create", &["create"]),
    ("before_update", &["update"]),
    ("around_update", &["update"]),
    ("after_create", &["create"]),
    ("after_update", &["update"]),
    ("after_save", &["create", "update"]),
    ("before_destroy", &["destroy"]),
    ("around_destroy", &["destroy"]),
    ("after_destroy", &["destroy"]),
    ("after_commit", &["create", "update", "destroy"]),
    ("after_create_commit", &["create"]),
    ("after_update_commit", &["update"]),
    ("after_save_commit", &["create", "update"]),
    ("after_destroy_commit", &["destroy"]),
];

/// `@x = K.new` or `@x ||= K.new`, `K` a constant: the field holds an object of `K` (Rule 1.16). A literal array,
/// hash or string is an `Array`, `Hash` or `String`. A value whose class the facts cannot tell (a parameter, what a
/// call returns) is a write of no class; `nil` and literal numbers and symbols are no fact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldNew {
    /// The class or module whose field it is; empty for a global variable.
    pub(crate) owner: String,
    /// Whether it is the owner's own (set in `def self.x` or the class body, or a class variable), not its
    /// instances'. A global is everyone's: its own.
    pub(crate) own: bool,
    /// As written, with its `@`, `@@` or `$`.
    pub(crate) name: String,
    /// The class as written (`Client`, `Api::Client`), looked up from `scope` like any constant; `None` when the
    /// facts cannot tell it.
    pub(crate) class: Option<String>,
    /// Where the class is looked up from: the owner for a field, the class or module the write is in for a
    /// global (`None` at the top).
    pub(crate) scope: Option<String>,
}

/// A `def`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MethodFact {
    /// The class or module it is defined on, `None` at the top level.
    pub(crate) owner: Option<String>,
    /// Whether it is a method of the owner itself (`def self.x`), not of its instances.
    pub(crate) singleton: bool,
    pub(crate) name: String,
    pub(crate) params: Vec<Param>,
    /// Where `def` is, counted from 1.
    pub(crate) line: u32,
}

impl MethodFact {
    /// Its name within its file, as an entry writes it after `#`: `Admin::User#save` for an instance method,
    /// `Admin::User.find` for the owner's own, `helper` at the top level.
    #[must_use]
    pub(crate) fn local_id(&self) -> String {
        self.owner
            .as_ref()
            .map_or_else(|| self.name.clone(), |owner| format!("{owner}{}{}", if self.singleton { "." } else { "#" }, self.name))
    }
}

/// A named parameter. Anonymous ones (`*`, `**`, `&`, `...`) name nothing the code can use, so they are not
/// facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) kind: ParamKind,
    /// Whether it may be nil when the caller leaves it out: its default is `nil` (`phone = nil`, `phone: nil`).
    pub(crate) optional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamKind {
    /// `a`, or one name of `(a, b)`.
    Required,
    /// `a = 1`.
    Optional,
    /// `*rest`.
    Rest,
    /// `key:` or `key: 1`.
    Keyword,
    /// `**opts`.
    KeywordRest,
    /// `&block`.
    Block,
}

/// The first error prism found in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseError {
    pub(crate) line: u32,
    pub(crate) message: String,
}

/// The facts of `text`, or its first syntax error. A file with any error has no facts, though prism recovers
/// from them: a diagram of half a file would look whole.
///
/// # Errors
///
/// The first syntax error prism reports.
pub(crate) fn read(text: &str) -> Result<FileFacts, ParseError> {
    let result = ruby_prism::parse(text.as_bytes());
    if let Some(e) = result.errors().next() {
        let message = String::from_utf8_lossy(e.message()).into_owned();
        return Err(ParseError { line: line_of(e.location().start_line()), message });
    }
    let mut reader = Reader::default();
    reader.visit(&result.node());
    Ok(FileFacts {
        methods: reader.methods,
        owners: reader.opened,
        fields: reader.fields,
        attrs: reader.attrs,
        associations: reader.associations,
        links: reader.links,
        callbacks: reader.callbacks,
        globals: reader.globals,
        global_aliases: reader.global_aliases,
        values: reader.values,
    })
}

/// A symbol's or string's text (`:show`, `"show"`).
fn name(node: &Node<'_>) -> Option<String> {
    let bytes = node.as_symbol_node().map(|s| s.unescaped().to_vec()).or_else(|| node.as_string_node().map(|s| s.unescaped().to_vec()))?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The model Rails names an association `name` for: singular when `many` (`singular`), then camel-cased, a `/` a
/// `::` (`author_profiles` is `AuthorProfile`).
fn model_named(name: &str, many: bool) -> String {
    let singular = if many { singular(name) } else { name.to_owned() };
    let camel = |part: &str| -> String {
        part.split('_')
            .map(|w| {
                let mut cs = w.chars();
                cs.next().map(|f| f.to_uppercase().chain(cs).collect::<String>()).unwrap_or_default()
            })
            .collect()
    };
    singular.split('/').map(camel).collect::<Vec<_>>().join("::")
}

/// What may come before a singular rule's ending.
#[derive(Clone, Copy)]
enum Before {
    Any,
    /// The ending is the whole word (Rails' `^`).
    Nothing,
    /// A character not among these, and not the word's start.
    NotOneOf(&'static str),
}

/// Words Active Support's inflections give no singular of their own.
const UNCOUNTABLE: [&str; 10] = ["equipment", "information", "rice", "money", "species", "series", "fish", "sheep", "jeans", "police"];

/// Active Support's irregular plurals, matched as endings (`sales_people`).
const IRREGULAR: [(&str, &str); 6] =
    [("people", "person"), ("men", "man"), ("children", "child"), ("sexes", "sex"), ("moves", "move"), ("zombies", "zombie")];

/// Active Support's default singular rules as endings, the last it defines first, as Rails tries them: the ending,
/// what replaces it, and what may come before it.
const SINGULARS: [(&str, &str, Before); 58] = [
    ("databases", "database", Before::Any),
    ("quizzes", "quiz", Before::Any),
    ("matrices", "matrix", Before::Any),
    ("vertices", "vertex", Before::Any),
    ("indices", "index", Before::Any),
    ("oxen", "ox", Before::Nothing),
    ("aliases", "alias", Before::Any),
    ("statuses", "status", Before::Any),
    ("alias", "alias", Before::Any),
    ("status", "status", Before::Any),
    ("octopi", "octopus", Before::Any),
    ("viri", "virus", Before::Any),
    ("octopus", "octopus", Before::Any),
    ("virus", "virus", Before::Any),
    ("axes", "axis", Before::Nothing),
    ("axis", "axis", Before::Nothing),
    ("crises", "crisis", Before::Any),
    ("testes", "testis", Before::Any),
    ("crisis", "crisis", Before::Any),
    ("testis", "testis", Before::Any),
    ("shoes", "shoe", Before::Any),
    ("oes", "o", Before::Any),
    ("buses", "bus", Before::Any),
    ("bus", "bus", Before::Any),
    ("mice", "mouse", Before::Nothing),
    ("lice", "louse", Before::Nothing),
    ("xes", "x", Before::Any),
    ("ches", "ch", Before::Any),
    ("sses", "ss", Before::Any),
    ("shes", "sh", Before::Any),
    ("movies", "movie", Before::Any),
    ("series", "series", Before::Any),
    ("quies", "quy", Before::Any),
    ("ies", "y", Before::NotOneOf("aeiouy")),
    ("lves", "lf", Before::Any),
    ("rves", "rf", Before::Any),
    ("tives", "tive", Before::Any),
    ("hives", "hive", Before::Any),
    ("ves", "fe", Before::NotOneOf("f")),
    ("analyses", "analysis", Before::Any),
    ("bases", "basis", Before::Any),
    ("diagnoses", "diagnosis", Before::Any),
    ("parentheses", "parenthesis", Before::Any),
    ("prognoses", "prognosis", Before::Any),
    ("synopses", "synopsis", Before::Any),
    ("theses", "thesis", Before::Any),
    ("analysis", "analysis", Before::Any),
    ("basis", "basis", Before::Any),
    ("diagnosis", "diagnosis", Before::Any),
    ("parenthesis", "parenthesis", Before::Any),
    ("prognosis", "prognosis", Before::Any),
    ("synopsis", "synopsis", Before::Any),
    ("thesis", "thesis", Before::Any),
    ("ta", "tum", Before::Any),
    ("ia", "ium", Before::Any),
    ("news", "news", Before::Any),
    ("ss", "ss", Before::Any),
    ("s", "", Before::Any),
];

/// `word`'s singular by Active Support's default inflections: an uncountable word is itself, an irregular plural's
/// ending its singular's, else the first rule of `SINGULARS` whose ending it has.
fn singular(word: &str) -> String {
    if UNCOUNTABLE.contains(&word) {
        return word.to_owned();
    }
    if let Some((stem, one)) = IRREGULAR.iter().find_map(|(many, one)| word.strip_suffix(many).map(|stem| (stem, one))) {
        return format!("{stem}{one}");
    }
    for (ending, replacement, before) in SINGULARS {
        let Some(stem) = word.strip_suffix(ending) else { continue };
        let fits = match before {
            Before::Any => true,
            Before::Nothing => stem.is_empty(),
            Before::NotOneOf(chars) => stem.chars().last().is_some_and(|c| !chars.contains(c)),
        };
        if fits {
            return format!("{stem}{replacement}");
        }
    }
    word.to_owned()
}

/// A name, or an array of them (`only: [:show, :edit]`).
fn names(node: &Node<'_>) -> Vec<String> {
    node.as_array_node().map_or_else(|| name(node).into_iter().collect(), |a| a.elements().iter().filter_map(|e| name(&e)).collect())
}

/// prism counts lines from 1; a line it cannot have is line 1.
pub(crate) fn line_of(line: i32) -> u32 {
    u32::try_from(line).unwrap_or(1)
}

pub(crate) fn text(id: &ConstantId<'_>) -> String {
    String::from_utf8_lossy(id.as_slice()).into_owned()
}

fn written(node: &Node<'_>) -> String {
    String::from_utf8_lossy(node.location().as_slice()).into_owned()
}

/// A class or module's name as written: its constant path, else the expression's text.
pub(crate) fn constant(node: &Node<'_>) -> String {
    let full = node.as_constant_read_node().map(|n| n.full_name()).or_else(|| node.as_constant_path_node().map(|n| n.full_name()));
    match full {
        // `::X` is written from the top; the reader starts it again there, so the name drops the `::`.
        Some(Ok(bytes)) => String::from_utf8_lossy(bytes.strip_prefix(b"::").unwrap_or(&bytes)).into_owned(),
        _ => written(node),
    }
}

/// Whether a constant path starts at the top (`::A::B`): its leftmost part has no parent.
fn from_the_top(path: &Node<'_>) -> bool {
    let mut part = path.as_constant_path_node();
    while let Some(p) = part {
        match p.parent() {
            None => return true,
            Some(parent) => part = parent.as_constant_path_node(),
        }
    }
    false
}

/// Calls that make a class at run time from a block (`Class.new do … end`): its methods have no owner a fact can
/// name, so the walk will report them.
const CLASS_MAKERS: [(&str, &str); 4] = [("Class", "new"), ("Module", "new"), ("Struct", "new"), ("Data", "define")];

fn makes_a_class(call: &ruby_prism::CallNode<'_>) -> bool {
    let Some(receiver) = call.receiver() else { return false };
    if receiver.as_constant_read_node().is_none() && receiver.as_constant_path_node().is_none() {
        return false;
    }
    let (class, method) = (constant(&receiver), text(&call.name()));
    CLASS_MAKERS.iter().any(|(c, m)| class == *c && method == *m)
}

/// Where the reader is: the owners it is inside, outermost first, and whether it is in a `class << x`.
#[derive(Default)]
struct Reader {
    owners: Vec<Scope>,
    methods: Vec<MethodFact>,
    opened: BTreeSet<String>,
    fields: Vec<FieldNew>,
    attrs: Vec<AttrFact>,
    associations: Vec<AssocFact>,
    links: Vec<LinkFact>,
    callbacks: Vec<CallbackFact>,
    globals: BTreeMap<String, bool>,
    global_aliases: Vec<(String, String)>,
    values: BTreeSet<String>,
    /// The method being read: its owner, and whether it is the owner's own.
    def: Option<(Option<String>, bool)>,
}

struct Scope {
    name: String,
    singleton: bool,
}

impl Reader {
    /// The full name of a constant `name` written in the current scope: its class's or module's, none in a `class <<
    /// x` or at the top.
    fn in_scope(&self, name: &str) -> String {
        match self.owners.last() {
            Some(outer) if !outer.singleton => format!("{}::{name}", outer.name),
            _ => name.to_owned(),
        }
    }

    /// The owner a nested `class`/`module` written as `path` gets: `::X` and paths inside a `class << x` start again.
    fn nested(&self, path: &Node<'_>) -> String {
        let name = constant(path);
        match self.owners.last() {
            Some(outer) if !from_the_top(path) && !outer.singleton => format!("{}::{name}", outer.name),
            _ => name,
        }
    }

    fn within(&mut self, scope: Scope, body: Option<Node<'_>>) {
        if !scope.singleton {
            self.opened.insert(scope.name.clone());
        }
        self.owners.push(scope);
        if let Some(body) = body {
            self.visit(&body);
        }
        self.owners.pop();
    }

    /// `attr_reader :a, :b` and the like, written in a class body: one fact per name. Called in a method, they
    /// make methods only when it runs, so they are not facts.
    fn attr(&mut self, call: &ruby_prism::CallNode<'_>) {
        let (reads, writes) = match call.name().as_slice() {
            b"attr_reader" | b"attr" => (true, false),
            b"attr_writer" => (false, true),
            b"attr_accessor" => (true, true),
            _ => return,
        };
        let Some(scope) = self.owners.last().filter(|_| call.receiver().is_none() && self.def.is_none()) else { return };
        let (owner, singleton) = (scope.name.clone(), scope.singleton);
        let Some(args) = call.arguments() else { return };
        for arg in &args.arguments() {
            let name =
                arg.as_symbol_node().map(|s| s.unescaped().to_vec()).or_else(|| arg.as_string_node().map(|s| s.unescaped().to_vec()));
            if let Some(name) = name {
                let name = String::from_utf8_lossy(&name).into_owned();
                self.attrs.push(AttrFact { owner: owner.clone(), singleton, name, reads, writes });
            }
        }
    }

    /// An association written in a class body (`has_many :comments, class_name: "Note"`, or on `self`), not in a method:
    /// one fact.
    fn association(&mut self, call: &ruby_prism::CallNode<'_>) {
        let many = match call.name().as_slice() {
            b"has_many" | b"has_and_belongs_to_many" => true,
            b"belongs_to" | b"has_one" => false,
            _ => return,
        };
        let on_self = call.receiver().is_none_or(|r| r.as_self_node().is_some());
        let Some(scope) = self.owners.last().filter(|s| !s.singleton && on_self && self.def.is_none()) else {
            return;
        };
        let mut args = call.arguments().into_iter().flat_map(|a| a.arguments().iter());
        let Some(name) = args.next().and_then(|a| a.as_symbol_node().map(|s| String::from_utf8_lossy(s.unescaped()).into_owned())) else {
            return;
        };
        let mut class = Some(model_named(&name, many));
        let mut polymorphic = false;
        for hash in args.filter_map(|a| a.as_keyword_hash_node()) {
            for assoc in hash.elements().iter().filter_map(|e| e.as_assoc_node()) {
                match self::name(&assoc.key()).as_deref() {
                    Some("class_name") => class = self::name(&assoc.value()),
                    Some("polymorphic") => polymorphic = assoc.value().as_true_node().is_some(),
                    _ => {}
                }
            }
        }
        if polymorphic {
            class = None;
        }
        self.associations.push(AssocFact { owner: scope.name.clone(), name, class, many });
    }

    /// A Rails callback written in a class or module body, or in a block there (a concern's `included do`), not in a
    /// method: one fact, with its methods, its block and its options.
    fn callback(&mut self, call: &ruby_prism::CallNode<'_>) {
        let Some(scope) = self.owners.last().filter(|s| !s.singleton && call.receiver().is_none() && self.def.is_none()) else {
            return;
        };
        let written = text(&call.name());
        let (skip, rest) = written.strip_prefix("skip_").map_or((false, written.as_str()), |r| (true, r));
        let (prepend, hook) =
            rest.strip_prefix("prepend_").map_or_else(|| (false, rest.strip_prefix("append_").unwrap_or(rest)), |h| (true, h));
        if !HOOKS.iter().any(|(h, _)| *h == hook) {
            return;
        }
        let mut fact = CallbackFact {
            owner: scope.name.clone(),
            hook: hook.to_owned(),
            skip,
            prepend,
            methods: Vec::new(),
            body: call.block().is_some_and(|b| b.as_block_node().is_some()).then_some(Body::Block),
            only: Vec::new(),
            except: Vec::new(),
            on: Vec::new(),
            tests: Vec::new(),
            unseen_test: false,
            at: call.location().start(),
        };
        for arg in call.arguments().iter().flat_map(|a| a.arguments().iter()) {
            if let Some(hash) = arg.as_keyword_hash_node() {
                for e in &hash.elements() {
                    let Some(assoc) = e.as_assoc_node() else { continue };
                    let names = names(&assoc.value());
                    match name(&assoc.key()).as_deref() {
                        Some("only") => fact.only = names,
                        Some("except") => fact.except = names,
                        Some("on") => fact.on = names,
                        Some("if" | "unless") => {
                            let value = assoc.value();
                            let list: Vec<Node<'_>> = value.as_array_node().map_or_else(|| vec![value], |a| a.elements().iter().collect());
                            for test in &list {
                                if test.as_symbol_node().is_some()
                                    && let Some(n) = name(test)
                                {
                                    let at = test.location();
                                    fact.tests.push(Named { name: n, at: at.start(), line: line_of(at.start_line()) });
                                } else {
                                    fact.unseen_test = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            } else if arg.as_lambda_node().is_some() {
                fact.body = Some(Body::Lambda);
            } else if let Some(n) = name(&arg) {
                let at = arg.location();
                fact.methods.push(Named { name: n, at: at.start(), line: line_of(at.start_line()) });
            }
        }
        if !fact.methods.is_empty() || fact.body.is_some() {
            self.callbacks.push(fact);
        }
    }

    /// `include A, B`, `prepend A`, `extend A` (or `extend self`) in a class or module body. `include A, B` puts `A`
    /// first, as including `B` and then `A` would, so the facts list `B` first.
    fn mixin(&mut self, call: &ruby_prism::CallNode<'_>) {
        if call.receiver().is_some_and(|r| r.as_self_node().is_none()) || self.def.is_some() {
            return;
        }
        let Some(scope) = self.owners.last() else { return };
        let kind = match (call.name().as_slice(), scope.singleton) {
            (b"include", false) => Link::Include,
            (b"prepend", false) => Link::Prepend,
            (b"extend", false) | (b"include", true) => Link::Extend,
            _ => return,
        };
        let owner = scope.name.clone();
        let Some(args) = call.arguments() else { return };
        let args: Vec<_> = args.arguments().iter().collect();
        for arg in args.iter().rev() {
            let written = if arg.as_self_node().is_some() && !scope.singleton {
                // `extend self`: the module's own methods are its instances'.
                format!("::{owner}")
            } else if arg.as_constant_read_node().is_some() || arg.as_constant_path_node().is_some() {
                written(arg)
            } else {
                continue;
            };
            self.links.push(LinkFact { owner: owner.clone(), kind, written, nesting: Some(owner.clone()), at: call.location().start() });
        }
    }

    /// A write of `value` to the field `name`: a fact when `value` is `K.new(…)`. Outside a method, a class
    /// body's fields are the class's own.
    fn field(&mut self, name: String, value: &Node<'_>) {
        if let Held::Object(class) = held(value) {
            self.field_new(name, class);
        }
    }

    /// A field written an object of `class` (`None`: one the facts cannot tell).
    fn field_new(&mut self, name: String, class: Option<String>) {
        let (owner, singleton) = match &self.def {
            Some((owner, singleton)) => (owner.clone(), *singleton),
            None => (self.owners.last().map(|s| s.name.clone()), true),
        };
        let Some(owner) = owner else { return };
        let own = singleton || name.starts_with("@@");
        let scope = Some(owner.clone());
        self.fields.push(FieldNew { owner, own, name, class, scope });
    }

    /// One target of a destructuring, written what it `holds`: a field or global, each of `(a, @b)`, and `*@rest`.
    fn target(&mut self, node: &Node<'_>, holds: Held) {
        if let Some(s) = node.as_splat_node() {
            if let Some(e) = s.expression() {
                self.target(&e, Held::array());
            }
        } else if let Some(m) = node.as_multi_target_node() {
            for t in m.lefts().iter().chain(m.rights().iter()) {
                self.target(&t, Held::Object(None));
            }
            if let Some(rest) = m.rest() {
                self.target(&rest, Held::array());
            }
        } else if let Some(g) = node.as_global_variable_target_node() {
            self.global(text(&g.name()), true, holds);
        } else if let Some(name) =
            node.as_instance_variable_target_node().map(|n| n.name()).or_else(|| node.as_class_variable_target_node().map(|n| n.name()))
            && let Held::Object(class) = holds
        {
            self.field_new(text(&name), class);
        }
    }

    /// The global `name` read, or written: with what it then `holds`, as a field is (`$x = v`, `$x ||= v`), or
    /// nothing the facts follow (`$x += v`, `$x &&= v`, `$x = 1`).
    fn global(&mut self, name: String, writes: bool, holds: Held) {
        if is_rubys_global(&name) {
            return;
        }
        *self.globals.entry(name.clone()).or_default() |= writes;
        let Held::Object(class) = holds else { return };
        // A constant is looked up lexically: from the class or module the write is in.
        let scope = self.owners.iter().rev().find(|s| !s.singleton).map(|s| s.name.clone());
        self.fields.push(FieldNew { owner: String::new(), own: true, name, class, scope });
    }
}

/// Ruby's own global variables, which the interpreter sets or reads: never the code's stores. Punctuation and
/// digit ones (`$!`, `$0`, `$;`) and the `$-w` switches are Ruby's too.
const RUBYS_GLOBALS: [&str; 36] = [
    "$stdout",
    "$stderr",
    "$stdin",
    "$PROGRAM_NAME",
    "$LOAD_PATH",
    "$LOADED_FEATURES",
    "$VERBOSE",
    "$DEBUG",
    "$FILENAME",
    "$SAFE",
    "$KCODE",
    // `require "English"`: long names for the punctuation ones (`$PROCESS_ID` is `$$`).
    "$ERROR_INFO",
    "$ERROR_POSITION",
    "$FS",
    "$FIELD_SEPARATOR",
    "$OFS",
    "$OUTPUT_FIELD_SEPARATOR",
    "$RS",
    "$INPUT_RECORD_SEPARATOR",
    "$ORS",
    "$OUTPUT_RECORD_SEPARATOR",
    "$INPUT_LINE_NUMBER",
    "$NR",
    "$LAST_READ_LINE",
    "$DEFAULT_OUTPUT",
    "$DEFAULT_INPUT",
    "$PID",
    "$PROCESS_ID",
    "$CHILD_STATUS",
    "$LAST_MATCH_INFO",
    "$IGNORECASE",
    "$ARGV",
    "$MATCH",
    "$PREMATCH",
    "$POSTMATCH",
    "$LAST_PAREN_MATCH",
];

/// Whether the global `name` (with its `$`) is one of Ruby's own.
pub(crate) fn is_rubys_global(name: &str) -> bool {
    let first = name.strip_prefix('$').and_then(|n| n.chars().next());
    !first.is_some_and(|c| c.is_alphabetic() || c == '_') || RUBYS_GLOBALS.contains(&name)
}

/// Whether `value` is `nil` or a literal no method of the code's classes is called on.
const fn holds_no_object(value: &Node<'_>) -> bool {
    value.as_nil_node().is_some()
        || value.as_integer_node().is_some()
        || value.as_float_node().is_some()
        || value.as_rational_node().is_some()
        || value.as_imaginary_node().is_some()
        || value.as_symbol_node().is_some()
        || value.as_true_node().is_some()
        || value.as_false_node().is_some()
}

/// The class of the object `value` makes: `K` for `K.new(…)`, Ruby's own for a literal array, hash or string.
pub(crate) fn made_class(value: &Node<'_>) -> Option<String> {
    if value.as_array_node().is_some() {
        return Some("Array".to_owned());
    }
    if value.as_hash_node().is_some() {
        return Some("Hash".to_owned());
    }
    if value.as_string_node().is_some() || value.as_interpolated_string_node().is_some() {
        return Some("String".to_owned());
    }
    let call = value.as_call_node()?;
    let receiver = call.receiver()?;
    let is_constant = receiver.as_constant_read_node().is_some() || receiver.as_constant_path_node().is_some();
    (is_constant && call.name().as_slice() == b"new" && !makes_a_class(&call)).then(|| constant(&receiver))
}

impl<'pr> Visit<'pr> for Reader {
    fn visit_class_node(&mut self, node: &ruby_prism::ClassNode<'pr>) {
        let name = self.nested(&node.constant_path());
        if let Some(superclass) = node.superclass() {
            if superclass.as_constant_read_node().is_some() || superclass.as_constant_path_node().is_some() {
                // The superclass is looked up where the `class` is written, not inside it.
                let nesting = self.owners.last().filter(|s| !s.singleton).map(|s| s.name.clone());
                let at = node.location().start();
                self.links.push(LinkFact { owner: name.clone(), kind: Link::Superclass, written: written(&superclass), nesting, at });
            }
            self.visit(&superclass);
        }
        self.within(Scope { name, singleton: false }, node.body());
    }

    fn visit_module_node(&mut self, node: &ruby_prism::ModuleNode<'pr>) {
        let name = self.nested(&node.constant_path());
        self.within(Scope { name, singleton: false }, node.body());
    }

    fn visit_singleton_class_node(&mut self, node: &ruby_prism::SingletonClassNode<'pr>) {
        let target = node.expression();
        let name = match (target.as_self_node(), self.owners.last()) {
            (Some(_), Some(outer)) => outer.name.clone(),
            (Some(_), None) => "main".to_owned(),
            (None, _) => constant(&target),
        };
        self.within(Scope { name, singleton: true }, node.body());
    }

    fn visit_call_node(&mut self, node: &ruby_prism::CallNode<'pr>) {
        self.attr(node);
        self.association(node);
        self.mixin(node);
        self.callback(node);
        if !makes_a_class(node) {
            ruby_prism::visit_call_node(self, node);
        } else if let Some(args) = node.arguments() {
            // Its arguments (`Class.new(Base)`) are read; its block is the class being made, so it is not.
            self.visit_arguments_node(&args);
        }
    }

    fn visit_def_node(&mut self, node: &ruby_prism::DefNode<'pr>) {
        let current = self.owners.last();
        let (owner, singleton) = match node.receiver() {
            None => (current.map(|s| s.name.clone()), current.is_some_and(|s| s.singleton)),
            // At the top level `self` is `main`, as in `class << self` there.
            Some(r) if r.as_self_node().is_some() => (Some(current.map_or_else(|| "main".to_owned(), |s| s.name.clone())), true),
            Some(r) => (Some(constant(&r)), true),
        };
        let outer = self.def.replace((owner.clone(), singleton));
        self.methods.push(MethodFact {
            owner,
            singleton,
            name: text(&node.name()),
            params: node.parameters().map(|p| params(&p)).unwrap_or_default(),
            line: line_of(node.location().start_line()),
        });
        // A `def` inside a method body defines on the same owner when it runs; the walk sees it there.
        if let Some(body) = node.body() {
            self.visit(&body);
        }
        self.def = outer;
    }

    fn visit_instance_variable_write_node(&mut self, node: &ruby_prism::InstanceVariableWriteNode<'pr>) {
        self.field(text(&node.name()), &node.value());
        ruby_prism::visit_instance_variable_write_node(self, node);
    }

    fn visit_instance_variable_or_write_node(&mut self, node: &ruby_prism::InstanceVariableOrWriteNode<'pr>) {
        self.field(text(&node.name()), &node.value());
        ruby_prism::visit_instance_variable_or_write_node(self, node);
    }

    fn visit_class_variable_write_node(&mut self, node: &ruby_prism::ClassVariableWriteNode<'pr>) {
        self.field(text(&node.name()), &node.value());
        ruby_prism::visit_class_variable_write_node(self, node);
    }

    fn visit_class_variable_or_write_node(&mut self, node: &ruby_prism::ClassVariableOrWriteNode<'pr>) {
        self.field(text(&node.name()), &node.value());
        ruby_prism::visit_class_variable_or_write_node(self, node);
    }

    /// `@a, $b = x, y` writes each field as `@a = x` would, and one past the values `nil`; one of `@a, @b = pair`, or
    /// in parentheses, is given a part of no class the facts can tell, and a `*@rest` an array.
    fn visit_multi_write_node(&mut self, node: &ruby_prism::MultiWriteNode<'pr>) {
        let value = node.value();
        let values: Option<Vec<Node<'_>>> = value.as_array_node().map(|a| a.elements().iter().collect());
        let spread = values.as_ref().is_some_and(|v| v.iter().any(|e| e.as_splat_node().is_some()));
        let class = |i: Option<usize>| match (&values, i) {
            (Some(values), Some(i)) if !spread => values.get(i).map_or(Held::Nothing, held),
            _ => Held::Object(None),
        };
        let lefts: Vec<Node<'_>> = node.lefts().iter().collect();
        let rights: Vec<Node<'_>> = node.rights().iter().collect();
        let given = values.as_ref().map_or(0, Vec::len);
        let from = given.saturating_sub(rights.len()).max(lefts.len());
        for (i, t) in lefts.iter().enumerate() {
            self.target(t, class(Some(i)));
        }
        if let Some(rest) = node.rest() {
            self.target(&rest, Held::array());
        }
        for (j, t) in rights.iter().enumerate() {
            self.target(t, class(values.is_some().then_some(from + j)));
        }
        ruby_prism::visit_multi_write_node(self, node);
    }

    fn visit_constant_write_node(&mut self, node: &ruby_prism::ConstantWriteNode<'pr>) {
        self.values.insert(self.in_scope(&text(&node.name())));
        ruby_prism::visit_constant_write_node(self, node);
    }

    fn visit_constant_or_write_node(&mut self, node: &ruby_prism::ConstantOrWriteNode<'pr>) {
        self.values.insert(self.in_scope(&text(&node.name())));
        ruby_prism::visit_constant_or_write_node(self, node);
    }

    fn visit_constant_path_write_node(&mut self, node: &ruby_prism::ConstantPathWriteNode<'pr>) {
        self.values.insert(self.nested(&node.target().as_node()));
        ruby_prism::visit_constant_path_write_node(self, node);
    }

    fn visit_constant_path_or_write_node(&mut self, node: &ruby_prism::ConstantPathOrWriteNode<'pr>) {
        self.values.insert(self.nested(&node.target().as_node()));
        ruby_prism::visit_constant_path_or_write_node(self, node);
    }

    fn visit_global_variable_read_node(&mut self, node: &ruby_prism::GlobalVariableReadNode<'pr>) {
        self.global(text(&node.name()), false, Held::Nothing);
    }

    fn visit_alias_global_variable_node(&mut self, node: &ruby_prism::AliasGlobalVariableNode<'pr>) {
        // `alias $new $&` names a match, not a variable: no store either way.
        let name = |n: Node<'_>| n.as_global_variable_read_node().map(|g| text(&g.name()));
        if let (Some(new), Some(old)) = (name(node.new_name()), name(node.old_name())) {
            self.global_aliases.push((new, old));
        }
    }

    fn visit_global_variable_write_node(&mut self, node: &ruby_prism::GlobalVariableWriteNode<'pr>) {
        self.global(text(&node.name()), true, held(&node.value()));
        ruby_prism::visit_global_variable_write_node(self, node);
    }

    fn visit_global_variable_or_write_node(&mut self, node: &ruby_prism::GlobalVariableOrWriteNode<'pr>) {
        self.global(text(&node.name()), true, held(&node.value()));
        ruby_prism::visit_global_variable_or_write_node(self, node);
    }

    fn visit_global_variable_and_write_node(&mut self, node: &ruby_prism::GlobalVariableAndWriteNode<'pr>) {
        self.global(text(&node.name()), true, Held::Nothing);
        ruby_prism::visit_global_variable_and_write_node(self, node);
    }

    fn visit_global_variable_operator_write_node(&mut self, node: &ruby_prism::GlobalVariableOperatorWriteNode<'pr>) {
        self.global(text(&node.name()), true, Held::Nothing);
        ruby_prism::visit_global_variable_operator_write_node(self, node);
    }
}

/// What a write gives a field, as the facts see it: an object, of the class `FieldNew` holds (`None`: one the facts
/// cannot tell), or nothing they follow (`nil`, literal numbers and symbols, `+=`).
enum Held {
    Object(Option<String>),
    Nothing,
}

impl Held {
    /// The new array a `*rest` holds.
    fn array() -> Self {
        Self::Object(Some("Array".to_owned()))
    }
}

/// What writing `value` gives a field.
fn held(value: &Node<'_>) -> Held {
    let class = made_class(value);
    if class.is_none() && holds_no_object(value) { Held::Nothing } else { Held::Object(class) }
}

/// Whether a default value is `nil`.
const fn is_nil(value: &Node<'_>) -> bool {
    value.as_nil_node().is_some()
}

/// The named parameters of a `def` or a block, in the order they are written.
pub(crate) fn params(p: &ParametersNode<'_>) -> Vec<Param> {
    let mut out = Vec::new();
    for n in &p.requireds() {
        required(&n, &mut out);
    }
    for n in &p.optionals() {
        if let Some(o) = n.as_optional_parameter_node() {
            out.push(Param { name: text(&o.name()), kind: ParamKind::Optional, optional: is_nil(&o.value()) });
        }
    }
    if let Some(r) = p.rest().and_then(|r| r.as_rest_parameter_node()).and_then(|r| r.name()) {
        out.push(Param { name: text(&r), kind: ParamKind::Rest, optional: false });
    }
    for n in &p.posts() {
        required(&n, &mut out);
    }
    for n in &p.keywords() {
        let name = n
            .as_required_keyword_parameter_node()
            .map(|k| (k.name(), false))
            .or_else(|| n.as_optional_keyword_parameter_node().map(|k| (k.name(), is_nil(&k.value()))));
        if let Some((name, optional)) = name {
            out.push(Param { name: text(&name), kind: ParamKind::Keyword, optional });
        }
    }
    if let Some(r) = p.keyword_rest().and_then(|r| r.as_keyword_rest_parameter_node()).and_then(|r| r.name()) {
        out.push(Param { name: text(&r), kind: ParamKind::KeywordRest, optional: false });
    }
    if let Some(b) = p.block().and_then(|b| b.as_block_parameter_node()).and_then(|b| b.name()) {
        out.push(Param { name: text(&b), kind: ParamKind::Block, optional: false });
    }
    out
}

/// A required parameter, or each name of a destructured one (`(a, (b, *c))`).
fn required(n: &Node<'_>, out: &mut Vec<Param>) {
    if let Some(r) = n.as_required_parameter_node() {
        out.push(Param { name: text(&r.name()), kind: ParamKind::Required, optional: false });
    } else if let Some(m) = n.as_multi_target_node() {
        for inner in &m.lefts() {
            required(&inner, out);
        }
        if let Some(r) = m.rest().and_then(|r| r.as_splat_node()).and_then(|s| s.expression()) {
            required(&r, out);
        }
        for inner in &m.rights() {
            required(&inner, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> Vec<String> {
        read(text).unwrap().methods.iter().map(MethodFact::local_id).collect()
    }

    #[test]
    fn methods_are_named_by_their_owners_constant_path() {
        let src = "def helper; end\nmodule Admin\n  class User < Base\n    def save; end\n    class Role\n      def grant; end\n    end\n  end\nend\nclass Admin::Audit\n  def log; end\n  class ::Top\n    def up; end\n  end\nend\n";
        assert_eq!(ids(src), ["helper", "Admin::User#save", "Admin::User::Role#grant", "Admin::Audit#log", "Top#up"]);
    }

    #[test]
    fn singleton_methods_belong_to_the_owner_itself() {
        let src = "class User\n  def self.find(id); end\n  class << self\n    def create(attrs); end\n  end\n  def name; end\nend\ndef Config.load; end\nclass << Registry\n  def add(x); end\nend\n";
        assert_eq!(ids(src), ["User.find", "User.create", "User#name", "Config.load", "Registry.add"]);
    }

    #[test]
    fn a_path_from_the_top_starts_again_however_long() {
        let src = "module Admin\n  class ::Top::User\n    def save; end\n  end\nend\n";
        assert_eq!(ids(src), ["Top::User#save"]);
    }

    #[test]
    fn top_level_singleton_methods_belong_to_main_written_either_way() {
        let src = "def load; end\ndef self.load; end\nclass << self\n  def save; end\nend\n";
        assert_eq!(ids(src), ["load", "main.load", "main.save"]);
    }

    #[test]
    fn methods_of_classes_made_at_run_time_are_not_facts() {
        let src = "class Host\n  Generated = Class.new(Base) do\n    def call(other); end\n  end\n  Point = Struct.new(:x) do\n    def norm; end\n  end\n  Mod = Module.new { def helper; end }\n  Pair = Data.define(:a) do\n    def swap; end\n  end\n  def call; end\nend\n";
        assert_eq!(ids(src), ["Host#call"]);
    }

    #[test]
    fn methods_in_other_blocks_stay_the_owners() {
        let src = "module Trackable\n  included do\n    def track; end\n  end\nend\n";
        assert_eq!(ids(src), ["Trackable#track"]);
    }

    #[test]
    fn reopened_classes_and_lines() {
        let f = read("class A\n  def x; end\nend\n\nclass A\n  def x; end\nend\n").unwrap();
        let lines: Vec<(String, u32)> = f.methods.iter().map(|m| (m.local_id(), m.line)).collect();
        assert_eq!(lines, [("A#x".to_owned(), 2), ("A#x".to_owned(), 6)]);
    }

    #[test]
    fn parameters_of_every_kind_with_names() {
        use ParamKind::{Block, Keyword, KeywordRest, Optional, Required, Rest};
        let f = read(
            "def m(a, (b, c), d = 1, *rest, e, key:, opt: 2, **opts, &blk); end\ndef anon(*, **, &); end\ndef fwd(...) = other(...)\n",
        )
        .unwrap();
        let [m, anon, fwd] = f.methods.as_slice() else { panic!("{f:?}") };
        let got: Vec<(&str, ParamKind)> = m.params.iter().map(|p| (p.name.as_str(), p.kind)).collect();
        assert_eq!(
            got,
            [
                ("a", Required),
                ("b", Required),
                ("c", Required),
                ("d", Optional),
                ("rest", Rest),
                ("e", Required),
                ("key", Keyword),
                ("opt", Keyword),
                ("opts", KeywordRest),
                ("blk", Block),
            ]
        );
        assert!(anon.params.is_empty() && fwd.params.is_empty());
    }

    #[test]
    fn a_nil_default_makes_a_parameter_optional() {
        let f = read("def m(a, b = nil, c = 1, d: nil, e: 2, f:); end\n").unwrap();
        let optional: Vec<(&str, bool)> = f.methods[0].params.iter().map(|p| (p.name.as_str(), p.optional)).collect();
        assert_eq!(optional, [("a", false), ("b", true), ("c", false), ("d", true), ("e", false), ("f", false)]);
    }

    #[test]
    fn the_classes_and_modules_a_file_opens() {
        let f = read("module Admin\n  class User; end\n  class << self\n    def x; end\n  end\nend\nclass ::Top; end\n").unwrap();
        assert_eq!(f.owners.into_iter().collect::<Vec<_>>(), ["Admin", "Admin::User", "Top"]);
    }

    #[test]
    fn fields_written_with_a_new_object() {
        let f = read(
            "class Service\n  @z = Z.new\n  def initialize\n    @client = Client.new(1)\n    @@pool = Pool.new\n    @w = make\n    \
             @v = Class.new\n  end\n\n  def cache\n    @cache ||= Cache.new\n  end\n\n  def self.load\n    @y = Y::Z.new\n  end\nend\n\
             @top = Top.new\n",
        )
        .unwrap();
        let got: Vec<(&str, bool, &str, &str)> =
            f.fields.iter().filter_map(|w| Some((w.owner.as_str(), w.own, w.name.as_str(), w.class.as_deref()?))).collect();
        assert_eq!(
            got,
            [
                ("Service", true, "@z", "Z"),
                ("Service", false, "@client", "Client"),
                ("Service", true, "@@pool", "Pool"),
                ("Service", false, "@cache", "Cache"),
                ("Service", true, "@y", "Y::Z"),
            ]
        );
    }

    #[test]
    fn the_code_s_globals_and_whether_a_file_writes_them() {
        let f = read(
            "module App\n  $repo = Repo.new\n  def self.go\n    $count += 1\n    $seen &&= 1\n    [$level, $stdout, $0, $-w, $!]\n  end\nend\n",
        )
        .unwrap();
        let globals: Vec<(&str, bool)> = f.globals.iter().map(|(n, w)| (n.as_str(), *w)).collect();
        assert_eq!(globals, [("$count", true), ("$level", false), ("$repo", true), ("$seen", true)]);
        let [w] = f.fields.as_slice() else { panic!("{:?}", f.fields) };
        assert_eq!((w.owner.as_str(), w.own, w.name.as_str()), ("", true, "$repo"));
        assert_eq!((w.class.as_deref(), w.scope.as_deref()), (Some("Repo"), Some("App")));
    }

    #[test]
    fn a_global_given_a_parameter_is_a_write_of_no_class_and_an_alias_names_its_global() {
        let f = read("alias $new $old\nalias $out $stdout\n\ndef set(repo)\n  $repo = repo\nend\n").unwrap();
        let got: Vec<(&str, Option<&str>)> = f.fields.iter().map(|w| (w.name.as_str(), w.class.as_deref())).collect();
        assert_eq!(got, [("$repo", None)]);
        let aliases: Vec<(&str, &str)> = f.global_aliases.iter().map(|(n, o)| (n.as_str(), o.as_str())).collect();
        assert_eq!(aliases, [("$new", "$old"), ("$out", "$stdout")]);
    }

    #[test]
    fn fields_written_with_a_literal_collection_hold_ruby_s_own_class() {
        let f = read("class Cart\n  def initialize\n    @items = []\n    @index = {}\n    @note = \"\"\n    @n = 1\n  end\nend\n").unwrap();
        let got: Vec<(&str, Option<&str>)> = f.fields.iter().map(|w| (w.name.as_str(), w.class.as_deref())).collect();
        assert_eq!(got, [("@items", Some("Array")), ("@index", Some("Hash")), ("@note", Some("String"))]);
    }

    #[test]
    fn fields_written_from_a_value_of_no_known_class_are_facts_with_no_class() {
        let f = read(
            "class App\n  def initialize(out)\n    @out = out\n    @made = build\n    @none = nil\n    @n = 1\n    @k = :k\n  end\nend\n",
        )
        .unwrap();
        let got: Vec<(&str, Option<&str>)> = f.fields.iter().map(|w| (w.name.as_str(), w.class.as_deref())).collect();
        assert_eq!(got, [("@out", None), ("@made", None)]);
    }

    #[test]
    fn associations_name_their_models() {
        let f = read(
            "class Story < ApplicationRecord\n  has_many :comments\n  has_many :replies, class_name: \"Admin::Comment\"\n  \
             has_many :categories, through: :taggings\n  has_and_belongs_to_many :boxes\n  belongs_to :user\n  \
             belongs_to :author_profile, optional: true\n  has_one :cover\n  belongs_to :target, polymorphic: true\n  self.has_many :tags\n  \
             Other.has_many :not_ours\n\n  def build\n    has_many :not_a_fact\n  end\nend\n",
        )
        .unwrap();
        let got: Vec<(&str, &str, Option<&str>, bool)> =
            f.associations.iter().map(|a| (a.owner.as_str(), a.name.as_str(), a.class.as_deref(), a.many)).collect();
        assert_eq!(
            got,
            [
                ("Story", "comments", Some("Comment"), true),
                ("Story", "replies", Some("Admin::Comment"), true),
                ("Story", "categories", Some("Category"), true),
                ("Story", "boxes", Some("Box"), true),
                ("Story", "user", Some("User"), false),
                ("Story", "author_profile", Some("AuthorProfile"), false),
                ("Story", "cover", Some("Cover"), false),
                ("Story", "target", None, false),
                ("Story", "tags", Some("Tag"), true),
            ]
        );
    }

    // Rails' default singular rules, irregulars and uncountables, for a `has_many`; a singular association is only
    // camel-cased.
    #[test]
    fn associations_name_models_as_rails_inflects() {
        let words = [
            ("movies", "Movie"),
            ("quizzes", "Quiz"),
            ("statuses", "Status"),
            ("buses", "Bus"),
            ("people", "Person"),
            ("sales_people", "SalesPerson"),
            ("children", "Child"),
            ("wolves", "Wolf"),
            ("knives", "Knife"),
            ("natives", "Native"),
            ("data", "Datum"),
            ("fish", "Fish"),
            ("series", "Series"),
            ("heroes", "Hero"),
            ("matrices", "Matrix"),
            ("indices", "Index"),
            ("analyses", "Analysis"),
            ("analysis", "Analysis"),
            ("basis", "Basis"),
            ("diagnosis", "Diagnosis"),
            ("theses", "Thesis"),
            ("databases", "Database"),
            ("addresses", "Address"),
            ("news", "News"),
            ("categories", "Category"),
            ("boxes", "Box"),
            ("comments", "Comment"),
        ];
        for (plural, model) in words {
            assert_eq!(model_named(plural, true), model, "{plural}");
        }
        assert_eq!(model_named("status", false), "Status");
    }

    // `polymorphic: true` names no model, whichever of its options comes first.
    #[test]
    fn a_polymorphic_association_names_no_model_in_any_order() {
        let f = read(
            "class Story < ApplicationRecord\n  belongs_to :a, polymorphic: true, class_name: \"Comment\"\n  \
             belongs_to :b, class_name: \"Comment\", polymorphic: true\nend\n",
        )
        .unwrap();
        let got: Vec<Option<&str>> = f.associations.iter().map(|a| a.class.as_deref()).collect();
        assert_eq!(got, [None, None]);
    }

    #[test]
    fn attrs_name_fields_read_and_written() {
        let f = read(
            "class Cart\n  attr_reader :items, \"size\"\n  private attr_writer :note\n  attr_accessor :total\n  attr :old\n  \
             class << self\n    attr_accessor :path\n  end\n\n  def build\n    attr_reader :not_a_fact\n  end\nend\n\
             attr_reader :top\n",
        )
        .unwrap();
        let got: Vec<(&str, bool, &str, bool, bool)> =
            f.attrs.iter().map(|a| (a.owner.as_str(), a.singleton, a.name.as_str(), a.reads, a.writes)).collect();
        assert_eq!(
            got,
            [
                ("Cart", false, "items", true, false),
                ("Cart", false, "size", true, false),
                ("Cart", false, "note", false, true),
                ("Cart", false, "total", true, true),
                ("Cart", false, "old", true, false),
                ("Cart", true, "path", true, true),
            ]
        );
    }

    #[test]
    fn current_syntax_reads() {
        // `it` (3.4), anonymous argument forwarding (3.2), endless methods (3.0): the reason for prism.
        let f = read("def double(xs) = xs.map { it * 2 }\ndef pass(*, **) = other(*, **)\n").unwrap();
        assert_eq!(f.methods.len(), 2);
    }

    #[test]
    fn a_syntax_error_is_the_first_one_with_its_line() {
        let e = read("class A\n  def ok; end\n  def broken(\nend\n").unwrap_err();
        assert!(e.line >= 3, "{e:?}");
        assert!(!e.message.is_empty());
    }

    // Rails callbacks in class bodies and a concern's `included` block: their methods, block or lambda and options,
    // each method with where it is named. One in a method or on a receiver is no fact.
    #[test]
    fn callbacks_in_class_bodies_and_included_blocks_are_facts() {
        let src = "module Auth\n  included do\n    before_action :login\n  end\nend\nclass PostsController < Base\n  prepend_before_action :find, only: [:show, :edit]\n  skip_after_action :cache, except: :index\n  before_action do\n    @page = 1\n  end\n  before_action -> { x }\n  def show\n    before_action :nope\n  end\nend\nclass Story < Base\n  after_commit :sync, :notify, on: [:create, :update]\n  self.after_save :not_this\nend\n";
        let f = read(src).unwrap();
        let got: Vec<String> = f
            .callbacks
            .iter()
            .map(|c| {
                let methods: Vec<String> = c.methods.iter().map(|m| format!("{}@{}", m.name, m.line)).collect();
                let line = src.get(..usize::try_from(c.at).unwrap()).map_or(0, |b| b.lines().count() + usize::from(b.ends_with('\n')));
                format!(
                    "{}:{line} {} skip={} prepend={} body={:?} {methods:?} only={:?} except={:?} on={:?}",
                    c.owner, c.hook, c.skip, c.prepend, c.body, c.only, c.except, c.on
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                "Auth:3 before_action skip=false prepend=false body=None [\"login@3\"] only=[] except=[] on=[]",
                "PostsController:7 before_action skip=false prepend=true body=None [\"find@7\"] only=[\"show\", \"edit\"] except=[] on=[]",
                "PostsController:8 after_action skip=true prepend=false body=None [\"cache@8\"] only=[] except=[\"index\"] on=[]",
                "PostsController:9 before_action skip=false prepend=false body=Some(Block) [] only=[] except=[] on=[]",
                "PostsController:12 before_action skip=false prepend=false body=Some(Lambda) [] only=[] except=[] on=[]",
                "Story:18 after_commit skip=false prepend=false body=None [\"sync@18\", \"notify@18\"] only=[] except=[] on=[\"create\", \"update\"]",
            ]
        );
    }
}
