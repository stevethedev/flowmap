//! The walk through a use case (Rules 1, 2 and 4). From the entry method, each call that reaches a method of
//! the code is an exchange and is entered with its parameters bound to what the caller gave. Each value keeps
//! the datum it came from, named by its first binding, and each box's own names for it are recorded. A hash
//! read bound to a name (`items = order.fetch(:items)`) and a block's parameter make parts; an inline read is
//! its parent. A call that leaves the code makes its result from what it is given (Rule 1.6) and runs the block
//! it is given with an element of its receiver (Rule 1.17). Instance and class variables are the class's
//! fields, one store each (Rule 3): reading one gets its datum, writing one updates it, and what `initialize`
//! writes sets the object up (Rule 3.8). A call that leaves the code is looked up in the catalog by the outside
//! constant it is made on, or the outside classes its class comes from (`ActiveRecord` / `Base.find`): an actor
//! answers it, a sink takes its payload, or it is listed for a person to teach (Rules 1.6, 6.3, 6.7, 6.8). Nothing
//! runs: the syntax tree is read.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use flowmap_model::catalog::{Catalog, Hit, Sink, module_is};
use flowmap_model::model::{D, Datum, Exchange, Parts};
use flowmap_model::system::kebab_name;
use flowmap_model::unknown::{UnknownCall, one_line, widen};
use ruby_prism::{ArgumentsNode, BlockNode, CallNode, DefNode, Location, Node, ParseResult, Visit};

use crate::facts::{self, MethodFact, Named, ParamKind, constant, line_of, text};
use crate::links::Objects;
use crate::resolve::{Association, AttrCall, Callee, Found, Hooked, Index, Made};

/// Calls deeper than this are cut off with a `depth-limit` gap (Rule 9), until walks are summarized (Rule 5.1).
const MAX_DEPTH: usize = 24;

/// At most this many method bodies are walked for one use case: without summaries a method is walked once for
/// each call path that reaches it.
const MAX_WALKS: usize = 20_000;

/// Methods of Ruby's core classes that hand back the value they are called on, the same datum (Rule 2.1).
/// Methods of Ruby's own arrays, hashes, sets and strings that change what they are called on (Rule 5.2). Not every
/// `!` method: `save!` and `update!` are a model's, not a change to the value the field holds.
const MUTATORS: [&str; 52] = [
    "<<",
    "[]=",
    "add",
    "add?",
    "append",
    "capitalize!",
    "chomp!",
    "chop!",
    "clear",
    "collect!",
    "compact!",
    "compare_by_identity",
    "concat",
    "delete",
    "delete?",
    "delete_at",
    "delete_if",
    "downcase!",
    "fill",
    "filter!",
    "flatten!",
    "gsub!",
    "insert",
    "keep_if",
    "lstrip!",
    "map!",
    "merge!",
    "pop",
    "prepend",
    "push",
    "reject!",
    "replace",
    "reverse!",
    "rotate!",
    "rstrip!",
    "select!",
    "shift",
    "shuffle!",
    "slice!",
    "sort!",
    "sort_by!",
    "squeeze!",
    "store",
    "strip!",
    "sub!",
    "subtract",
    "swapcase!",
    "transform_keys!",
    "transform_values!",
    "uniq!",
    "unshift",
    "upcase!",
];

/// Mutators that hand back what their receiver held: called on a field, they read it too.
const TAKERS: [&str; 5] = ["delete", "delete_at", "pop", "shift", "slice!"];

/// Mutators that hand back their receiver, so the next call in a chain (`@items << a << b`) changes it too.
const CHAINS: [&str; 6] = ["<<", "append", "concat", "prepend", "push", "unshift"];

/// Whether the method `name` of Ruby's own types changes its receiver.
fn mutates(name: &str) -> bool {
    MUTATORS.contains(&name)
}

/// Active Record's queries of a model's own that hand back a relation, the model's records to come, not a record: a
/// call on one is the class's own (a scope, another query), and a block run over it is yielded the model's records.
const RELATIONS: [&str; 2] = ["all", "where"];

/// Ruby's own methods that run their block over a relation's records (`Order.where(…).each { |o| … }`), and what
/// they hand back: an Array of what the block gave (`map`), one record (`find`), an Array of the records kept
/// (`select`), or the relation (`each`).
const OVER: [(&str, Over); 11] = [
    ("collect", Over::Block),
    ("detect", Over::Record),
    ("each", Over::Relation),
    ("each_with_index", Over::Relation),
    ("filter", Over::Kept),
    ("filter_map", Over::Block),
    ("find", Over::Record),
    ("flat_map", Over::Block),
    ("map", Over::Block),
    ("reject", Over::Kept),
    ("select", Over::Kept),
];

/// What a method run over a relation's records hands back.
#[derive(Clone, Copy)]
enum Over {
    Block,
    Kept,
    Record,
    Relation,
}

/// Ruby's own methods that hand back their receiver: what they give is the same datum (Rule 2).
const SAME: [&str; 6] = ["each", "each_pair", "each_with_index", "freeze", "itself", "tap"];

/// Ruby's own classes a literal, or a field the facts see written from one, is of (`core_class`, facts.rs), with
/// `Set`.
const RUBY_CLASSES: [&str; 12] =
    ["Array", "Complex", "FalseClass", "Float", "Hash", "Integer", "Rational", "Regexp", "Set", "String", "Symbol", "TrueClass"];

/// Ruby's own methods that copy their receiver: the copy is a datum the box makes, so changing it changes no
/// original (Rule 5.3).
const COPIES: [&str; 2] = ["clone", "dup"];

/// Outside constants whose calls are Ruby's own or its standard library's: one no catalog entry covers is not listed
/// for a person to teach.
const STANDARD: [&str; 30] = [
    "Array",
    "BasicObject",
    "Class",
    "Comparable",
    "Date",
    "DateTime",
    "Dir",
    "Encoding",
    "Enumerable",
    "Enumerator",
    "File",
    "FileUtils",
    "Float",
    "Hash",
    "IO",
    "Integer",
    "JSON",
    "Kernel",
    "Marshal",
    "Math",
    "Module",
    "Object",
    "Pathname",
    "Process",
    "Random",
    "Range",
    "Set",
    "String",
    "Struct",
    "Time",
];

/// What an expression evaluates to: its data, the class of the object when the walk knows it, for a hash
/// literal what each key holds, and, for an outside constant or what a call on one handed back, the path the
/// catalog keys its calls by (`["Net", "HTTP"]`).
#[derive(Clone, Debug, Default)]
struct Value {
    data: BTreeSet<D>,
    class: Option<String>,
    fields: BTreeMap<String, Self>,
    path: Option<Vec<String>>,
    /// The code's class itself, which a fluent call of the class's own hands back (`ReceiptJob.set(wait: 5)`), so a
    /// call on it is the class's own too.
    itself: Option<String>,
}

impl Value {
    fn of(d: D) -> Self {
        Self { data: BTreeSet::from([d]), ..Self::default() }
    }

    /// Either this or `other`: the data of both, the class both agree on, and the class itself both are, or the one
    /// an empty side leaves to the other (what a method returns starts empty).
    fn or(mut self, other: Self) -> Self {
        let empty = |v: &Self| v.data.is_empty() && v.itself.is_none();
        self.itself = match (self.itself.take(), other.itself.clone()) {
            (a, b) if a == b => a,
            (Some(a), None) if empty(&other) => Some(a),
            (None, Some(b)) if empty(&self) => Some(b),
            _ => None,
        };
        self.data.extend(other.data);
        if self.class != other.class {
            self.class = self.class.or(other.class);
        }
        if self.path != other.path {
            self.path = self.path.or(other.path);
        }
        for (k, v) in other.fields {
            let merged = match self.fields.remove(&k) {
                Some(mine) => mine.or(v),
                None => v,
            };
            self.fields.insert(k, merged);
        }
        self
    }
}

/// What a call hands over: values in order, the keywords (`save(doc, tag: "x")`) and whether a block comes with it.
#[derive(Clone, Debug, Default)]
struct Args {
    positional: Vec<Value>,
    keywords: Option<Value>,
}

impl Args {
    fn data(&self) -> impl Iterator<Item = D> + '_ {
        self.positional.iter().chain(&self.keywords).flat_map(|v| v.data.iter().copied())
    }
}

/// The files of a use case, each parsed the first time the walk enters it.
pub(crate) struct Sources<'t> {
    files: BTreeMap<&'t str, (&'t str, OnceCell<ParseResult<'t>>)>,
}

impl<'t> Sources<'t> {
    pub(crate) fn new(files: impl Iterator<Item = (&'t str, &'t str)>) -> Self {
        Self { files: files.map(|(rel, text)| (rel, (text, OnceCell::new()))).collect() }
    }

    fn parsed(&self, file: &str) -> Option<&ParseResult<'t>> {
        let (text, cell) = self.files.get(file)?;
        Some(cell.get_or_init(|| ruby_prism::parse(text.as_bytes())))
    }
}

/// One method running: its box, the class it is defined in (where constants and class variables are looked up),
/// the class `self` is or is an object of (`me`: a subclass's, for an inherited method), whether `self` is that
/// class itself, what `self` holds, its locals and what its `return`s hand back.
#[derive(Default)]
struct Frame<'a> {
    id: String,
    file: &'a str,
    owner: Option<String>,
    me: Option<String>,
    singleton: bool,
    /// Its name and whether it is defined on its owner itself (`def self.x`), for finding what `super` reaches.
    def: (String, bool),
    /// Its named parameters, which a bare `super` hands on as they now are.
    params: &'a [facts::Param],
    this: Value,
    env: BTreeMap<String, Value>,
    returned: Value,
    /// An `initialize`: its writes to its own fields set the new object up (Rule 3.8).
    init: bool,
    /// What the box has as itself: what it was given and got back (Rule 4.1).
    inset: BTreeSet<D>,
    /// What it changed in place of data it did not make, and from what (Rule 5.2).
    updated: Updated,
    /// What it, or a call below it, delivered to the use case's actor (Rule 6.3).
    delivered: BTreeSet<D>,
    /// The instance fields' data the box read, each with whether every read was of its own object's field.
    held: BTreeMap<D, bool>,
    /// Which walk of a body this is: each run of a method, so each `new`'s `initialize`, has its own.
    run: usize,
    /// The block the method was given, which `yield` runs.
    block: Given,
    /// The name of its `&block` parameter, if it has one: `block.call` runs the block too.
    block_name: Option<String>,
    /// Whether it has sent the use case's actor a response on every path (`render`, `redirect_to`, `head`, `raise`).
    sent: Sent,
    /// Whether it, or a call below it, read the request's `params`: the box that calls it hands them to it.
    request: bool,
}

/// Whether every path through a body so far sends a response (`now`: true too where no path reaches, after a
/// `return` or `raise`), whether some `return` left before one was sent (`escaped`), whether some `raise
/// ActiveRecord::Rollback` did (`rolled`: the transaction it leaves swallows it, so that path sends nothing), and
/// whether some `next` or `break` left the running block before one was (`left`).
#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a path fact of its own scope: the body, the method, a transaction, a block"
)]
struct Sent {
    now: bool,
    escaped: bool,
    rolled: bool,
    left: bool,
}

impl Sent {
    /// Whether the body sends on every path out of it.
    const fn always(self) -> bool {
        self.now && !self.escaped && !self.rolled
    }
}

/// Outside methods that always run their block once, where it is written: what it sends is sent on that path.
const ONCE: [&str; 6] = ["synchronize", "tap", "then", "transaction", "with_lock", "yield_self"];

/// Those of `ONCE` that run their block in a transaction, which swallows `ActiveRecord::Rollback`.
const IN_TRANSACTION: [&str; 2] = ["transaction", "with_lock"];

/// The exception classes a `rescue` names that catch `ActiveRecord::Rollback` (a bare `rescue` is `StandardError`).
const CATCH_ROLLBACK: [&str; 4] = ["ActiveRecord::ActiveRecordError", "ActiveRecord::Rollback", "Exception", "StandardError"];

/// What a running rescue caught: a rollback its body raised, with the name it binds it to (`=> e`), or something
/// else.
enum Caught {
    Rollback(Option<Vec<u8>>),
    Other,
}

/// The block a running method was given: none, one the walk holds (`Walk::blocks`), or one it cannot see (the
/// entry's, given by the actor, or `&:name`).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Given {
    #[default]
    None,
    Lent(usize),
    Unseen,
}

/// What a call hands the method it reaches as its block.
enum Handed<'a> {
    None,
    /// A block written at the call (`{ |x| … }`, `do … end`).
    Block(BlockNode<'a>),
    /// The caller's own block handed on (`&block`, `&`), or one the walk cannot see.
    On(Given),
}

/// A block written at a call to one of the code's methods, and the frame that wrote it, lent while the method runs
/// (a block runs in its method's frame): what the method yielded to it, what it handed back, and what each of its
/// runs recorded.
struct Lent<'a> {
    node: Option<BlockNode<'a>>,
    frame: Frame<'a>,
    yielded: BTreeSet<D>,
    gave: BTreeSet<D>,
    runs: Vec<BlockRun>,
}

/// The exchanges and data the walk recorded while a block ran, at any depth: the caller's work, not the method's.
struct BlockRun {
    asked: Range<usize>,
    made: Range<usize>,
}

/// Data changed in place, each with what was written into it.
type Updated = BTreeMap<D, BTreeSet<D>>;

/// What a walked body did besides what it handed back: what it changed in place of data it did not make, and what
/// it, or a call below it, delivered to the use case's actor (Rule 6.3).
#[derive(Default)]
pub(crate) struct Changes {
    pub(crate) updated: Updated,
    pub(crate) delivered: BTreeSet<D>,
    /// Whether it sent the use case's actor a response on every path.
    pub(crate) sends: bool,
    /// Whether it, or a call below it, read the request's `params`.
    pub(crate) params: bool,
}

/// The outside names a call that leaves the code is keyed by in the catalog, nearest first, and whether one no entry
/// covers is listed for a person to teach. A call on an outside constant, or on what such a call handed back, is; a
/// method the code's class does not define is not, as most are a model's column readers and writers. A call of the
/// class's own (`Order.find`) names the class: what an actor answers it with is one of its objects, as a model's
/// queries hand back. `on` is the code's class the call is made on, its own or one of its objects', which a model's
/// call to the Database names (`Database.Order`, design: System view).
#[derive(Default)]
struct Keyed {
    under: Vec<Vec<String>>,
    listed: bool,
    class: Option<String>,
    on: Option<String>,
}

/// What the catalog made of a call that leaves the code.
enum Applied {
    /// An entry answered it, with what the call hands back.
    Value(Value),
    /// An entry dismisses it: the call is the box's own.
    Ignored,
    /// No entry covers it.
    None,
}

/// What a call is made on, as far as finding its method goes.
#[derive(Clone, Debug)]
enum Receiver {
    /// `self`, or no receiver.
    Myself,
    /// A class named by a constant: its own methods.
    Class(String),
    /// An object of this class (the value it is): its instance methods.
    Object(String, Value),
}

/// A class's field: whose it is, whether it is the owner's own (not its instances'), and its name with the `@`.
/// A global variable is a field of no owner, everyone's own, named with its `$`.
#[derive(Clone, Copy)]
struct Field<'f> {
    owner: &'f str,
    own: bool,
    name: &'f str,
}

impl<'f> Field<'f> {
    /// The field written `name` in the frame's own code: an instance variable is `self`'s (its class's, an
    /// inherited method's included), a class variable the class's it is written in. Code outside any class has
    /// none. A global is the same field everywhere; Ruby's own (`$stdout`) are none.
    fn of(frame: &'f Frame<'_>, name: &'f str) -> Option<Self> {
        if name.starts_with('$') {
            return (!facts::is_rubys_global(name)).then_some(Self { owner: "", own: true, name });
        }
        if name.starts_with("@@") {
            return Some(Self { owner: frame.owner.as_deref()?, own: true, name });
        }
        Some(Self { owner: frame.me.as_deref()?, own: frame.singleton, name })
    }
}

/// A field a change reaches: whose it is, whether it is the owner's own, its name with the `@`, and whether it is
/// the frame's own object's (Rule 3.8).
#[derive(Clone, Debug)]
struct Changed {
    owner: String,
    own: bool,
    name: String,
    on_self: bool,
}

impl Changed {
    fn field(&self) -> Field<'_> {
        Field { owner: &self.owner, own: self.own, name: &self.name }
    }
}

/// A field's store and the datum it holds, as a write changes them.
#[derive(Clone, Copy)]
struct Slot<'s> {
    field: Field<'s>,
    store: &'s str,
    d: D,
}

/// What an assignment gives a field: the value's object (`@x = v`, `@x &&= v`), that or the object the field
/// already holds (`@x ||= v`), or a new object made from what it held (`@x += v`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gives {
    Value,
    OrKept,
    New,
}

impl Gives {
    /// What the assignment `node` gives: an or-write may keep the object, an operator write makes a new one.
    const fn of(node: &Node<'_>) -> Self {
        if node.as_instance_variable_or_write_node().is_some()
            || node.as_class_variable_or_write_node().is_some()
            || node.as_global_variable_or_write_node().is_some()
            || node.as_call_or_write_node().is_some()
        {
            Self::OrKept
        } else if node.as_instance_variable_operator_write_node().is_some()
            || node.as_class_variable_operator_write_node().is_some()
            || node.as_global_variable_operator_write_node().is_some()
            || node.as_call_operator_write_node().is_some()
        {
            Self::New
        } else {
            Self::Value
        }
    }
}

/// One use case's walk: what it found so far.
pub(crate) struct Walk<'a, 't> {
    index: &'a Index<'a>,
    sources: &'a Sources<'t>,
    catalog: &'a Catalog,
    /// A number for each file, for telling calls apart (Rule 1.19).
    file_ids: BTreeMap<&'a str, usize>,
    /// Each part made, by its parent and key: one datum however often it is taken apart.
    made_parts: BTreeMap<(D, String), D>,
    /// The boxes running, outermost first.
    stack: Vec<String>,
    walks: usize,
    /// Each store's datum: one for the use case, whatever object it is read through (Rule 3.2).
    stores: BTreeMap<String, D>,
    /// The class of the objects a store's walked writes give: the one class, `None` once two differ (Rule 1.16).
    store_classes: BTreeMap<String, Option<String>>,
    /// The model a store's walked writes give a relation of (`@orders = Order.where(…)`): the one, `None` once two
    /// differ.
    store_relations: BTreeMap<String, Option<String>>,
    /// The class of Ruby's own a store's walked writes give (`@items = rel.map { … }`): the one, `None` once another
    /// value is written. A read of the field is a value of it (`ruby_own`), as a local holding one is.
    store_own: BTreeMap<String, Option<String>>,
    /// Store data `initialize` writes, and those written anywhere else (Rule 3.8).
    inits: BTreeSet<(String, D)>,
    /// Collection literals made with nothing in them (`[]`, `{}`) and not changed since.
    empties: BTreeSet<D>,
    /// Values of Ruby's own classes, with the class: literals, copies of them, and `X.new` for a class the code
    /// does not define.
    ruby_own: BTreeMap<D, String>,
    /// Which data hold one object and which are inside another, so a change in place reaches every store that
    /// holds it (Rule 5.2).
    objects: Objects,
    /// What each `initialize` run's writes gave its object's fields, by run and field, so a later write in the
    /// same run ends just those links (`Objects::unlink`).
    set_up: BTreeMap<(usize, D), BTreeSet<D>>,
    /// What each `initialize` run's changes in place put inside its object's fields, by run and field, so a field
    /// given a new object in that run hands them to what still holds the old one (`Objects::hand_over`).
    held_in: BTreeMap<(usize, D), BTreeSet<D>>,
    /// The blocks lent to the code's methods running, innermost last.
    blocks: Vec<Lent<'a>>,
    /// How many blocks of a transaction (`IN_TRANSACTION`) are running, in any frame: a rollback raised in one of them,
    /// or in a method one of them calls, ends the transaction, and anywhere else it ends the action as any `raise` does.
    transactions: usize,
    /// The rescue clauses running (modifier ones too), innermost last, and what each caught: a bare `raise` in the
    /// innermost, or `raise e`, raises it again.
    rescues: Vec<Caught>,
    later: BTreeSet<(String, D)>,
    /// The `params` the use case's actor gives a controller's action: what `params` reads in the action, its filters
    /// and what they call, in place of asking the actor for them.
    pub(crate) params: Option<D>,
    /// What strong parameters' `permit` made, a copy (Rails hands back a new object), with the part of `params` it
    /// copies: changing the copy changes no request, but its keys are the request's parts.
    permitted: BTreeMap<D, D>,
    pub(crate) parts: Parts,
}

impl<'a, 't> Walk<'a, 't> {
    pub(crate) fn new(index: &'a Index<'a>, sources: &'a Sources<'t>, catalog: &'a Catalog) -> Self {
        Self {
            index,
            sources,
            catalog,
            file_ids: BTreeMap::new(),
            made_parts: BTreeMap::new(),
            stack: Vec::new(),
            walks: 0,
            stores: BTreeMap::new(),
            store_classes: BTreeMap::new(),
            store_relations: BTreeMap::new(),
            store_own: BTreeMap::new(),
            inits: BTreeSet::new(),
            empties: BTreeSet::new(),
            ruby_own: BTreeMap::new(),
            objects: Objects::default(),
            set_up: BTreeMap::new(),
            held_in: BTreeMap::new(),
            blocks: Vec::new(),
            transactions: 0,
            rescues: Vec::new(),
            later: BTreeSet::new(),
            params: None,
            permitted: BTreeMap::new(),
            parts: Parts::default(),
        }
    }

    /// A new datum: an entry's parameter, which the actor gives.
    pub(crate) fn given(&mut self, datum: Datum) -> D {
        self.parts.data.push(datum);
        self.parts.data.len() - 1
    }

    /// Runs the entry `callee` with `params` its parameters' data, as a controller's `action` when it is one (its
    /// filters around it, and its view when it renders none itself): the data it hands back, what it changed of data
    /// it did not make, and what it delivered to the actor.
    pub(crate) fn enter(&mut self, callee: Callee<'a>, params: BTreeMap<String, D>, action: Option<&Action<'a>>) -> (BTreeSet<D>, Changes) {
        let Some(def) = self.def(callee) else { return (BTreeSet::new(), Changes::default()) };
        let mut frame = Self::frame(callee);
        // The entry's block, if it has one, is the actor's.
        frame.block = Given::Unseen;
        frame.inset = params.values().copied().collect();
        frame.env = params.into_iter().map(|(name, d)| (name, Value::of(d))).collect();
        let (got, changes) = self.body_around(frame, &def, action);
        self.parts.init_only = self.inits.difference(&self.later).cloned().collect();
        (got.data, changes)
    }

    fn frame(callee: Callee<'a>) -> Frame<'a> {
        let MethodFact { owner, singleton, name, .. } = callee.fact;
        let me = callee.on.map(str::to_owned);
        // An instance method's `self` is an object of the class it runs on; the class's own methods run on the class.
        let this = Value { class: me.clone().filter(|_| !callee.own), ..Value::default() };
        Frame {
            id: callee.id(),
            file: callee.file,
            owner: owner.clone(),
            me,
            singleton: callee.own,
            def: (name.clone(), *singleton),
            params: &callee.fact.params,
            this,
            env: BTreeMap::new(),
            returned: Value::default(),
            init: !singleton && owner.is_some() && name == "initialize",
            inset: BTreeSet::new(),
            updated: Updated::new(),
            delivered: BTreeSet::new(),
            held: BTreeMap::new(),
            run: 0,
            block: Given::None,
            block_name: callee.fact.params.iter().find(|p| p.kind == ParamKind::Block).map(|p| p.name.clone()),
            sent: Sent::default(),
            request: false,
        }
    }

    /// The `def` a method's facts describe, found again in its file's tree.
    fn def(&self, callee: Callee<'a>) -> Option<DefNode<'a>> {
        let parsed = self.sources.parsed(callee.file)?;
        let mut find = FindDef { name: &callee.fact.name, line: callee.fact.line, found: None };
        find.visit(&parsed.node());
        find.found
    }

    /// A method's body runs; what it hands back is its last expression's value and what its `return`s give, with
    /// what it changed in place.
    fn body(&mut self, frame: Frame<'a>, def: &DefNode<'a>) -> (Value, Changes) {
        self.body_around(frame, def, None)
    }

    /// `body`, run as Rails runs an `action`: its filters in its frame before it and after it, each one its box asks,
    /// and, when the body may send nothing (no `render`, `redirect_to` or `head` on some path, here or in what it
    /// calls), its view between the body and the after filters. A before filter that sends on every path halts the
    /// chain: nothing after it runs.
    fn body_around(&mut self, mut frame: Frame<'a>, def: &DefNode<'a>, action: Option<&Action<'a>>) -> (Value, Changes) {
        self.parts.code.entry(frame.id.clone()).or_insert_with(|| format!("{}:{}", frame.file, line_of(def.location().start_line())));
        self.stack.push(frame.id.clone());
        self.walks += 1;
        frame.run = self.walks;
        let at = def.location();
        let mut halted = false;
        for h in action.iter().flat_map(|a| &a.before) {
            self.filter(&mut frame, h, &at);
            if frame.sent.now {
                halted = true;
                break;
            }
        }
        let mut tail = Value::default();
        if !halted {
            tail = def.body().map(|b| self.expr(&mut frame, &b)).unwrap_or_default();
            if action.is_some() && !frame.sent.always() {
                self.implicit_render(&mut frame, &at);
            }
            for h in action.iter().flat_map(|a| &a.after) {
                self.filter(&mut frame, h, &at);
            }
        }
        self.stack.pop();
        let sends = frame.sent.always();
        (frame.returned.or(tail), Changes { updated: frame.updated, delivered: frame.delivered, sends, params: frame.request })
    }

    /// The call `callee`, made in `frame` on `this` with `args` and `block`: an exchange (Rule 1.1), and the callee
    /// walked unless it is already running (Rule 1.12) or the walk is too deep. A block written at the call runs
    /// where the callee yields, in `frame`: what it yields is got back, what the block hands back is given if the
    /// callee uses it (`used_below`). A callee not walked leaves its block to run once, here.
    fn call_method(
        &mut self,
        frame: &mut Frame<'a>,
        callee: Callee<'a>,
        this: Value,
        args: Args,
        at: &Location<'_>,
        block: Handed<'a>,
    ) -> Value {
        let id = callee.id();
        let mut given: BTreeSet<D> = this.data.iter().copied().chain(args.data()).collect();
        let born = self.parts.data.len();
        let entered = !self.stack.contains(&id) && self.stack.len() < MAX_DEPTH && self.walks < MAX_WALKS;
        if !self.stack.contains(&id) && !entered {
            self.parts.gaps.insert((frame.id.clone(), format!("depth-limit {id} not entered")));
        }
        let mut yielded = BTreeSet::new();
        let (got, Changes { updated, delivered, sends, params }) = match block {
            Handed::Block(node) if !entered => {
                self.bind_block(frame, &node, Args::default());
                let sent = frame.sent.now;
                node.body().map(|body| self.expr(frame, &body));
                frame.sent.now = sent;
                (Value::default(), Changes::default())
            }
            _ if !entered => (Value::default(), Changes::default()),
            Handed::Block(node) => {
                let owner = std::mem::take(frame);
                self.blocks.push(Lent {
                    node: Some(node),
                    frame: owner,
                    yielded: BTreeSet::new(),
                    gave: BTreeSet::new(),
                    runs: Vec::new(),
                });
                let at_block = Given::Lent(self.blocks.len() - 1);
                let asked = self.parts.exchanges.len();
                let ran = self.run(callee, this, args, at_block);
                // What the caller gave, yielded to its block, and what the callee yielded, handed back, are not new.
                if let Some(lent) = self.blocks.pop() {
                    *frame = lent.frame;
                    let used = self.used_below(&ran, asked, born, &lent.runs);
                    given.extend(lent.gave.difference(&lent.yielded).filter(|d| used.contains(d)));
                    yielded = lent.yielded.into_iter().filter(|d| !given.contains(d)).collect();
                }
                ran
            }
            Handed::On(on) => self.run(callee, this, args, on),
            Handed::None => self.run(callee, this, args, Given::None),
        };
        // `new` hands back the object, whatever `initialize` ends with.
        let got = if callee.fact.name == "initialize" && !callee.fact.singleton { Value::default() } else { got };
        let mut back = got.data.clone();
        back.extend(yielded);
        // What the callee delivered to the use case's actor goes back through each caller (Rule 6.3).
        back.extend(&delivered);
        frame.delivered.extend(delivered);
        frame.sent.now |= sends;
        // A callee that read the request's `params` was handed them, and so was this box.
        if let Some(d) = self.params.filter(|_| params) {
            given.insert(d);
            frame.request = true;
        }
        // A change is got back by every caller that passed the datum in (Rule 5.4). The caller changes only what it
        // had before the call: a datum made and changed below it is part of what the call made (Rule 5.6).
        for (d, from) in updated {
            // A literal changed below the call holds something now, though its maker gains no deps for it.
            self.empties.remove(&d);
            self.parts.updates.entry((id.clone(), d)).or_default().extend(&from);
            if given.contains(&d) {
                back.insert(d);
            }
            let made_here = self.parts.data.get(d).is_some_and(|x| x.created_in.as_deref() == Some(frame.id.as_str()));
            if d < born && !made_here {
                let from = self.resolve_in(frame, &from);
                frame.updated.entry(d).or_default().extend(from);
            }
        }
        frame.inset.extend(&back);
        self.exchange(frame, &id, given, back, at);
        got
    }

    /// An action that may send nothing renders its view, which Rails hands the controller's instance variables: the
    /// action's box reads each field of its class written so far, by it, its filters or what they called, and
    /// delivers its datum to the actor (Rule 6.3). Views are not read, so every such field counts, shown or not.
    fn implicit_render(&mut self, frame: &mut Frame<'a>, at: &Location<'_>) {
        let Some(class) = frame.me.clone() else { return };
        let Some(home) = self.index.home(&class) else { return };
        let prefix = format!("store:{home}#{class}#@");
        let fields: BTreeMap<String, D> =
            self.inits.iter().chain(&self.later).filter(|(store, _)| store.starts_with(&prefix)).cloned().collect();
        for (store, d) in fields {
            self.store_read(frame, &store, d, at);
            frame.delivered.insert(d);
            self.parts.delivers.entry(frame.id.clone()).or_default().insert(d);
        }
    }

    /// A controller's filter run in an action's `frame`, at `at` (the action's `def`, for the call; the exchange is
    /// placed at the callback): its method on `self`, or its block, which runs only when the action's own file
    /// declares it (its places are that file's). One the walk cannot run is a gap.
    fn filter(&mut self, frame: &mut Frame<'a>, h: &Hooked<'a>, at: &Location<'_>) {
        let this = frame.this.clone();
        let me = frame.me.clone();
        if !self.tests(frame, me.as_deref(), &this, h, at) {
            self.filter_run(frame, h, at);
            return;
        }
        // It may not run, so what it sends is not sent on every path.
        let sent = frame.sent;
        self.filter_run(frame, h, at);
        frame.sent.now = sent.now;
    }

    /// The methods an `if:` or `unless:` of `h`, or of a conditional `skip_` of it, names, each run on `this`, an object
    /// of `class`, as a callback is (a gap for one that is not a method name); whether it may not run.
    fn tests(&mut self, frame: &mut Frame<'a>, class: Option<&str>, this: &Value, h: &Hooked<'a>, at: &Location<'_>) -> bool {
        for c in h.skips.iter().chain(std::iter::once(h)) {
            for named in &c.fact.tests {
                self.hook(frame, class, this.clone(), c, named, at);
            }
            if c.fact.unseen_test {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {} {} condition not run", c.fact.owner, c.fact.hook)));
            }
        }
        h.fact.conditional() || !h.skips.is_empty()
    }

    /// `filter`, past its conditions.
    fn filter_run(&mut self, frame: &mut Frame<'a>, h: &Hooked<'a>, at: &Location<'_>) {
        let Some(named) = h.method else {
            if h.fact.body == Some(facts::Body::Lambda) || h.file != frame.file {
                self.not_run(frame, h);
                return;
            }
            let Some(parsed) = self.sources.parsed(h.file) else { return };
            let mut find = FindCall { at: h.fact.at, found: None };
            find.visit(&parsed.node());
            if let Some(block) = find.found.and_then(|c| c.block()).and_then(|b| b.as_block_node()) {
                self.bind_block(frame, &block, Args::default());
                let left = frame.sent.left;
                block.body().map(|b| self.expr(frame, &b));
                // A `next` before a send ends the filter having sent nothing.
                frame.sent.now &= !frame.sent.left;
                frame.sent.left = left;
            }
            return;
        };
        let this = frame.this.clone();
        let me = frame.me.clone();
        self.hook(frame, me.as_deref(), this, h, named, at);
    }

    /// A callback whose block or lambda the walk does not run: an `unresolved-call` gap on the box it runs for, so
    /// what it does is not silently missing.
    fn not_run(&mut self, frame: &Frame<'a>, h: &Hooked<'a>) {
        let what = if h.fact.body == Some(facts::Body::Lambda) { "lambda" } else { "block" };
        self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {} {} {what} not run", h.fact.owner, h.fact.hook)));
    }

    /// The callback method `named` of `h` run on `this`, an object of `class`: a call `frame`'s box makes (`at` is the
    /// call's place in the frame), as an exchange placed where the callback names it (`:authenticate` in
    /// `before_action :authenticate`), so each callback is its own exchange. It gets back nothing the method returns
    /// (Rails ignores that), only what it delivered or changed. An `unresolved-call` gap when several files define
    /// it, nothing when the code defines none.
    fn hook(&mut self, frame: &mut Frame<'a>, class: Option<&str>, this: Value, h: &Hooked<'a>, named: &Named, at: &Location<'_>) {
        let name = named.name.as_str();
        let callee = match self.index.method(class, false, name) {
            Found::One(callee) => callee,
            Found::Several(n) => {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {name} defined in {n} files")));
                return;
            }
            Found::None => return,
        };
        let asked = self.parts.exchanges.len();
        let had = frame.delivered.clone();
        let returned = self.call_method(frame, callee, this, Args::default(), at, Handed::None);
        let site = (self.file_id(h.file), named.at);
        let id = callee.id();
        if let Some(x) = self.parts.exchanges.get_mut(asked..).and_then(|xs| xs.iter_mut().rev().find(|x| x.answerer == id)) {
            // What it returned is dropped, unless the callback itself delivered it to the actor.
            x.got.retain(|d| !returned.data.contains(d) || (frame.delivered.contains(d) && !had.contains(d)));
            x.site = Some(site);
            x.at = Some(site);
            x.line = Some(format!("{}:{}", h.file, named.line));
        }
    }

    /// The callbacks a model of `class` runs when `this`, one of its objects, is saved, created, updated, destroyed or
    /// validated by the call `name` at `at` (Rails' persistence methods; `update_column` and its kind skip them). No
    /// class, no callbacks; a block or lambda callback is a gap.
    fn model_callbacks(&mut self, frame: &mut Frame<'a>, class: Option<&str>, this: &Value, name: &str, at: &Location<'_>) {
        let Some(class) = class else { return };
        let events: &[&str] = match name {
            "save" | "save!" => &["create", "update"],
            "create" | "create!" => &["create"],
            "update" | "update!" | "update_attribute" => &["update"],
            "destroy" | "destroy!" => &["destroy"],
            "valid?" | "validate" | "validate!" | "invalid?" => &["validate"],
            _ => return,
        };
        for h in self.index.model_hooks(class, events) {
            self.tests(frame, Some(class), this, &h, at);
            match h.method {
                Some(named) => self.hook(frame, Some(class), this.clone(), &h, named, at),
                None => self.not_run(frame, &h),
            }
        }
    }

    /// What a call used of what its caller's block handed back: what it returned, gave the exchanges it asked below
    /// it (from exchange `asked` on), made data from (from datum `born` on), or changed data from. What the block's
    /// `runs` recorded, at any depth, is the caller's work and does not count.
    fn used_below(&self, ran: &(Value, Changes), asked: usize, born: usize, runs: &[BlockRun]) -> BTreeSet<D> {
        let passed = self.parts.exchanges.iter().enumerate().skip(asked);
        let passed = passed.filter(|(k, _)| !within(runs, *k, |r| &r.asked)).map(|(_, e)| e);
        let made = self.parts.data.iter().enumerate().skip(born);
        let made = made.filter(|(k, _)| !within(runs, *k, |r| &r.made)).map(|(_, x)| x);
        ran.0
            .data
            .iter()
            .copied()
            .chain(passed.flat_map(|e| e.given.iter().copied()))
            .chain(made.flat_map(|x| x.deps.iter().copied()))
            .chain(ran.1.updated.values().flatten().copied())
            .collect()
    }

    fn run(&mut self, callee: Callee<'a>, this: Value, args: Args, block: Given) -> (Value, Changes) {
        let Some(def) = self.def(callee) else { return (Value::default(), Changes::default()) };
        let mut frame = Self::frame(callee);
        frame.block = block;
        frame.inset = this.data.iter().copied().chain(args.data()).collect();
        if this.class.is_some() || !this.data.is_empty() {
            frame.this = this;
        }
        for (name, value) in bind_params(&callee.fact.params, args) {
            self.bind(&mut frame, &name, value, true);
        }
        self.body(frame, &def)
    }

    fn exchange(&mut self, frame: &Frame<'a>, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>, at: &Location<'_>) {
        let site = (self.file_id(frame.file), at.start());
        self.parts.exchanges.push(Exchange {
            asker: frame.id.clone(),
            answerer: answerer.to_owned(),
            given,
            got,
            case: 0,
            when: None,
            written: None,
            site: Some(site),
            function: None,
            target: None,
            model: None,
            at: Some(site),
            line: Some(format!("{}:{}", frame.file, line_of(at.start_line()))),
        });
    }

    fn file_id(&mut self, file: &'a str) -> usize {
        let next = self.file_ids.len();
        *self.file_ids.entry(file).or_insert(next)
    }

    /// A datum the frame's box makes at `at` from `deps`.
    fn made(&mut self, frame: &Frame<'a>, deps: BTreeSet<D>, at: &Location<'_>, hint: Option<String>) -> D {
        self.parts.data.push(Datum {
            created_in: Some(frame.id.clone()),
            deps,
            at: Some(format!("{}:{}", frame.file, line_of(at.start_line()))),
            site: Some(format!("{}:{}", frame.file, at.start())),
            hint,
            ..Datum::default()
        });
        self.parts.data.len() - 1
    }

    /// A datum made from `data`, or nothing when there are none.
    fn made_from(&mut self, frame: &Frame<'a>, data: BTreeSet<D>, at: &Location<'_>) -> Value {
        if data.is_empty() { Value::default() } else { Value::of(self.made(frame, data, at, None)) }
    }

    /// The store a field is: an instance's fields are `Class#@x`, the class's own `Class.@x` and its class
    /// variables `Class.@@x`, in the file that first opens the class. A global is `$x`, in its home file.
    fn field_store(&self, field: &Field<'_>) -> Option<String> {
        if field.name.starts_with('$') {
            let (global, home) = self.index.global(field.name)?;
            return Some(format!("store:{home}#{global}"));
        }
        let file = self.index.home(field.owner)?;
        let sep = if field.own { '.' } else { '#' };
        Some(format!("store:{file}#{}{sep}{}", field.owner, field.name))
    }

    /// The datum `store` holds, named by its field without the `@` or `$` (Rule 3.2); an aliased global by the global
    /// it is.
    fn store_datum(&mut self, frame: &Frame<'a>, store: &str, name: &str, at: &Location<'_>) -> D {
        if let Some(&d) = self.stores.get(store) {
            return d;
        }
        let name = self.index.global_name(name);
        self.parts.data.push(Datum {
            name: Some(name.trim_start_matches(['@', '$']).to_owned()),
            store: Some(store.to_owned()),
            at: Some(format!("{}:{}", frame.file, line_of(at.start_line()))),
            site: Some(format!("{}:{}", frame.file, at.start())),
            ..Datum::default()
        });
        let d = self.parts.data.len() - 1;
        self.stores.insert(store.to_owned(), d);
        d
    }

    /// The field `name` read: an exchange getting its datum back, and `reads {x}` (Rule 3.3).
    /// It is an object of the one class the field's writes give, so its methods run.
    fn field_read(&mut self, frame: &Frame<'a>, field: &Field<'_>, at: &Location<'_>) -> Option<Value> {
        let store = self.field_store(field)?;
        let d = self.store_datum(frame, &store, field.name, at);
        self.store_read(frame, &store, d, at);
        let class = self.field_class(&store, field);
        // A field only ever given a relation is one still.
        let itself = if class.is_none() && !self.store_classes.contains_key(&store) {
            self.store_relations.get(&store).cloned().flatten()
        } else {
            None
        };
        match self.store_own.get(&store).cloned().flatten() {
            Some(own) => self.ruby_own.insert(d, own),
            None => self.ruby_own.remove(&d),
        };
        Some(Value { class, itself, ..Value::of(d) })
    }

    /// What reading an instance field gave the frame (`read`), with `on_self` when it is its own object's field.
    fn hold(frame: &mut Frame<'a>, read: &Value, on_self: bool) {
        for &d in &read.data {
            frame.held.entry(d).and_modify(|all| *all &= on_self).or_insert(on_self);
        }
    }

    /// The one class a field's objects are of: what every `new` written to it makes, wherever it is written
    /// (whether the walk has been there or not), and what the walk saw written. Two classes are none.
    fn field_class(&self, store: &str, field: &Field<'_>) -> Option<String> {
        let walked = self.store_classes.get(store).cloned();
        let made = self.index.field_class(field.owner, field.own, field.name);
        match (walked, made) {
            (Some(walked), None) => walked,
            (None, Some(Made::One(made))) => Some(made.to_owned()),
            (Some(Some(walked)), Some(Made::One(made))) if walked == made => Some(walked),
            _ => None,
        }
    }

    /// `@h[:key]` and `@h.fetch(:key)`: the part `key` of the store's datum, read from the store (Rule 3.3).
    fn field_part(&mut self, frame: &Frame<'a>, receiver: &Node<'a>, key: &str, optional: bool) -> Option<Value> {
        let name = field_read(receiver)?;
        let at = receiver.location();
        let store = self.field_store(&Field::of(frame, &name)?)?;
        let whole = self.store_datum(frame, &store, &name, &at);
        let part = self.part(whole, key, false, optional);
        self.store_read(frame, &store, part, &at);
        Some(Value::of(part))
    }

    fn store_read(&mut self, frame: &Frame<'a>, store: &str, d: D, at: &Location<'_>) {
        self.store_exchange(frame, store, BTreeSet::new(), BTreeSet::from([d]), at);
        self.parts.reads.entry(frame.id.clone()).or_default().insert(d);
    }

    /// The field written with `value`: an exchange giving it, and the store `updates {x} from {value}`
    /// (Rule 3.4). A value with no name takes the field's (Rule 2.3). `on_self`: the frame's own object's field,
    /// not another object's. What it `gives` decides which data then hold its object (`Objects`).
    fn field_write(&mut self, frame: &Frame<'a>, field: &Field<'_>, value: &Value, at: &Location<'_>, on_self: bool, gives: Gives) {
        let Some(store) = self.field_store(field) else { return };
        let d = self.store_datum(frame, &store, field.name, at);
        let sets_up = frame.init && on_self && !field.own;
        // The store is every object's of the class. A write on `self` ends what an earlier write on it left; in
        // `initialize` that is only what this run's own writes left, since every earlier object keeps its field.
        // Another object's write ends nothing: which object it is, is not known.
        if gives != Gives::OrKept && on_self {
            if sets_up {
                self.unset_up(frame, d);
            } else {
                self.objects.leave(d);
            }
        }
        if gives != Gives::New {
            self.objects.assign(d, &value.data, sets_up.then_some(frame.id.as_str()));
            if sets_up {
                for &w in value.data.iter().filter(|&&w| w != d) {
                    self.set_up.entry((frame.run, d)).or_default().insert(w);
                    self.set_up.entry((frame.run, w)).or_default().insert(d);
                }
            }
        }
        let written: BTreeSet<D> = value.data.iter().copied().filter(|&w| w != d).collect();
        let label = self.parts.data.get(d).and_then(|x| x.name.clone());
        for &w in written.iter().filter(|&&w| !self.empties.contains(&w)) {
            if let Some(datum) = self.parts.data.get_mut(w)
                && datum.name.is_none()
                && datum.literal.is_none()
                && datum.hint.is_none()
            {
                datum.name.clone_from(&label);
            }
        }
        self.store_write(frame, Slot { field: *field, store: &store, d }, written, at, on_self);
        match self.own_class(value) {
            Some(own) => one_of(&mut self.store_own, store.clone(), &own),
            None if !value.data.is_empty() => {
                self.store_own.insert(store.clone(), None);
            }
            None => {}
        }
        if let Some(class) = &value.class {
            one_of(&mut self.store_classes, store, class);
        } else if let Some(model) = value.itself.as_ref().filter(|m| self.index.record(m)) {
            one_of(&mut self.store_relations, store, model);
        } else if !value.data.is_empty() {
            // Something else written (`params[:items]`): the field may hold it, not only a relation.
            self.store_relations.insert(store, None);
        }
    }

    /// The slot changed from `written`: an exchange giving them, and the store `updates {x} from {written}`
    /// (Rule 3.4).
    fn store_write(&mut self, frame: &Frame<'a>, slot: Slot<'_>, written: BTreeSet<D>, at: &Location<'_>, on_self: bool) {
        let Slot { field, store, d } = slot;
        // `initialize` writing its own object's field sets the object up (Rule 3.8).
        self.store_change(frame, store, d, written, at, frame.init && on_self && !field.own);
    }

    /// `d` is given a new object by this `initialize` run: it leaves what the run linked it to, which still hold
    /// the old object together, so the run has linked them to one another (`Objects::unlink`), and what the run put
    /// inside it is inside them instead (`Objects::hand_over`).
    fn unset_up(&mut self, frame: &Frame<'a>, d: D) {
        let init_in = Some(frame.id.as_str());
        let partners = self.set_up.remove(&(frame.run, d)).unwrap_or_default();
        self.objects.unlink(d, &partners, init_in);
        for &p in &partners {
            let linked = self.set_up.entry((frame.run, p)).or_default();
            linked.remove(&d);
            linked.extend(partners.iter().copied().filter(|&q| q != p));
        }
        if let Some(elements) = self.held_in.remove(&(frame.run, d)) {
            self.objects.hand_over(d, &elements, &partners, init_in);
            for &p in &partners {
                self.held_in.entry((frame.run, p)).or_default().extend(elements.iter().copied());
            }
        }
    }

    /// `elements` were put into `d` by a change in place (Rule 5.2), set up by `init`'s write when it is one.
    fn contain(&mut self, frame: &Frame<'a>, elements: &BTreeSet<D>, d: D, init: bool) {
        self.objects.contain(elements, d, init.then_some(frame.id.as_str()));
        if init {
            self.held_in.entry((frame.run, d)).or_default().extend(elements.iter().copied().filter(|&e| e != d));
        }
    }

    /// The store's datum `d` changed from `written`; `init` when that sets a new object up (Rule 3.8).
    fn store_change(&mut self, frame: &Frame<'a>, store: &str, d: D, written: BTreeSet<D>, at: &Location<'_>, init: bool) {
        let written: BTreeSet<D> = written.into_iter().filter(|&w| !self.made_empty(w)).collect();
        self.store_exchange(frame, store, written.clone(), BTreeSet::new(), at);
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.written = Some(d);
        }
        if init { &mut self.inits } else { &mut self.later }.insert((store.to_owned(), d));
        self.parts.store_updates.entry((store.to_owned(), d)).or_default().extend(written);
    }

    /// The field `receiver` reaches without a box of its own: `@items`, or an attr reader (`items`, `self.items`,
    /// `cart.items`, `@cart.items`, `Registry.names`) whose owner is known and has no `def` of that name.
    fn changed_field(&self, frame: &Frame<'a>, receiver: &Node<'a>) -> Option<Changed> {
        if let Some(name) = field_read(receiver) {
            let field = Field::of(frame, &name)?;
            return Some(Changed { owner: field.owner.to_owned(), own: field.own, name, on_self: true });
        }
        let c = receiver.as_call_node().filter(|c| c.arguments().is_none() && c.block().is_none())?;
        let reader = text(&c.name());
        let (owner, own, on_self) = match c.receiver() {
            None => (frame.me.clone()?, frame.singleton, true),
            Some(r) if r.as_self_node().is_some() => (frame.me.clone()?, frame.singleton, true),
            Some(r) if r.as_constant_read_node().is_some() || r.as_constant_path_node().is_some() => {
                (self.index.constant(frame.owner.as_deref(), &constant(&r))?.to_owned(), true, false)
            }
            Some(r) => (self.class_of(frame, &r)?, false, holds_self(frame, &r)),
        };
        if !matches!(self.index.method(Some(&owner), own, &reader), Found::None) {
            return None;
        }
        let attr = self.index.attr(&owner, own, &reader).filter(|a| !a.writes)?;
        Some(Changed { owner, own, name: attr.field, on_self })
    }

    /// The class of what `node` holds, found without running anything: a local's, or a field's (Rule 1.16).
    fn class_of(&self, frame: &Frame<'a>, node: &Node<'a>) -> Option<String> {
        if let Some(n) = node.as_local_variable_read_node() {
            return frame.env.get(&text(&n.name()))?.class.clone();
        }
        let name = field_read(node)?;
        let field = Field::of(frame, &name)?;
        let store = self.field_store(&field)?;
        self.field_class(&store, &field)
    }

    /// The field a call changes, when `receiver` reaches a field (`changed_field`) or is a chain of mutators that
    /// hand it back (`@items << a`), and the method is one of Ruby's own that changes it: not a method of the
    /// field's class, nor, when its class is not known, a method the code defines (that is a `dynamic-dispatch`
    /// gap).
    fn mutated(&self, frame: &Frame<'a>, receiver: &Node<'a>, method: &str) -> Option<Changed> {
        if !mutates(method) {
            return None;
        }
        let chained = receiver.as_call_node().filter(|c| CHAINS.contains(&text(&c.name()).as_str()));
        let changed = match chained {
            Some(c) => self.mutated(frame, &c.receiver()?, &text(&c.name()))?,
            None => self.changed_field(frame, receiver)?,
        };
        let field = changed.field();
        let store = self.field_store(&field)?;
        // What the walk saw written may be the code's objects (a parameter's), which the facts do not know of.
        let outside = !self.store_classes.contains_key(&store)
            && !self.index.field_unknown(field.owner, field.own, field.name)
            && matches!(self.index.field_class(field.owner, field.own, field.name), Some(Made::Outside));
        let runs = !outside
            && self.field_class(&store, &field).map_or_else(
                || self.index.has_instance_method(method),
                |class| !matches!(self.index.method(Some(&class), false, method), Found::None),
            );
        (!runs).then_some(changed)
    }

    /// The field `changed` reaches holds objects of one class, which the code gives `method`.
    fn field_runs(&self, changed: &Changed, method: &str) -> bool {
        let field = changed.field();
        let Some(store) = self.field_store(&field) else { return false };
        self.field_class(&store, &field).is_some_and(|class| !matches!(self.index.method(Some(&class), false, method), Found::None))
    }

    /// What reaching a changed field reads on the way: the object an attr is called on (`@cart.items` reads
    /// `@cart`), or the mutation a chain starts with. A field itself is read, if at all, by the change.
    fn reach_field(&mut self, frame: &mut Frame<'a>, receiver: &Node<'a>) {
        if field_read(receiver).is_some() {
            return;
        }
        let Some(c) = receiver.as_call_node() else { return };
        if CHAINS.contains(&text(&c.name()).as_str()) {
            self.expr(frame, receiver);
        } else if let Some(r) = c.receiver() {
            self.expr(frame, &r);
        }
    }

    /// A mutator `c` on a field (Rule 5.2): the store is written from what the call is handed, and from what its
    /// block decided with; a mutator that hands back what the field held, or hands its elements to a block,
    /// reads it too. A key `[]=` is handed is written from only when it is data, not a literal.
    fn mutation(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, changed: &Changed) -> Value {
        let at = c.location();
        let method = text(&c.name());
        if let Some(receiver) = c.receiver() {
            self.reach_field(frame, &receiver);
        }
        let args = self.arguments(frame, c.arguments());
        let field = changed.field();
        let Some(store) = self.field_store(&field) else { return Value::default() };
        let d = self.store_datum(frame, &store, field.name, &at);
        let reads = TAKERS.contains(&method.as_str()) || c.block().is_some();
        if reads {
            self.store_read(frame, &store, d, &at);
        }
        let each = self.element(&Value::of(d));
        let decided = self.block(frame, c, vec![each.clone()]);
        let keys = if method == "[]=" { args.positional.len().saturating_sub(1) } else { 0 };
        let mut written: BTreeSet<D> = BTreeSet::new();
        for (i, v) in args.positional.iter().chain(&args.keywords).enumerate() {
            written.extend(v.data.iter().copied().filter(|&x| i >= keys || !self.is_constant(x)));
        }
        written.extend(self.roots(&decided.data, &BTreeSet::from([d])));
        self.shared_change(frame, &[d], &written, &at);
        self.contain(frame, &written, d, frame.init && changed.on_self && !field.own);
        self.store_write(frame, Slot { field, store: &store, d }, written, &at, changed.on_self);
        // A taker hands back an element; a mutator given a block, the field (or `nil`).
        if TAKERS.contains(&method.as_str()) {
            each
        } else if reads {
            Value::of(d)
        } else {
            Value::default()
        }
    }

    /// `@h[k] op= v`, `@h[k] ||= v`, `@h[k] &&= v`, and the same through an attr (`self.cache[k] ||= v`): the
    /// field is read (the part `k` when `k` is a key literal), then written from `v` and a key that is data. What
    /// the write gives back.
    fn index_write(
        &mut self,
        frame: &mut Frame<'a>,
        receiver: &Node<'a>,
        changed: &Changed,
        args: Option<ArgumentsNode<'a>>,
        value: &Node<'a>,
        at: &Location<'_>,
    ) -> Value {
        self.reach_field(frame, receiver);
        let key = args.as_ref().and_then(|a| a.arguments().iter().next()).and_then(|k| key_text(&k));
        let given = self.arguments(frame, args);
        let value = self.expr(frame, value);
        let field = changed.field();
        let Some(store) = self.field_store(&field) else { return value };
        let whole = self.store_datum(frame, &store, field.name, at);
        let old = key.map_or(whole, |k| self.part(whole, &k, false, true));
        self.store_read(frame, &store, old, at);
        let mut written: BTreeSet<D> = given.data().filter(|&x| !self.is_constant(x)).collect();
        written.extend(value.data.iter().copied());
        self.shared_change(frame, &[whole], &written, at);
        self.contain(frame, &written, whole, frame.init && changed.on_self && !field.own);
        self.store_write(frame, Slot { field, store: &store, d: whole }, written, at, changed.on_self);
        Value::of(old).or(value)
    }

    /// A mutator `c` on `this`, a value of no known class the code has no method `c` for (Rule 5.2): `this` is
    /// changed from what the call is handed and what its block decided with. A taker hands back an element, `[]=`
    /// and `store` the value, and the rest what they changed.
    fn changes(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, this: &Value, args: &Args) -> Value {
        let method = text(&c.name());
        let each = self.element(this);
        let decided = self.block(frame, c, vec![each.clone()]);
        let keys = if method == "[]=" { args.positional.len().saturating_sub(1) } else { 0 };
        let mut from: BTreeSet<D> = BTreeSet::new();
        for (i, v) in args.positional.iter().chain(&args.keywords).enumerate() {
            from.extend(v.data.iter().copied().filter(|&x| i >= keys || !self.is_constant(x)));
        }
        from.extend(self.roots(&decided.data, &this.data));
        self.mutate(frame, &this.data, &from, &c.location());
        if TAKERS.contains(&method.as_str()) {
            each
        } else if method == "[]=" || method == "store" {
            args.positional.last().cloned().unwrap_or_default()
        } else {
            this.clone()
        }
    }

    /// `ds` changed in place with `from` written in (Rule 5.2). Changing a part changes its whole, and a store's
    /// datum is written. Changing what the box made is part of making it (Rule 4.3); anything else the box
    /// updates, from what it has of `from` (Rule 5.4).
    fn mutate(&mut self, frame: &mut Frame<'a>, ds: &BTreeSet<D>, from: &BTreeSet<D>, at: &Location<'_>) {
        for &start in ds {
            if let Some(part) = self.parts.data.get_mut(start) {
                part.constant = None;
            }
            let mut d = start;
            let mut chain = vec![start];
            while let Some(x) = self.parts.data.get(d)
                && x.store.is_none()
                && let Some((whole, _)) = x.part_of
            {
                d = whole;
                chain.push(d);
            }
            self.shared_change(frame, &chain, from, at);
            // A local holding the new object's own field, changed in `initialize`, sets the object up (Rule 3.8).
            let init = frame.init && frame.held.get(&d) == Some(&true);
            self.contain(frame, from, d, init);
            // Whoever changes it, a literal changed in place holds something and is no longer its source text.
            self.empties.remove(&d);
            let Some(datum) = self.parts.data.get_mut(d) else { continue };
            if let Some(store) = datum.store.clone() {
                let written = from.iter().copied().filter(|&x| x != d).collect();
                self.store_change(frame, &store, d, written, at, init);
                continue;
            }
            datum.constant = None;
            if datum.created_in.as_deref() == Some(frame.id.as_str()) {
                datum.deps.extend(from.iter().copied().filter(|&x| x != d));
            } else {
                let from = self.resolve_in(frame, from);
                frame.updated.entry(d).or_default().extend(from);
            }
        }
    }

    /// `chain` (a datum, then the wholes it is part of) changed in place from `from`: so does every store that
    /// holds the same object as one of them, or holds what one of them is inside, and so on (`Objects::reached`).
    /// In the `initialize` whose write linked a store that way, that sets the new object up.
    fn shared_change(&mut self, frame: &Frame<'a>, chain: &[D], from: &BTreeSet<D>, at: &Location<'_>) {
        for (d, init) in self.objects.reached(chain, frame.init.then_some(frame.id.as_str())) {
            let Some(store) = self.parts.data.get(d).and_then(|x| x.store.clone()) else { continue };
            let written = from.iter().copied().filter(|&x| x != d && !chain.contains(&x)).collect();
            self.store_change(frame, &store, d, written, at, init);
        }
    }

    /// The classes of Ruby's own that `v`'s data are, when each is one.
    fn own_classes(&self, v: &Value) -> Option<BTreeSet<String>> {
        if v.data.is_empty() {
            return None;
        }
        v.data.iter().map(|d| self.ruby_own.get(d).cloned()).collect()
    }

    /// The one class of Ruby's own that every datum of `v` is.
    fn own_class(&self, v: &Value) -> Option<String> {
        Self::only(self.own_classes(v).as_ref())
    }

    /// The class, when `classes` (`own_classes`) holds one.
    fn only(classes: Option<&BTreeSet<String>>) -> Option<String> {
        classes.filter(|cs| cs.len() == 1).and_then(|cs| cs.first().cloned())
    }

    /// Every datum of `v` is a value of Ruby's own classes and the code adds no `method` to any of them, so a
    /// mutator on it is Ruby's own, whatever methods of that name the code defines elsewhere.
    fn rubys_own(&self, v: &Value, method: &str) -> bool {
        self.adds_none(self.own_classes(v).as_ref(), method)
    }

    /// `classes` (`own_classes`) are some, and the code adds `method` to none of them.
    fn adds_none(&self, classes: Option<&BTreeSet<String>>, method: &str) -> bool {
        classes.is_some_and(|cs| cs.iter().all(|c| matches!(self.index.method(Some(c), false, method), Found::None)))
    }

    /// `ys` traced back to what the frame's box has as itself: what it was given or got back (Rule 4.1). A part is
    /// its whole, what the box made is what it made it from, and a literal nothing names is nothing.
    fn resolve_in(&self, frame: &Frame<'a>, ys: &BTreeSet<D>) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut todo: Vec<D> = ys.iter().copied().collect();
        while let Some(y) = todo.pop() {
            if !seen.insert(y) {
                continue;
            }
            let Some(datum) = self.parts.data.get(y) else { continue };
            if frame.inset.contains(&y) {
                out.insert(y);
            } else if let Some((whole, _)) = datum.part_of {
                todo.push(whole);
            } else if datum.created_in.as_deref() == Some(frame.id.as_str()) {
                todo.extend(datum.deps.iter().copied());
            } else if datum.literal.is_none() || datum.name.is_some() {
                out.insert(y);
            }
        }
        out
    }

    /// A collection literal made with nothing in it (`[]`, `{}`) and not changed since, here or below a call:
    /// written to a store, it writes no data in (Rule 3.4).
    fn made_empty(&self, d: D) -> bool {
        self.empties.contains(&d)
    }

    fn is_constant(&self, d: D) -> bool {
        self.parts.data.get(d).is_some_and(|x| x.constant.is_some())
    }

    /// What `data` were made from, back to data made from nothing, leaving out literals and `changed` and their
    /// parts: what a block that picks the elements of what a mutator changes decided with.
    fn roots(&self, data: &BTreeSet<D>, changed: &BTreeSet<D>) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut todo: Vec<D> = data.iter().copied().collect();
        while let Some(x) = todo.pop() {
            if !seen.insert(x) || changed.contains(&x) || self.is_constant(x) {
                continue;
            }
            let Some(datum) = self.parts.data.get(x) else { continue };
            if let Some((whole, _)) = datum.part_of {
                if !changed.contains(&self.root_of(whole)) {
                    out.insert(x);
                }
            } else if datum.deps.is_empty() {
                out.insert(x);
            } else {
                todo.extend(datum.deps.iter().copied());
            }
        }
        out
    }

    /// The whole a part is of, up to the root.
    fn root_of(&self, mut d: D) -> D {
        while let Some((whole, _)) = self.parts.data.get(d).and_then(|x| x.part_of) {
            d = whole;
        }
        d
    }

    /// An exchange with a store. Only a call to a method is one line however many callers reach it (Rule 1.19):
    /// a read and a write of one field stay two.
    fn store_exchange(&mut self, frame: &Frame<'a>, store: &str, given: BTreeSet<D>, got: BTreeSet<D>, at: &Location<'_>) {
        self.exchange(frame, store, given, got, at);
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.site = None;
        }
    }

    /// A literal, named by its source text until something binds it (Rule 2.4).
    fn literal(&mut self, frame: &Frame<'a>, node: &Node<'_>) -> Value {
        let at = node.location();
        let source = String::from_utf8_lossy(at.as_slice()).into_owned();
        let d = self.made(frame, BTreeSet::new(), &at, None);
        if let Some(datum) = self.parts.data.get_mut(d) {
            datum.literal = Some(source.clone());
            datum.constant = Some(source);
        }
        self.own_literal(d, node);
        Value::of(d)
    }

    /// Keeps the class of Ruby's own the literal `node` that made `d` is of.
    fn own_literal(&mut self, d: D, node: &Node<'_>) {
        if let Some(class) = core_class(node) {
            self.ruby_own.insert(d, class.to_owned());
        }
    }

    /// The part `key` of `parent` (Rule 4.4): an element when `element`, else what a key holds.
    fn part(&mut self, parent: D, key: &str, element: bool, optional: bool) -> D {
        if let Some(&d) = self.made_parts.get(&(parent, key.to_owned())) {
            return d;
        }
        let (at, site) = self.parts.data.get(parent).map(|p| (p.at.clone(), p.site.clone())).unwrap_or_default();
        self.parts.data.push(Datum {
            part_of: Some((parent, element)),
            part_key: Some(key.to_owned()),
            optional,
            at,
            site: site.map(|s| format!("{s}.{key}")),
            ..Datum::default()
        });
        let d = self.parts.data.len() - 1;
        self.made_parts.insert((parent, key.to_owned()), d);
        d
    }

    /// What `key` holds in `value`, bound to a name: what a hash literal put there, else a part of each datum.
    fn project(&mut self, value: &Value, key: &str, optional: bool) -> Value {
        if let Some(v) = value.fields.get(key) {
            return v.clone();
        }
        Value { data: value.data.iter().map(|&d| self.part(d, key, false, optional)).collect(), ..Value::default() }
    }

    /// What iterating `value` gives: an element of each of its data.
    fn element(&mut self, value: &Value) -> Value {
        Value { data: value.data.iter().map(|&d| self.part(d, "[]", true, false)).collect(), ..Value::default() }
    }

    /// `name` holds `value` in the frame's box: each datum's first name there (Rule 2.8), and its name when it has
    /// none (Rule 2.2) unless `names` is false. What a hash literal's keys hold is called `name.key` there.
    fn bind(&mut self, frame: &mut Frame<'a>, name: &str, value: Value, names: bool) {
        for (key, v) in &value.fields {
            for &d in &v.data {
                self.local(frame, d, &format!("{name}.{key}"), false);
            }
        }
        for &d in &value.data {
            self.local(frame, d, name, names);
        }
        frame.env.insert(name.to_owned(), value);
    }

    fn local(&mut self, frame: &Frame<'a>, d: D, local: &str, names: bool) {
        let Some(datum) = self.parts.data.get_mut(d) else { return };
        if names && datum.name.is_none() {
            datum.name = Some(local.to_owned());
        }
        if !datum.locals.iter().any(|(b, _)| *b == frame.id) {
            datum.locals.push((frame.id.clone(), local.to_owned()));
        }
    }

    fn expr(&mut self, frame: &mut Frame<'a>, node: &Node<'a>) -> Value {
        // After `raise`, no path goes on: the action sends no view. A safe-navigation call (`x&.y(…)`) runs only when
        // its receiver is not nil, so what it sends may not be sent.
        let call = node.as_call_node();
        let raises = call.as_ref().is_some_and(|c| c.receiver().is_none() && matches!(c.name().as_slice(), b"raise" | b"fail"));
        let maybe = call.as_ref().is_some_and(CallNode::is_safe_navigation);
        if raises && self.transactions > 0 && call.as_ref().is_some_and(|c| rolls_back(c) || self.rethrows(c)) {
            frame.sent.rolled |= !frame.sent.now;
        }
        let before = frame.sent.now;
        if let Some(v) = self.value_expr(frame, node) {
            frame.sent.now = if maybe { before } else { frame.sent.now | raises };
            return v;
        }
        if let Some(v) = self.write_expr(frame, node) {
            return v;
        }
        if let Some(v) = self.flow_expr(frame, node) {
            return v;
        }
        // Defining a method, class or lambda runs nothing; anything else is read for the calls inside it.
        if node.as_def_node().is_none() && node.as_class_node().is_none() && node.as_module_node().is_none() {
            // What the walk does not follow path by path (loops, `case … in`, lambdas) may not send.
            let before = frame.sent.now;
            Sweep { walk: self, frame }.visit(node);
            frame.sent.now = before;
        }
        Value::default()
    }

    /// Literals, names, collections and calls.
    fn value_expr(&mut self, frame: &mut Frame<'a>, node: &Node<'a>) -> Option<Value> {
        let literal = node.as_string_node().is_some()
            || node.as_symbol_node().is_some()
            || node.as_integer_node().is_some()
            || node.as_float_node().is_some()
            || node.as_rational_node().is_some()
            || node.as_imaginary_node().is_some()
            || node.as_regular_expression_node().is_some()
            || node.as_true_node().is_some()
            || node.as_false_node().is_some();
        if literal {
            return Some(self.literal(frame, node));
        }
        if let Some(n) = node.as_local_variable_read_node() {
            return Some(frame.env.get(&text(&n.name())).cloned().unwrap_or_default());
        }
        if node.as_it_local_variable_read_node().is_some() {
            return Some(frame.env.get("it").cloned().unwrap_or_default());
        }
        if node.as_self_node().is_some() {
            return Some(frame.this.clone());
        }
        if let Some(name) = field_read(node) {
            let Some(field) = Field::of(frame, &name) else { return Some(Value::default()) };
            let (own, read) = (field.own, self.field_read(frame, &field, &node.location()).unwrap_or_default());
            if !own {
                Self::hold(frame, &read, true);
            }
            return Some(read);
        }
        if let Some(c) = node.as_call_node() {
            let name = text(&c.name());
            let ran = self.block_call(frame, &c, &name);
            return Some(ran.unwrap_or_else(|| self.call(frame, &c)));
        }
        // A hash the box makes is one datum, made from what it holds; reading a key of it is that datum, unless
        // it is handed straight to a call (Rule 2.5).
        if let Some(h) = node.as_hash_node() {
            let v = self.hash(frame, &h.elements(), false);
            let d = self.made(frame, v.data.clone(), &node.location(), None);
            if v.data.is_empty() {
                self.empties.insert(d);
            }
            self.own_literal(d, node);
            return Some(Value { data: BTreeSet::from([d]), fields: v.fields, ..Value::default() });
        }
        // An array the box makes is one datum, empty or not, so what changes it in place has something to change.
        if let Some(a) = node.as_array_node() {
            let data: BTreeSet<D> = a.elements().iter().flat_map(|e| self.expr(frame, &unsplat(e)).data).collect();
            let empty = data.is_empty();
            let d = self.made(frame, data, &node.location(), None);
            if empty {
                self.empties.insert(d);
            }
            self.own_literal(d, node);
            return Some(Value::of(d));
        }
        if let Some(parts) = interpolated(node) {
            let data: BTreeSet<D> = parts.iter().flat_map(|p| self.expr(frame, p).data).collect();
            if data.is_empty() {
                return Some(self.literal(frame, node));
            }
            let d = self.made(frame, data, &node.location(), None);
            self.own_literal(d, node);
            return Some(Value::of(d));
        }
        if let Some(e) = node.as_embedded_statements_node() {
            return Some(e.statements().map(|s| self.expr(frame, &s.as_node())).unwrap_or_default());
        }
        if let Some(r) = node.as_range_node() {
            let data = r.left().into_iter().chain(r.right()).flat_map(|e| self.expr(frame, &e).data).collect();
            return Some(self.made_from(frame, data, &node.location()));
        }
        if node.as_constant_read_node().is_some() || node.as_constant_path_node().is_some() {
            return Some(Value { path: self.outside_path(frame, node), ..Value::default() });
        }
        node.as_nil_node().is_some().then(Value::default)
    }

    /// Assignments to locals, `self`'s instance variables and several names at once.
    fn write_expr(&mut self, frame: &mut Frame<'a>, node: &Node<'a>) -> Option<Value> {
        if let Some(w) = node.as_local_variable_write_node() {
            let value = self.bound(frame, &w.value());
            self.bind(frame, &text(&w.name()), value.clone(), true);
            return Some(value);
        }
        if let Some(w) = node.as_local_variable_operator_write_node() {
            let value = self.expr(frame, &w.value());
            self.accumulate(frame, &text(&w.name()), value, &node.location());
            return Some(Value::default());
        }
        let either = node
            .as_local_variable_or_write_node()
            .map(|w| (w.name(), w.value()))
            .or_else(|| node.as_local_variable_and_write_node().map(|w| (w.name(), w.value())));
        if let Some((name, value)) = either {
            let name = text(&name);
            let value = self.expr(frame, &value);
            let all = frame.env.get(&name).cloned().unwrap_or_default().or(value);
            self.bind(frame, &name, all.clone(), true);
            return Some(all);
        }
        if let Some((name, value, reads)) = field_write(node) {
            let at = node.location();
            let old = if reads { Field::of(frame, &name).and_then(|f| self.field_read(frame, &f, &at).map(|v| (f.own, v))) } else { None };
            if let Some((false, read)) = &old {
                Self::hold(frame, read, true);
            }
            let old = old.map(|(_, read)| read);
            let value = self.bound(frame, &value);
            if let Some(field) = Field::of(frame, &name) {
                self.field_write(frame, &field, &value, &at, true, Gives::of(node));
            }
            return Some(match old {
                Some(o) => o.or(value),
                None => value,
            });
        }
        if let Some((receiver, method, value)) = call_write(node) {
            let at = node.location();
            let written: Option<(String, bool)> = receiver.as_ref().map(|r| {
                let what = String::from_utf8_lossy(r.location().as_slice()).split_whitespace().collect();
                (what, r.as_constant_read_node().is_some() || r.as_constant_path_node().is_some())
            });
            let target = receiver.map_or(Some(Receiver::Myself), |r| self.receiver(frame, &r));
            let value = self.bound(frame, &value);
            let Some(target) = target else {
                // An object of no known class may be one of the code's whose writer has this name.
                let writer = format!("{method}=");
                if let Some((what, false)) = written
                    && self.index.has_instance_method(&writer)
                {
                    self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}.{writer}")));
                }
                return Some(value);
            };
            return Some(self.compound_write(frame, &target, &method, &value, &at, Gives::of(node)));
        }
        if let Some((receiver, args, value)) = index_write(node) {
            // A field whose class the code gives `[]=` is read, and its writer runs, as for a local.
            if let Some(r) = &receiver
                && let Some(changed) = self.changed_field(frame, r)
                && !self.field_runs(&changed, "[]=")
            {
                return Some(self.index_write(frame, r, &changed, args, &value, &node.location()));
            }
            let what: Option<String> =
                receiver.as_ref().map(|r| String::from_utf8_lossy(r.location().as_slice()).split_whitespace().collect());
            let whole = receiver.map(|r| self.expr(frame, &r)).unwrap_or_default();
            let keys = self.arguments(frame, args);
            let value = self.expr(frame, &value);
            let class = whole.class.clone().or_else(|| self.own_class(&whole));
            if let Some(class) = class
                && let Found::One(writer) = self.index.method(Some(&class), false, "[]=")
            {
                let this = Value { class: Some(class.clone()), ..whole };
                return Some(self.index_compound(frame, &class, writer, this, keys, value, &node.location()));
            }
            if whole.class.is_none() && !whole.data.is_empty() {
                if self.index.has_instance_method("[]=") && !self.rubys_own(&whole, "[]=") {
                    // An object of no known class may be one of the code's whose writer runs here.
                    let what = what.unwrap_or_default();
                    self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}.[]=")));
                } else {
                    let mut from: BTreeSet<D> = keys.data().filter(|&x| !self.is_constant(x)).collect();
                    from.extend(value.data.iter().copied());
                    self.mutate(frame, &whole.data, &from, &node.location());
                }
            }
            return Some(whole.or(value));
        }
        if let Some(m) = node.as_multi_write_node() {
            self.multi_write(frame, &m);
            return Some(Value::default());
        }
        None
    }

    /// `a, @b, $c = x, y, z` gives each target its value in order, a `*rest` what is left; `a, (b, c), *d = list`
    /// and `a, b = *list` take `list` apart (Rule 4.4). A field is written as `@b = y` writes it (Rule 3).
    fn multi_write(&mut self, frame: &mut Frame<'a>, m: &ruby_prism::MultiWriteNode<'a>) {
        let at = m.location();
        let targets = Spread::new(m.lefts().iter(), m.rest(), m.rights().iter());
        let value = m.value();
        let Some(list) = value.as_array_node() else {
            let whole = self.expr(frame, &value);
            return self.take_apart(frame, &targets, &whole, &at);
        };
        let elements: Vec<Node<'a>> = list.elements().iter().collect();
        if let [one] = elements.as_slice()
            && let Some(splat) = one.as_splat_node()
        {
            let whole = splat.expression().map(|e| self.expr(frame, &e)).unwrap_or_default();
            return self.take_apart(frame, &targets, &whole, &at);
        }
        let values = elements.into_iter().map(|e| self.bound(frame, &unsplat(e))).collect();
        self.spread(frame, &targets, values, &at);
    }

    /// The block `b`'s parameters (`|a, (b, c), *d|`, `it`, `_1`) take what it is `given`: in order, or, when it has
    /// several and is given one value, that value taken apart, as Ruby's blocks take it (`pairs.each { |k, v| }`).
    /// Keyword parameters take keywords by name; a block with none takes them as its last value.
    fn bind_block(&mut self, frame: &mut Frame<'a>, b: &BlockNode<'a>, mut given: Args) {
        let Some(params) = b.parameters() else { return };
        let targets = if let Some(p) = params.as_block_parameters_node() {
            let Some(p) = p.parameters() else { return };
            let keywords: Vec<facts::Param> =
                facts::params(&p).into_iter().filter(|p| matches!(p.kind, ParamKind::Keyword | ParamKind::KeywordRest)).collect();
            if !keywords.is_empty() {
                let by_name = Args { positional: Vec::new(), keywords: given.keywords.take() };
                for (name, value) in bind_params(&keywords, by_name) {
                    self.bind(frame, &name, value, true);
                }
            }
            Spread::new(p.requireds().iter().chain(p.optionals().iter()), p.rest(), p.posts().iter())
        } else if params.as_it_parameters_node().is_some() {
            Spread { before: vec![Target::Local("it".to_owned())], ..Spread::default() }
        } else if let Some(n) = params.as_numbered_parameters_node() {
            Spread { before: (1..=n.maximum()).map(|i| Target::Local(format!("_{i}"))).collect(), ..Spread::default() }
        } else {
            return;
        };
        given.positional.extend(given.keywords.take());
        let at = b.location();
        if let [one] = given.positional.as_slice()
            && targets.splats()
        {
            let whole = one.clone();
            return self.take_apart(frame, &targets, &whole, &at);
        }
        self.spread(frame, &targets, given.positional, &at);
    }

    /// `targets` take `values` in order: those before the rest first, then those after it, and the rest a new array
    /// made from what is left. A target given nothing still binds its name, to nothing.
    fn spread(&mut self, frame: &mut Frame<'a>, targets: &Spread<'_>, values: Vec<Value>, at: &Location<'_>) {
        let mut values = values.into_iter();
        for t in &targets.before {
            let v = values.next().unwrap_or_default();
            self.assign(frame, t, v, at);
        }
        let left: Vec<Value> = values.collect();
        let (middle, tail) = left.split_at(left.len().saturating_sub(targets.after.len()));
        if let Some((rest, made_at)) = &targets.rest {
            let data = middle.iter().flat_map(|v| v.data.iter().copied()).collect();
            let v = self.new_array(frame, data, made_at);
            self.assign(frame, rest, v, at);
        }
        let mut tail = tail.iter().cloned();
        for t in &targets.after {
            let v = tail.next().unwrap_or_default();
            self.assign(frame, t, v, at);
        }
    }

    /// `targets` take `whole` apart (Rule 4.4): each a part of it by its place, `0` on from the start and `-1` on
    /// from the end, and the rest a new array made from it.
    fn take_apart(&mut self, frame: &mut Frame<'a>, targets: &Spread<'_>, whole: &Value, at: &Location<'_>) {
        self.take_apart_at(frame, targets, whole, None, at);
    }

    /// `targets` take apart the piece of `whole` at `path` (`None`: `whole` itself). Names in parentheses take their
    /// piece apart in turn, so `b` of `(a, b), c = list` is the part `0.1` of `list`.
    fn take_apart_at(&mut self, frame: &mut Frame<'a>, targets: &Spread<'_>, whole: &Value, path: Option<&str>, at: &Location<'_>) {
        let n = targets.after.len();
        let places = targets.before.iter().enumerate().map(|(i, t)| (i.to_string(), t));
        let from_end = targets.after.iter().enumerate().map(|(j, t)| (format!("-{}", n - j), t));
        for (place, t) in places.chain(from_end) {
            let key = path.map_or_else(|| place.clone(), |p| format!("{p}.{place}"));
            if let Target::Apart(inner) = t {
                self.take_apart_at(frame, inner, whole, Some(&key), at);
            } else {
                let v = self.piece(whole, &key);
                self.assign(frame, t, v, at);
            }
        }
        if let Some((rest, made_at)) = &targets.rest {
            let source = path.map_or_else(|| whole.clone(), |p| self.piece(whole, p));
            let v = self.new_array(frame, source.data, made_at);
            self.assign(frame, rest, v, at);
        }
    }

    /// A `*rest`: a new array the box makes from `data`, so changing it changes none of them.
    fn new_array(&mut self, frame: &Frame<'a>, data: BTreeSet<D>, at: &Location<'_>) -> Value {
        let v = self.made_from(frame, data, at);
        self.ruby_own.extend(v.data.iter().map(|&d| (d, "Array".to_owned())));
        v
    }

    /// What place `key` of `whole` holds. A piece of an element is an element of its collection too (the key and the
    /// value of `h.each { |k, v| }` are `h`'s), keyed apart from the collection's own parts by `[]`.
    fn piece(&mut self, whole: &Value, key: &str) -> Value {
        if let Some(v) = whole.fields.get(key) {
            return v.clone();
        }
        let data = whole
            .data
            .iter()
            .map(|&d| match self.parts.data.get(d).and_then(|x| x.part_of) {
                Some((collection, true)) => self.part(collection, &format!("[]{key}"), true, false),
                _ => self.part(d, key, false, false),
            })
            .collect();
        Value { data, ..Value::default() }
    }

    /// `target` takes `value`: a local holds it, a field is written with it, and names in parentheses take it apart.
    fn assign(&mut self, frame: &mut Frame<'a>, target: &Target<'_>, value: Value, at: &Location<'_>) {
        match target {
            Target::Local(name) => self.bind(frame, name, value, true),
            Target::Field(name) => {
                if let Some(field) = Field::of(frame, name) {
                    self.field_write(frame, &field, &value, at, true, Gives::Value);
                }
            }
            Target::Apart(inner) => self.take_apart(frame, inner, &value, at),
            Target::Unseen => {}
        }
    }

    /// `name += value`: a local the box made is one creation however often it changes (Rule 4.3), made from
    /// `value` too; one it was given now holds a new datum made from both.
    fn accumulate(&mut self, frame: &mut Frame<'a>, name: &str, value: Value, at: &Location<'_>) {
        let held = frame.env.get(name).cloned().unwrap_or_default();
        let own = !held.data.is_empty()
            && held
                .data
                .iter()
                .all(|&d| self.parts.data.get(d).is_some_and(|x| x.part_of.is_none() && x.created_in.as_deref() == Some(&frame.id)));
        if own {
            for &d in &held.data {
                if let Some(datum) = self.parts.data.get_mut(d) {
                    datum.deps.extend(value.data.iter().copied().filter(|x| *x != d));
                }
            }
        } else {
            let made = self.made_from(frame, held.data.into_iter().chain(value.data).collect(), at);
            self.bind(frame, name, made, true);
        }
    }

    /// Branches, early exits and blocks of statements.
    fn flow_expr(&mut self, frame: &mut Frame<'a>, node: &Node<'a>) -> Option<Value> {
        if let Some(s) = node.as_statements_node() {
            return Some(s.body().iter().fold(Value::default(), |_, n| self.expr(frame, &n)));
        }
        if let Some(p) = node.as_parentheses_node() {
            return Some(p.body().map(|b| self.expr(frame, &b)).unwrap_or_default());
        }
        if let Some(i) = node.as_if_node() {
            self.expr(frame, &i.predicate());
            let before = frame.sent.now;
            let then = self.statements(frame, i.statements());
            let sent = std::mem::replace(&mut frame.sent.now, before);
            let otherwise = i.subsequent().map(|e| self.expr(frame, &e)).unwrap_or_default();
            frame.sent.now &= sent;
            return Some(then.or(otherwise));
        }
        if let Some(u) = node.as_unless_node() {
            self.expr(frame, &u.predicate());
            let before = frame.sent.now;
            let then = self.statements(frame, u.statements());
            let sent = std::mem::replace(&mut frame.sent.now, before);
            let otherwise = u.else_clause().map(|e| self.statements(frame, e.statements())).unwrap_or_default();
            frame.sent.now &= sent;
            return Some(then.or(otherwise));
        }
        if let Some(e) = node.as_else_node() {
            return Some(self.statements(frame, e.statements()));
        }
        if let Some(c) = node.as_case_node() {
            if let Some(p) = c.predicate() {
                self.expr(frame, &p);
            }
            let mut all = Value::default();
            let (before, mut sent) = (frame.sent.now, true);
            for when in c.conditions().iter().filter_map(|w| w.as_when_node()) {
                for cond in &when.conditions() {
                    self.expr(frame, &cond);
                }
                frame.sent.now = before;
                all = all.or(self.statements(frame, when.statements()));
                sent &= frame.sent.now;
            }
            frame.sent.now = before;
            let otherwise = c.else_clause().map(|e| self.statements(frame, e.statements())).unwrap_or_default();
            frame.sent.now &= sent;
            return Some(all.or(otherwise));
        }
        let either = node.as_and_node().map(|a| (a.left(), a.right())).or_else(|| node.as_or_node().map(|o| (o.left(), o.right())));
        if let Some((left, right)) = either {
            let l = self.expr(frame, &left);
            // The right side may not run.
            let before = frame.sent.now;
            let r = self.expr(frame, &right);
            frame.sent.now = before;
            return Some(l.or(r));
        }
        if let Some(b) = node.as_begin_node() {
            return Some(self.begin_expr(frame, &b));
        }
        if let Some(r) = node.as_rescue_modifier_node() {
            let (before, rolled) = (frame.sent.now, frame.sent.rolled);
            let v = self.expr(frame, &r.expression());
            let caught = if frame.sent.rolled && !rolled { Caught::Rollback(None) } else { Caught::Other };
            // It rescues `StandardError`, a rollback too.
            frame.sent.rolled = rolled;
            let sent = std::mem::replace(&mut frame.sent.now, before);
            self.rescues.push(caught);
            let v = v.or(self.expr(frame, &r.rescue_expression()));
            self.rescues.pop();
            frame.sent.now &= sent;
            return Some(v);
        }
        // `next` and `break` leave the block they are in, as `return` leaves the method.
        let leaves = node.as_next_node().map(|n| n.arguments()).or_else(|| node.as_break_node().map(|b| b.arguments()));
        if let Some(arguments) = leaves {
            self.arguments(frame, arguments);
            frame.sent.left |= !frame.sent.now;
            frame.sent.now = true;
            return Some(Value::default());
        }
        if let Some(r) = node.as_return_node() {
            let v = self.arguments(frame, r.arguments());
            frame.returned = std::mem::take(&mut frame.returned).or(v.positional.into_iter().fold(Value::default(), Value::or));
            frame.sent.escaped |= !frame.sent.now;
            frame.sent.now = true;
            return Some(Value::default());
        }
        if let Some(y) = node.as_yield_node() {
            let args = self.arguments(frame, y.arguments());
            return Some(self.yield_to(frame, args));
        }
        if let Some(sup) = node.as_super_node() {
            let args = self.arguments(frame, sup.arguments());
            let block = self.handed_with(frame, sup.block());
            return Some(self.call_super(frame, args, block, &sup.location()));
        }
        if let Some(sup) = node.as_forwarding_super_node() {
            let args = forwarded(frame);
            let block = sup.block().map_or_else(|| self.handed_with(frame, None), Handed::Block);
            return Some(self.call_super(frame, args, block, &sup.location()));
        }
        None
    }

    /// `super`: the method the frame's own one overrides, in the chain of the class `self` runs on, runs on
    /// `self` (Rule 1.12). One the code does not define (the superclass is a library's) is an `unresolved-call` gap,
    /// and the box makes its result from what it hands it (Rule 1.6).
    fn call_super(&mut self, frame: &mut Frame<'a>, args: Args, block: Handed<'a>, at: &Location<'_>) -> Value {
        let (name, defined) = frame.def.clone();
        let sep = if defined { "." } else { "#" };
        let written = format!("super {}{sep}{name}", frame.owner.as_deref().unwrap_or_default());
        // An instance method overriding an association's reader reaches it (`def comments; super.where(…)`), on an
        // object only: a module's method run on the class itself (`extend`) does not.
        if let (Some(me), Some(owner), false, false) = (frame.me.as_deref(), frame.owner.as_deref(), defined, frame.singleton)
            && let Some(assoc) = self.index.association_above(me, owner, &name)
        {
            let this = frame.this.clone();
            if let Some(v) = self.association(frame, (None, at), assoc, &name, &this, &args) {
                return v;
            }
        }
        let found = match (frame.me.as_deref(), frame.owner.as_deref()) {
            (Some(me), Some(owner)) => self.index.above(me, frame.singleton, (owner, defined), &name),
            _ => Found::None,
        };
        match found {
            Found::One(callee) => {
                let this = frame.this.clone();
                return self.call_method(frame, callee, this, args, at, block);
            }
            Found::Several(n) => {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {written} is defined in {n} files")));
            }
            Found::None => {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {written} reaches no method of the code")));
            }
        }
        let deps = frame.this.data.iter().copied().chain(args.data()).collect();
        Value::of(self.made(frame, deps, at, Some("super()".to_owned())))
    }

    fn statements(&mut self, frame: &mut Frame<'a>, s: Option<ruby_prism::StatementsNode<'a>>) -> Value {
        s.map(|s| self.expr(frame, &s.as_node())).unwrap_or_default()
    }

    /// A value about to be bound to a name: a hash read is then a projection, a part of what it reads (Rule 4.4).
    fn bound(&mut self, frame: &mut Frame<'a>, node: &Node<'a>) -> Value {
        if let Some(c) = node.as_call_node()
            && let Some((key, optional)) = hash_read(&c)
            && let Some(receiver) = c.receiver()
        {
            if let Some(part) = self.field_part(frame, &receiver, &key, optional) {
                self.arguments(frame, c.arguments());
                return part;
            }
            let whole = self.expr(frame, &receiver);
            self.arguments(frame, c.arguments());
            return self.project(&whole, &key, optional);
        }
        self.expr(frame, node)
    }

    /// A hash literal's keys and what they hold; `by_key` names each new value by its key (Rule 2.5).
    fn hash(&mut self, frame: &mut Frame<'a>, elements: &ruby_prism::NodeList<'a>, by_key: bool) -> Value {
        let mut out = Value::default();
        for e in elements {
            if let Some(assoc) = e.as_assoc_node() {
                let v = self.expr(frame, &assoc.value());
                if let Some(key) = key_text(&assoc.key()) {
                    if by_key {
                        for &d in &v.data {
                            self.local(frame, d, &key, true);
                        }
                    }
                    out.data.extend(v.data.iter().copied());
                    out.fields.insert(key, v);
                } else {
                    out.data.extend(v.data);
                }
            } else if let Some(splat) = e.as_assoc_splat_node() {
                let v = splat.value().map(|n| self.expr(frame, &n)).unwrap_or_default();
                out.data.extend(v.data);
            }
        }
        out
    }

    /// What a call is handed. A hash literal or bare keywords handed to a call are what they hold (Rule 2.5).
    fn arguments(&mut self, frame: &mut Frame<'a>, args: Option<ArgumentsNode<'a>>) -> Args {
        let mut out = Args::default();
        for a in args.into_iter().flat_map(|a| a.arguments().iter()) {
            if let Some(k) = a.as_keyword_hash_node() {
                out.keywords = Some(self.hash(frame, &k.elements(), true));
            } else if let Some(h) = a.as_hash_node() {
                let v = self.hash(frame, &h.elements(), true);
                out.positional.push(v);
            } else {
                let v = self.expr(frame, &unsplat(a));
                out.positional.push(v);
            }
        }
        out
    }

    /// An inline hash read (`h[:k]`, `h.fetch(:k)`, `h.dig(:k)`) is the hash: what a literal put under the key, else
    /// the hash itself (Rule 4.4). A store's key is a part of its datum, read from the store (Rule 3.3), and a key of
    /// the request's `params` is its part, bound or not: what the Client sent under it. `None` for any other call.
    fn key_read(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>) -> Option<Value> {
        let (key, optional) = hash_read(c)?;
        let receiver = c.receiver()?;
        if let Some(part) = self.field_part(frame, &receiver, &key, optional) {
            self.arguments(frame, c.arguments());
            return Some(part);
        }
        let whole = self.expr(frame, &receiver);
        self.arguments(frame, c.arguments());
        if let Some(d) = self.request_part(&whole) {
            return Some(Value::of(self.param(d, &key, optional)));
        }
        Some(whole.fields.get(&key).cloned().unwrap_or(whole))
    }

    /// The one datum of `v` when it is the request's `params` or a part of it, however deep (`params[:post]`): for
    /// a copy `permit` made, what it copies.
    fn request_part(&self, v: &Value) -> Option<D> {
        let params = self.params?;
        let d = *v.data.first().filter(|_| v.data.len() == 1)?;
        let d = self.permitted.get(&d).copied().unwrap_or(d);
        let mut at = d;
        while at != params {
            let (parent, false) = self.parts.data.get(at)?.part_of? else { return None };
            at = parent;
        }
        Some(d)
    }

    /// Part `key` of `d`, the request's `params` or a part of it, named for its key.
    fn param(&mut self, d: D, key: &str, optional: bool) -> D {
        let part = self.part(d, key, false, optional);
        if let Some(x) = self.parts.data.get_mut(part) {
            x.name.get_or_insert_with(|| key.to_owned());
        }
        part
    }

    /// Strong parameters and `dig` on the request's `params` or a part of it (`this`): `require(:post)`, `expect(:id)`
    /// and `expect(post: [...])` are that key's part, `permit` makes a copy of it (`permit!` marks it and hands it
    /// back), and `dig(:post, :title)` is a part of a part, optional.
    fn params_call(&mut self, frame: &Frame<'a>, c: &CallNode<'a>, this: &Value) -> Option<Value> {
        let d = self.request_part(this)?;
        let args: Vec<Node<'_>> = c.arguments().iter().flat_map(|a| a.arguments().iter()).collect();
        let first = || -> Option<String> {
            let arg = args.first().filter(|_| args.len() == 1)?;
            key_text(arg).or_else(|| {
                let hash = arg.as_keyword_hash_node()?;
                let pairs: Vec<Node<'_>> = hash.elements().iter().collect();
                let [pair] = pairs.as_slice() else { return None };
                key_text(&pair.as_assoc_node()?.key())
            })
        };
        match text(&c.name()).as_str() {
            "permit" => {
                let copy = self.copy(frame, this.clone(), None, "permit", &c.location());
                self.permitted.extend(copy.data.iter().map(|&made| (made, d)));
                Some(copy)
            }
            "permit!" => Some(this.clone()),
            "require" | "expect" => Some(Value::of(self.param(d, &first()?, false))),
            "dig" if args.len() > 1 => {
                let keys = args.iter().map(key_text).collect::<Option<Vec<_>>>()?;
                Some(Value::of(keys.iter().fold(d, |at, key| self.param(at, key, true))))
            }
            _ => None,
        }
    }

    /// The request's `params`, which the use case's actor gave an action, for `params` with no receiver that the code
    /// does not define, read while `self` is a controller (a mailer's `params` are its own): the box reads them, so
    /// the box calling it hands them to it.
    fn request_params(&self, frame: &mut Frame<'a>, c: &CallNode<'a>, name: &str, found: &Found<'_>) -> Option<D> {
        let d = self.params.filter(|_| {
            !frame.singleton
                && c.arguments().is_none()
                && name == "params"
                && matches!(found, Found::None)
                && frame.me.as_deref().is_some_and(|o| self.index.controller(o))
        })?;
        frame.request = true;
        frame.inset.insert(d);
        Some(d)
    }

    /// A call with no receiver, or on `self`: one of `self`'s methods, else a method defined at the top level.
    fn self_call(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, name: &str) -> Value {
        let at = c.location();
        let args = self.arguments(frame, c.arguments());
        let (owner, singleton) = (frame.me.clone(), frame.singleton);
        // `new` in a class's singleton method makes one of that class.
        if let Some(class) = owner.as_deref().filter(|_| singleton && name == "new") {
            let block = self.handed(frame, c);
            return self.construct(frame, class, args, &at, block);
        }
        if let (Some(owner), false) = (owner.as_deref(), singleton) {
            let this = frame.this.clone();
            if let Some(assoc) = self.index.association(owner, name)
                && let Some(v) = self.association(frame, (Some(c), &c.location()), assoc, name, &this, &args)
            {
                return v;
            }
        }
        let found = self.index.method(owner.as_deref(), singleton, name);
        if let (Found::None, Some(owner)) = (&found, owner.as_deref())
            && let Some(attr) = self.index.attr(owner, singleton, name)
        {
            return self.attr_call(frame, Field { owner, own: singleton, name: &attr.field }, attr.writes, args, &at, true);
        }
        let found = match found {
            // One defined at the top level runs on the `self` that called it.
            Found::None if owner.is_some() => match self.index.method(None, false, name) {
                Found::One(callee) => {
                    let on = owner.as_deref().and_then(|o| self.index.constant(None, o));
                    Found::One(Callee { on, own: singleton && on.is_some(), ..callee })
                }
                found => found,
            },
            found => found,
        };
        if let Some(d) = self.request_params(frame, c, name, &found) {
            return Value::of(d);
        }
        let this = frame.this.clone();
        if !singleton && matches!(found, Found::None) && owner.as_deref().is_some_and(|o| self.index.record(o)) && writes_attributes(name) {
            return self.changes(frame, c, &this, &args);
        }
        // Its keys are only needed for a call that leaves the code.
        let keyed = if matches!(found, Found::None) { self.self_keyed(owner.as_deref(), singleton) } else { Keyed::default() };
        // A model saving itself (`save`, `update(paid: true)`) runs its callbacks.
        let model = owner.clone().filter(|_| !singleton && matches!(found, Found::None));
        let written = format!("{}{name}", owner.map(|o| o + ".").unwrap_or_default());
        let got = self.reach(frame, c, found, this.clone(), args, &written, &keyed);
        self.model_callbacks(frame, model.as_deref(), &this, name, &c.location());
        got
    }

    fn call(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>) -> Value {
        let name = text(&c.name());
        let at = c.location();
        if let Some(v) = self.key_read(frame, c) {
            return v;
        }
        let receiver = c.receiver();
        if let Some(changed) = receiver.as_ref().and_then(|r| self.mutated(frame, r, &name)) {
            return self.mutation(frame, c, &changed);
        }
        // A call with no receiver, or on `self`, is one of `self`'s methods, else a method defined at the top level.
        if receiver.as_ref().is_none_or(|r| r.as_self_node().is_some()) {
            return self.self_call(frame, c, &name);
        }
        let Some(receiver) = receiver else { return Value::default() };
        let is_constant = receiver.as_constant_read_node().is_some() || receiver.as_constant_path_node().is_some();
        if let Some(class) = is_constant.then(|| self.index.constant(frame.owner.as_deref(), &constant(&receiver))).flatten() {
            let args = self.arguments(frame, c.arguments());
            return self.class_call(frame, c, class, Value::default(), args);
        }
        let this = self.expr(frame, &receiver);
        let args = self.arguments(frame, c.arguments());
        if let Some(v) = self.params_call(frame, c, &this) {
            return v;
        }
        if let Some(class) = this.itself.clone() {
            if let Some(v) = self.over_records(frame, c, &class, &this, &name) {
                return v;
            }
            if let Some(v) = self.on_relation(frame, c, &class, &this, &name, &at) {
                return v;
            }
            // A relation's own call is its model's (`Order.where(…).first`), made on what the relation holds.
            let relation = Value { data: this.data, ..Value::default() };
            return self.class_call(frame, c, &class, relation, args);
        }
        let classes = self.own_classes(&this);
        // A value of one of Ruby's own classes that the code adds this method to runs it, as a field's does.
        if let Some(class) = Self::only(classes.as_ref()).filter(|_| this.class.is_none()) {
            let found = self.index.method(Some(&class), false, &name);
            if !matches!(found, Found::None) {
                let this = Value { class: Some(class.clone()), ..this };
                return self.reach(frame, c, found, this, args, &format!("{class}#{name}"), &Keyed::default());
            }
        }
        let own = self.adds_none(classes.as_ref(), &name);
        if let Some(class) = this.class.clone() {
            if let Some(assoc) = self.index.association(&class, &name)
                && let Some(v) = self.association(frame, (Some(c), &c.location()), assoc, &name, &this, &args)
            {
                return v;
            }
            let found = self.index.method(Some(&class), false, &name);
            if !matches!(found, Found::None) {
                return self.reach(frame, c, found, this, args, &format!("{class}#{name}"), &Keyed::default());
            }
            if let Some(attr) = self.index.attr(&class, false, &name) {
                let on_self = holds_self(frame, &receiver);
                return self.attr_call(frame, Field { owner: &class, own: false, name: &attr.field }, attr.writes, args, &at, on_self);
            }
            if self.index.record(&class) && writes_attributes(&name) {
                return self.changes(frame, c, &this, &args);
            }
        } else if let Some(path) = this.path.clone().filter(|p| is_constant || self.goes_to_catalog(frame, c, p, &name)) {
            return self.on_outside(frame, c, &receiver, &this, &args, path);
        } else if self.index.has_instance_method(&name) && !is_constant && !own {
            self.may_be_the_codes(frame, &receiver, &name);
        }
        if this.class.is_none()
            && !is_constant
            && !this.data.is_empty()
            && mutates(&name)
            && (own || !self.index.has_instance_method(&name))
        {
            return self.changes(frame, c, &this, &args);
        }
        if COPIES.contains(&name.as_str()) && !is_constant {
            return self.copy(frame, this, Self::only(classes.as_ref()), &name, &at);
        }
        if SAME.contains(&name.as_str()) {
            let yielded = self.yields(&name, Some(&this), &args);
            self.block(frame, c, yielded);
            return this;
        }
        let keyed = this.class.as_deref().map_or_else(Keyed::default, |class| self.class_keyed(class, false));
        let got = self.outside(frame, c, Some(&this), &args, &keyed);
        // Saving one of a model's objects (`@story.save`) runs the model's callbacks on it.
        self.model_callbacks(frame, this.class.as_deref(), &this, &name, &c.location());
        got
    }

    /// A block Ruby's own method runs over the records of `this`, a relation of the model `class` (`OVER`): it is
    /// yielded each of them, one of the model's objects. `None`: no such method, no block, or no model.
    fn over_records(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, class: &str, this: &Value, name: &str) -> Option<Value> {
        let (_, hands) = OVER.iter().find(|(n, _)| *n == name)?;
        if c.block().is_none() || !self.index.record(class) {
            return None;
        }
        let record = Value { class: Some(class.to_owned()), ..self.element(this) };
        let value = if let Some(method) = symbol_block(c) {
            // `each(&:pay)` is `{ |o| o.pay }`, which may run on no record: what it sends is not sent on every path.
            let sent = frame.sent.now;
            let value = self.on_record(frame, c, class, &record, &method);
            frame.sent.now = sent;
            value
        } else {
            let yielded = if name == "each_with_index" { vec![record.clone(), Value::default()] } else { vec![record.clone()] };
            self.block(frame, c, yielded)
        };
        // An Array is a datum of its own, one of Ruby's, not a relation, and its elements' class is not kept (Not yet).
        let array = |walk: &mut Self, from: BTreeSet<D>| {
            let d = walk.made(frame, from, &c.location(), Some(format!("{name}()")));
            walk.ruby_own.insert(d, "Array".to_owned());
            Value::of(d)
        };
        Some(match hands {
            Over::Block => array(self, value.data),
            // The records kept, as the block decided.
            Over::Kept => array(self, this.data.iter().chain(&value.data).copied().collect()),
            Over::Record => record,
            Over::Relation => this.clone(),
        })
    }

    /// The method `name` called on `record`, one of `class`'s objects, at `c` whose block names it (`each(&:save)`), as
    /// `record.name` is: the class's method, its attribute reader, else the catalog's call with the model's callbacks.
    fn on_record(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, class: &str, record: &Value, name: &str) -> Value {
        let at = c.location();
        if let Some(assoc) = self.index.association(class, name)
            && let Some(v) = self.association(frame, (Some(c), &at), assoc, name, record, &Args::default())
        {
            return v;
        }
        match self.index.method(Some(class), false, name) {
            // `&:pay` is the block `each` is given: `pay` is given none.
            Found::One(callee) => return self.call_method(frame, callee, record.clone(), Args::default(), &at, Handed::None),
            Found::Several(n) => {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {class}#{name} is defined in {n} files")));
                return self.outside_named(frame, c, name, Some(record), &Args::default(), &Keyed::default());
            }
            Found::None => {}
        }
        if let Some(attr) = self.index.attr(class, false, name).filter(|a| !a.writes) {
            return self.attr_call(frame, Field { owner: class, own: false, name: &attr.field }, false, Args::default(), &at, false);
        }
        let keyed = self.class_keyed(class, false);
        let got = self.outside_named(frame, c, name, Some(record), &Args::default(), &keyed);
        self.model_callbacks(frame, Some(class), record, name, &at);
        got
    }

    /// The association `name` read on `this`, one of `class`'s objects (`story.comments`, `comment.user`): its model's
    /// records are asked of whoever `Base.all` is asked of, given the record, and the answer is a relation of the
    /// model (`has_many`) or one of its objects; one naming no model of the code's (polymorphic, or a class it does not
    /// define) hands back something of no known class, made from the record and its arguments. `None`: no association
    /// of that name, or no catalog entry for the model's `all`.
    fn association(
        &mut self,
        frame: &mut Frame<'a>,
        site: (Option<&CallNode<'a>>, &Location<'_>),
        assoc: Association<'a>,
        name: &str,
        this: &Value,
        args: &Args,
    ) -> Option<Value> {
        // One naming no model the code defines still answers, as Rails' reader does: with something made from the record
        // and what it is given, of no known class.
        let Some(model) = assoc.model else {
            let deps = this.data.iter().copied().chain(args.data()).collect();
            return Some(Value::of(self.made(frame, deps, site.1, Some(format!("{name}()")))));
        };
        let keyed = self.class_keyed(model, true);
        let keys: Vec<(String, String)> = keyed
            .under
            .iter()
            .filter_map(|path| path.split_first())
            .map(|(module, rest)| (module.clone(), rest.iter().map(String::as_str).chain(["all"]).collect::<Vec<_>>().join(".")))
            .collect();
        for (module, function) in &keys {
            if let Applied::Value(v) = self.catalog_call(frame, site, (name, module, function), Some(this), args, &keyed) {
                return Some(if assoc.many { v } else { Value { class: Some(model.to_owned()), itself: None, ..v } });
            }
        }
        None
    }

    /// Ruby's own method that hands back the relation `this` of `class` (`tap`), or a copy of it (`dup`), when the class
    /// defines no method of its own of that name. `None`: any other call.
    fn on_relation(
        &mut self,
        frame: &mut Frame<'a>,
        c: &CallNode<'a>,
        class: &str,
        this: &Value,
        name: &str,
        at: &Location<'_>,
    ) -> Option<Value> {
        if !matches!(self.index.method(Some(class), true, name), Found::None) {
            return None;
        }
        match name {
            "freeze" | "itself" | "tap" => {
                self.block(frame, c, vec![this.clone()]);
                Some(this.clone())
            }
            "then" | "yield_self" => Some(self.block(frame, c, vec![this.clone()])),
            _ if COPIES.contains(&name) => {
                let copy = self.copy(frame, Value { data: this.data.clone(), ..Value::default() }, None, name, at);
                Some(Value { itself: Some(class.to_owned()), ..copy })
            }
            _ => None,
        }
    }

    /// A call on `class`, one of the code's, made on `this` (what a relation holds, when it is one of the class's
    /// relations): `new` makes one of its objects, else its own method, attribute or, when it defines neither, a call
    /// its outside ancestors key.
    fn class_call(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, class: &str, this: Value, args: Args) -> Value {
        let name = text(&c.name());
        let at = c.location();
        if name == "new" {
            let block = self.handed(frame, c);
            return self.construct(frame, class, args, &at, block);
        }
        let found = self.index.method(Some(class), true, &name);
        if let (Found::None, Some(attr)) = (&found, self.index.attr(class, true, &name)) {
            return self.attr_call(frame, Field { owner: class, own: true, name: &attr.field }, attr.writes, args, &at, false);
        }
        let none = matches!(found, Found::None);
        let keyed = if none { self.class_keyed(class, true) } else { Keyed::default() };
        let got = self.reach(frame, c, found, this, args, &format!("{class}.{name}"), &keyed);
        // `Story.create(…)` saves the object it makes, which runs its callbacks.
        if none && matches!(name.as_str(), "create" | "create!") {
            self.model_callbacks(frame, Some(class), &got, &name, &c.location());
        }
        got
    }

    /// A call of `name` on `receiver`, an object of no known class: it may be one of the code's whose method has this
    /// name, a `dynamic-dispatch` gap.
    fn may_be_the_codes(&mut self, frame: &Frame<'a>, receiver: &Node<'_>, name: &str) {
        let what: String = String::from_utf8_lossy(receiver.location().as_slice()).split_whitespace().collect();
        self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}.{name}")));
    }

    /// The keys of a call `class` does not define, on the class itself when `own`, else on one of its objects: its
    /// outside ancestors'.
    fn class_keyed(&self, class: &str, own: bool) -> Keyed {
        Keyed { under: self.outside_under(class, own), listed: false, class: own.then(|| class.to_owned()), on: Some(class.to_owned()) }
    }

    /// A call on `this`, an outside constant or what a call on one handed back, keyed by its `path`. `X.new` for a
    /// class the code does not define makes an object of one of Ruby's own classes (`Set.new`), or a library's, whose
    /// calls are keyed by the class.
    fn on_outside(
        &mut self,
        frame: &mut Frame<'a>,
        c: &CallNode<'a>,
        receiver: &Node<'a>,
        this: &Value,
        args: &Args,
        path: Vec<String>,
    ) -> Value {
        let is_constant = receiver.as_constant_read_node().is_some() || receiver.as_constant_path_node().is_some();
        let name = text(&c.name());
        // `tap` and its kind hand back the object itself, still keyed.
        if SAME.contains(&name.as_str()) {
            let yielded = self.yields(&name, Some(this), args);
            self.block(frame, c, yielded);
            return this.clone();
        }
        if !(is_constant && name == "new") {
            return self.outside(frame, c, Some(this), args, &Keyed { under: vec![path], listed: true, ..Keyed::default() });
        }
        let mut made = self.outside(frame, c, Some(this), args, &Keyed::default());
        let class = constant(receiver);
        self.ruby_own.extend(made.data.iter().map(|&d| (d, class.clone())));
        let standard = path.first().is_some_and(|m| STANDARD.contains(&m.as_str()));
        made.path = (!RUBY_CLASSES.contains(&class.as_str()) && !standard).then_some(path);
        made
    }

    /// The keys of a call with no receiver, or on `self`, that no class of the code defines: `owner`'s outside
    /// ancestors (its own when `singleton`), else `Kernel` (`puts`).
    fn self_keyed(&self, owner: Option<&str>, singleton: bool) -> Keyed {
        let mut under = owner.map(|o| self.outside_under(o, singleton)).unwrap_or_default();
        under.push(vec!["Kernel".to_owned()]);
        Keyed { under, listed: false, class: owner.filter(|_| singleton).map(str::to_owned), on: owner.map(str::to_owned) }
    }

    /// The path the catalog keys calls on the constant `node` by, when the code does not define it: its names
    /// (`Net::HTTP` is `["Net", "HTTP"]`). None for one the code defines, and for one it gives a value (`LIMIT =
    /// 5`), which is no class, each looked up from where it is written.
    fn outside_path(&self, frame: &Frame<'a>, node: &Node<'_>) -> Option<Vec<String>> {
        let written = constant(node);
        let nesting = frame.owner.as_deref();
        if self.index.constant(nesting, &written).is_some() || self.index.is_value(nesting, &written) {
            return None;
        }
        Some(written.split("::").map(str::to_owned).collect())
    }

    /// Lists `c`, a call of `name` on what an outside call handed back keyed `path`, for a person to teach when it is
    /// one of Ruby's own mutators on a library's value (`Subscription.retrieve(id).delete`) that no entry covers, and
    /// says whether the call goes to the catalog: such a mutator, or a copy, is Ruby's (Rule 5.2), unless an entry
    /// covers the call. A copy is never listed: no library is asked for it.
    fn goes_to_catalog(&mut self, frame: &Frame<'a>, c: &CallNode<'a>, path: &[String], name: &str) -> bool {
        if !(mutates(name) || COPIES.contains(&name)) || self.covered(path, name) {
            return true;
        }
        if let Some((module, rest)) = path.split_first()
            && !STANDARD.contains(&module.as_str())
            && !COPIES.contains(&name)
        {
            let function = rest.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(".");
            if !self.leads_on(module, &function) {
                self.unknown(frame, c, module, &function);
            }
        }
        false
    }

    /// Whether some catalog entry covers `name` called on what `path` keys.
    fn covered(&self, path: &[String], name: &str) -> bool {
        let Some((module, rest)) = path.split_first() else { return false };
        let function = rest.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(".");
        let c = self.catalog;
        c.exchange_entry(module, &function).is_some()
            || c.sink(module, &function).is_some()
            || c.fluent_entry(module, &function).is_some()
            || c.ignore_entry(module, &function).is_some()
    }

    /// The paths of the outside classes and modules `owner`'s methods (its own when `own`) may come from, nearest
    /// first (`["ActiveRecord", "Base"]`).
    fn outside_under(&self, owner: &str, own: bool) -> Vec<Vec<String>> {
        self.index.outside_ancestors(owner, own).into_iter().map(|x| x.split("::").map(str::to_owned).collect()).collect()
    }

    /// What a call is made on, for finding the method it reaches: the frame's own object or class, a class
    /// named by a constant, or an object of a known class. `None`: one of no known class.
    fn receiver(&mut self, frame: &mut Frame<'a>, receiver: &Node<'a>) -> Option<Receiver> {
        if receiver.as_self_node().is_some() {
            return Some(Receiver::Myself);
        }
        if receiver.as_constant_read_node().is_some() || receiver.as_constant_path_node().is_some() {
            return self.index.constant(frame.owner.as_deref(), &constant(receiver)).map(|c| Receiver::Class(c.to_owned()));
        }
        let this = self.expr(frame, receiver);
        this.class.clone().map(|class| Receiver::Object(class, this))
    }

    /// `this[keys] op= value` on an object whose class the code gives `[]=`: its `[]` runs, if the code gives it
    /// one, then `writer` is handed the keys and what `op` makes from what `[]` gave and `value`.
    #[expect(clippy::too_many_arguments, reason = "the parts of one index write, each read where it is written")]
    fn index_compound(
        &mut self,
        frame: &mut Frame<'a>,
        class: &str,
        writer: Callee<'a>,
        this: Value,
        keys: Args,
        value: Value,
        at: &Location<'_>,
    ) -> Value {
        let old = match self.index.method(Some(class), false, "[]") {
            Found::One(reader) => self.call_method(frame, reader, this.clone(), keys.clone(), at, Handed::None),
            // Ruby's own `[]`, on a value of one of Ruby's own classes, whoever holds it, hands back an element of it.
            _ if RUBY_CLASSES.contains(&class) => self.element(&this),
            _ => Value::default(),
        };
        let new = old.or(value);
        let mut args = keys;
        args.positional.push(new.clone());
        self.call_method(frame, writer, this, args, at, Handed::None);
        new
    }

    /// `this.dup` or `this.clone`: a shallow copy the box makes, so its parts are the original's parts, of the
    /// original's class.
    fn copy(&mut self, frame: &Frame<'a>, this: Value, class: Option<String>, name: &str, at: &Location<'_>) -> Value {
        let copy = self.made(frame, this.data.clone(), at, Some(format!("{name}()")));
        if let Some(class) = class {
            self.ruby_own.insert(copy, class);
        }
        Value { data: BTreeSet::from([copy]), ..this }
    }

    /// `x op= v` on `target`'s `x`: the reader runs, then the writer is handed what `op` makes from what it gave
    /// and `value`. Each is a `def`, else an attr, whose field is read or written (Rule 3); an attr's write is
    /// from `value` alone, as for a field's own `@x += v`, and `gives` the field what the assignment does
    /// (`field_write`). What the write gives back.
    fn compound_write(
        &mut self,
        frame: &mut Frame<'a>,
        target: &Receiver,
        method: &str,
        value: &Value,
        at: &Location<'_>,
        gives: Gives,
    ) -> Value {
        let (owner, own, this) = match target {
            Receiver::Myself => (frame.me.clone(), frame.singleton, frame.this.clone()),
            Receiver::Class(class) => (Some(class.clone()), true, Value::default()),
            Receiver::Object(class, this) => (Some(class.clone()), false, this.clone()),
        };
        let on_self = matches!(target, Receiver::Myself);
        let sep = if own { "." } else { "#" };
        let old = match self.index.method(owner.as_deref(), own, method) {
            Found::One(reader) => self.call_method(frame, reader, this.clone(), Args::default(), at, Handed::None),
            Found::None if let Some((o, attr)) = self.attr_of(owner.as_deref(), own, method) => {
                self.attr_call(frame, Field { owner: &o, own, name: &attr.field }, false, Args::default(), at, on_self)
            }
            found => self.unresolved(frame, found, owner.as_deref(), sep, method),
        };
        let new = old.or(value.clone());
        let writer = format!("{method}=");
        match self.index.method(owner.as_deref(), own, &writer) {
            Found::One(callee) => {
                self.call_method(frame, callee, this, Args { positional: vec![new.clone()], keywords: None }, at, Handed::None);
            }
            Found::None if let Some((o, attr)) = self.attr_of(owner.as_deref(), own, &writer) => {
                self.field_write(frame, &Field { owner: &o, own, name: &attr.field }, value, at, on_self, gives);
            }
            found => {
                self.unresolved(frame, found, owner.as_deref(), sep, &writer);
            }
        }
        new
    }

    /// A method `found` names more than one of: a gap, as for a call (`reach`). Nothing comes back.
    fn unresolved(&mut self, frame: &Frame<'a>, found: Found<'a>, owner: Option<&str>, sep: &str, method: &str) -> Value {
        if let Found::Several(n) = found {
            let written = owner.map_or_else(|| method.to_owned(), |o| format!("{o}{sep}{method}"));
            self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {written} is defined in {n} files")));
        }
        Value::default()
    }

    /// The `attr_*` method `name` of `owner` (its own when `own`), with the owner.
    fn attr_of(&self, owner: Option<&str>, own: bool, name: &str) -> Option<(String, AttrCall)> {
        let owner = owner?;
        Some((owner.to_owned(), self.index.attr(owner, own, name)?))
    }

    /// A call an `attr_*` method answers: a read of its field, or with `writes` a write of the value it is
    /// handed, which the call gives back. No box runs: the caller reads or writes the store (Rule 3).
    fn attr_call(&mut self, frame: &mut Frame<'a>, field: Field<'_>, writes: bool, args: Args, at: &Location<'_>, on_self: bool) -> Value {
        if !writes {
            let read = self.field_read(frame, &field, at).unwrap_or_default();
            if !field.own {
                Self::hold(frame, &read, on_self);
            }
            return read;
        }
        let value = args.positional.into_iter().next().unwrap_or_default();
        self.field_write(frame, &field, &value, at, on_self, Gives::Value);
        value
    }

    /// The call `c` to what `found` names, or, when it names no single method, a call that leaves the code.
    #[expect(clippy::too_many_arguments, reason = "a call's parts as written and as looked up; a struct would only rename them")]
    fn reach(
        &mut self,
        frame: &mut Frame<'a>,
        c: &CallNode<'a>,
        found: Found<'a>,
        this: Value,
        args: Args,
        written: &str,
        keyed: &Keyed,
    ) -> Value {
        match found {
            Found::One(callee) => {
                let block = self.handed(frame, c);
                self.call_method(frame, callee, this, args, &c.location(), block)
            }
            Found::Several(n) => {
                self.parts.gaps.insert((frame.id.clone(), format!("unresolved-call {written} is defined in {n} files")));
                self.outside(frame, c, Some(&this), &args, &Keyed::default())
            }
            Found::None => self.outside(frame, c, Some(&this), &args, keyed),
        }
    }

    /// `Class.new(…)`: the box makes the object from what it is given (Rule 1.7), and the class's `initialize`
    /// runs on it.
    fn construct(&mut self, frame: &mut Frame<'a>, class: &str, args: Args, at: &Location<'_>, block: Handed<'a>) -> Value {
        let d = self.made(frame, args.data().collect(), at, Some(format!("{class}.new()")));
        let object = Value { class: Some(class.to_owned()), ..Value::of(d) };
        if let Found::One(init) = self.index.method(Some(class), false, "initialize") {
            self.call_method(frame, init, object.clone(), args, at, block);
        }
        object
    }

    /// A call that leaves the code. The catalog says what it means under the first of its `keyed` names an entry
    /// covers (Rules 6.3, 6.7, 6.8, 6.12). Else the box makes its result from what it hands the call (Rule 1.6), and
    /// the block it is given runs where it is written, with an element of the receiver (Rule 1.17). A call on an
    /// outside constant, or on what one handed back, that no entry covers or dismisses hands back what the next call
    /// is keyed by (`Rails.logger`, then `logger.info`), and is listed for a person to teach unless an entry goes on
    /// from it.
    fn outside(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, receiver: Option<&Value>, args: &Args, keyed: &Keyed) -> Value {
        self.outside_named(frame, c, &text(&c.name()), receiver, args, keyed)
    }

    /// `outside` for the method `name` made at `c`: `c`'s own, or one its block names (`each(&:save)`: `save`).
    fn outside_named(
        &mut self,
        frame: &mut Frame<'a>,
        c: &CallNode<'a>,
        name: &str,
        receiver: Option<&Value>,
        args: &Args,
        keyed: &Keyed,
    ) -> Value {
        let keys: Vec<(&str, String)> = keyed
            .under
            .iter()
            .filter_map(|path| path.split_first())
            .map(|(module, rest)| (module.as_str(), rest.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(".")))
            .collect();
        let mut ignored = false;
        for (module, function) in &keys {
            match self.catalog_call(frame, (Some(c), &c.location()), (name, module, function), receiver, args, keyed) {
                Applied::Value(v) => return v,
                Applied::Ignored => {
                    ignored = true;
                    break;
                }
                Applied::None => {}
            }
        }
        let mut deps: BTreeSet<D> = receiver.iter().flat_map(|r| r.data.iter().copied()).collect();
        deps.extend(args.data());
        let yielded = self.yields(name, receiver, args);
        deps.extend(self.block(frame, c, yielded).data);
        let mut made = Value::of(self.made(frame, deps, &c.location(), Some(format!("{name}()"))));
        if let (Some((module, function)), Some(path)) = (keys.first(), keyed.under.first())
            && keyed.listed
            && !ignored
        {
            if !self.leads_on(module, function) && !STANDARD.contains(module) {
                self.unknown(frame, c, module, function);
            }
            made.path = Some(path.iter().cloned().chain([name.to_owned()]).collect());
        }
        made
    }

    /// What the catalog makes of the method `name` made at `c`, keyed `module` / `function`: an actor answers it (Rule
    /// 6.7), with an object of `class` when it is a class's own call, a sink takes its payload (Rules 6.3 and 6.8), a
    /// fluent method hands back its receiver with what it was given (Rule 6.12), or an entry dismisses it. A keyword
    /// argument counts as the last argument. The block it is given runs, with an element of an actor's answer.
    fn catalog_call(
        &mut self,
        frame: &mut Frame<'a>,
        (c, at): (Option<&CallNode<'a>>, &Location<'_>),
        (name, module, function): (&str, &str, &str),
        receiver: Option<&Value>,
        args: &Args,
        keyed: &Keyed,
    ) -> Applied {
        let class = keyed.class.as_deref();
        let catalog = self.catalog;
        let mut given: BTreeSet<D> = receiver.iter().flat_map(|r| r.data.iter().copied()).collect();
        given.extend(args.data());
        let model = class.filter(|m| self.index.record(m));
        let fluent = catalog.fluent_entry(module, function);
        // A query that starts a relation of a model (`Order.order(:id)`, not one chained on a relation) asks for its
        // records whoever the model's `all` is asked of.
        let starts = model.is_some() && fluent.is_some() && receiver.is_none_or(|r| r.data.is_empty());
        let asked = match (catalog.exchange_entry(module, function), fluent) {
            (Some(x), _) => Some(("exchange", &x.function, &x.actor)),
            (None, Some(f)) if starts => catalog.exchange_entry(module, "Base.all").map(|all| ("fluent", &f.function, &all.actor)),
            _ => None,
        };
        if let Some((kind, entry, actor)) = asked {
            self.hit(frame, kind, module, entry, at);
            self.parts.data.push(Datum {
                deps: given.clone(),
                at: Some(format!("{}:{}", frame.file, line_of(at.start_line()))),
                site: Some(format!("{}:{}", frame.file, at.start())),
                hint: Some(format!("{name}()")),
                ..Datum::default()
            });
            let d = self.parts.data.len() - 1;
            self.actor_line(format!("actor {actor} : answers {function}"));
            self.exchange(frame, &format!("actor:{actor}"), given, BTreeSet::from([d]), at);
            self.with_function(function);
            self.name_model(module, Some(actor), keyed);
            frame.inset.insert(d);
            // A class's own query answers with one of its objects, or a model's with a relation of them (`RELATIONS`,
            // or a query that starts one), and yields its block the class's objects (`Order.find_each { |o| … }`).
            let relation = model.is_some() && (starts || function.rsplit('.').next().is_some_and(|m| RELATIONS.contains(&m)));
            let answer = if relation {
                Value { itself: class.map(str::to_owned), ..Value::of(d) }
            } else {
                Value { class: class.map(str::to_owned), ..Value::of(d) }
            };
            // A block Ruby's own method runs over the records (`Order.select { … }`) asks for them all: `c`'s own call
            // only, not a method its symbol block names (`each(&:select)`).
            if let Some(c) = c.filter(|c| text(&c.name()) == name)
                && let Some(model) = model.filter(|_| relation)
                && let Some(v) = self.over_records(frame, c, model, &answer, name)
            {
                return Applied::Value(v);
            }
            let each = Value { class: class.map(str::to_owned), ..self.element(&answer) };
            if let Some(c) = c {
                self.block(frame, c, vec![each]);
            }
            return Applied::Value(answer);
        }
        if let Some(sink) = catalog.sink(module, function) {
            self.hit(frame, "sink", module, &sink.function, at);
            self.sink_call(frame, sink, function, args, at);
            self.name_model(module, sink.actor.as_deref(), keyed);
            // A job enqueued by its class goes to the queue named for the class whose `perform` runs it
            // (`ReceiptJob.perform_later`, design: System view).
            if sink.actor.as_deref() == Some("Queue")
                && let Some(class) = class
            {
                let runs = match self.index.method(Some(class), false, "perform") {
                    Found::One(callee) => callee.fact.owner.as_deref().unwrap_or(class),
                    _ => class,
                };
                let queue = kebab_name(runs);
                if let Some(x) = self.parts.exchanges.last_mut() {
                    x.target = Some(queue);
                }
            }
            let yielded = self.yields(name, receiver, args);
            if let Some(c) = c {
                self.block(frame, c, yielded);
            }
            // What a sink hands back is not what it delivers, and an action's last `render` is what it returns: the
            // actor gets nothing back from it (Rule 6.12).
            return Applied::Value(Value::default());
        }
        if let Some(f) = catalog.fluent_entry(module, function) {
            self.hit(frame, "fluent", module, &f.function, at);
            let yielded = self.yields(name, receiver, args);
            if let Some(c) = c {
                self.block(frame, c, yielded);
            }
            // A query built on a model (`Order.where(…).limit(5)`) is a new relation of it, made from what it is given.
            if let Some(model) = model {
                let d = self.made(frame, given, at, Some(format!("{name}()")));
                return Applied::Value(Value { itself: Some(model.to_owned()), ..Value::of(d) });
            }
            let receiver = receiver.cloned().unwrap_or_default();
            return Applied::Value(Value { data: given, itself: class.map(str::to_owned), ..receiver });
        }
        if let Some(i) = catalog.ignore_entry(module, function) {
            self.hit(frame, "ignore", module, &i.function, at);
            return Applied::Ignored;
        }
        Applied::None
    }

    /// A call the catalog names a sink: it delivers its payload argument (Rule 6.3), to its own actor in an exchange
    /// that gives what the call was handed when it names one (Rule 6.8), else to the use case's actor through each
    /// caller.
    fn sink_call(&mut self, frame: &mut Frame<'a>, sink: &Sink, function: &str, args: &Args, at: &Location<'_>) {
        let list: Vec<&Value> = args.positional.iter().chain(&args.keywords).collect();
        let delivered = list.get(sink.payload).map(|a| a.data.clone()).unwrap_or_default();
        if let Some(actor) = &sink.actor {
            self.actor_line(format!("actor {actor} : receives {function}"));
            self.exchange(frame, &format!("actor:{actor}"), args.data().collect(), BTreeSet::new(), at);
            self.with_function(function);
        } else {
            let inputs = list.iter().enumerate().filter(|(i, _)| *i != sink.payload).flat_map(|(_, a)| a.data.iter().copied());
            self.parts.sink_inputs.extend(inputs);
            frame.delivered.extend(&delivered);
            frame.sent.now = true;
        }
        if !delivered.is_empty() {
            self.parts.delivers.entry(frame.id.clone()).or_default().extend(delivered);
        }
    }

    /// Whether some catalog entry keys a call that goes on from `module` / `function` (`logger.info` from `logger`).
    fn leads_on(&self, module: &str, function: &str) -> bool {
        let c = self.catalog;
        let keys = c.exchange.iter().map(|x| (&x.module, &x.function));
        let keys = keys.chain(c.sink.iter().map(|x| (&x.module, &x.function)));
        let keys = keys.chain(c.fluent.iter().map(|x| (&x.module, &x.function)));
        let keys = keys.chain(c.ignore.iter().map(|x| (&x.module, &x.function)));
        let head: Vec<&str> = function.split('.').collect();
        keys.into_iter().any(|(m, f)| {
            let names: Vec<&str> = f.split('.').collect();
            module_is(m, module)
                && names.len() > head.len()
                && names.iter().zip(&head).all(|(pattern, name)| *pattern == "*" || pattern == name)
        })
    }

    /// The catalog entry `module`'s `function` (its own key, `*` and all) applied at `at`.
    fn hit(&mut self, frame: &Frame<'a>, kind: &str, module: &str, function: &str, at: &Location<'_>) {
        let hit = Hit {
            site: format!("{}:{}", frame.file, line_of(at.start_line())),
            kind: kind.to_owned(),
            module: module.to_owned(),
            function: function.to_owned(),
            box_id: frame.id.clone(),
        };
        if !self.parts.hits.contains(&hit) {
            self.parts.hits.push(hit);
        }
    }

    /// A call no entry covers, listed once per line and key, with its keys narrowest first and its callee and
    /// arguments as written.
    fn unknown(&mut self, frame: &Frame<'a>, c: &CallNode<'a>, module: &str, function: &str) {
        let keys = widen(module, function);
        let site = format!("{}:{}", frame.file, line_of(c.location().start_line()));
        if self.parts.unknown.iter().any(|u| u.site == site && u.keys.first() == keys.first()) {
            return;
        }
        let whole = c.location();
        let end = c.message_loc().map_or_else(|| whole.end(), |m| m.end());
        let len = usize::try_from(end.saturating_sub(whole.start())).unwrap_or(usize::MAX);
        let callee = whole.as_slice().get(..len).unwrap_or_default();
        let args = c
            .arguments()
            .into_iter()
            .flat_map(|a| a.arguments().iter())
            .map(|a| one_line(&String::from_utf8_lossy(a.location().as_slice())));
        let call = UnknownCall {
            site,
            box_id: frame.id.clone(),
            keys,
            callee: one_line(&String::from_utf8_lossy(callee)),
            args: args.collect(),
            starts: Vec::new(),
        };
        self.parts.unknown.push(call);
    }

    fn actor_line(&mut self, line: String) {
        if !self.parts.actors.contains(&line) {
            self.parts.actors.push(line);
        }
    }

    /// The last exchange, a model's call to the Database through `ActiveRecord`, names the model it is made on: the
    /// table it reads or writes (`Database.Order`, design: System view). Another actor has no tables.
    fn name_model(&mut self, module: &str, actor: Option<&str>, keyed: &Keyed) {
        if module == "ActiveRecord"
            && actor == Some("Database")
            && let (Some(model), Some(x)) = (&keyed.on, self.parts.exchanges.last_mut())
        {
            x.model = Some(model.clone());
        }
    }

    /// The last exchange is a call of the catalog's `function`.
    fn with_function(&mut self, function: &str) {
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.function = Some(function.to_owned());
        }
    }

    /// What Ruby's own method `name` on `receiver` yields its block: the receiver (`tap`, `then`), an element and its
    /// index (`each_with_index`), an element and the memo it is handed (`each_with_object`), the memo and an element
    /// (`inject`, `reduce`; with no memo the first is an element too, already the second), and otherwise an element.
    fn yields(&mut self, name: &str, receiver: Option<&Value>, args: &Args) -> Vec<Value> {
        let each = receiver.map(|r| self.element(r)).unwrap_or_default();
        let memo = args.positional.first().cloned();
        match name {
            "tap" | "then" | "yield_self" => vec![receiver.cloned().unwrap_or_default()],
            "each_with_index" | "with_index" => vec![each, Value::default()],
            "each_with_object" | "with_object" => vec![each, memo.unwrap_or_default()],
            "inject" | "reduce" => vec![memo.unwrap_or_default(), each],
            _ => vec![each],
        }
    }

    /// `begin` with its `rescue`, `else` and `ensure` clauses: what the body or a rescue hands back.
    fn begin_expr(&mut self, frame: &mut Frame<'a>, b: &ruby_prism::BeginNode<'a>) -> Value {
        // A rescue may start from anywhere in the body, so from what was sent before it.
        let entry = frame.sent;
        let body = self.statements(frame, b.statements());
        let raised = frame.sent.rolled && !entry.rolled;
        // A rollback the body raised that a rescue catches stays inside it.
        if std::iter::successors(b.rescue_clause(), ruby_prism::RescueNode::subsequent).any(|r| catches_rollback(&r)) {
            frame.sent.rolled = entry.rolled;
        }
        let (after, mut sent) = (frame.sent.now, true);
        let mut rescued = Value::default();
        let mut clause = b.rescue_clause();
        while let Some(r) = clause {
            frame.sent.now = entry.now;
            let caught = if raised && catches_rollback(&r) {
                Caught::Rollback(r.reference().and_then(|n| n.as_local_variable_target_node()).map(|t| t.name().as_slice().to_vec()))
            } else {
                Caught::Other
            };
            self.rescues.push(caught);
            rescued = rescued.or(self.statements(frame, r.statements()));
            self.rescues.pop();
            sent &= frame.sent.now;
            clause = r.subsequent();
        }
        frame.sent.now = after;
        let otherwise = b.else_clause().map(|e| self.statements(frame, e.statements())).unwrap_or_default();
        frame.sent.now &= sent;
        if let Some(e) = b.ensure_clause() {
            // It runs on every path out of the `begin`, an exit's too: one that sends with no exit of its own before
            // sends on each of them, and its own exits count only where nothing was sent before it. An exit made before
            // the `begin` never ran it, so it stays.
            let inside = std::mem::take(&mut frame.sent);
            self.statements(frame, e.statements());
            let ensure = frame.sent;
            let sends = ensure.always() && !ensure.left;
            let exit = |entered: bool, was: bool, own: bool| entered || (was && !sends) || (own && !inside.now);
            frame.sent = Sent {
                now: inside.now || sends,
                escaped: exit(entry.escaped, inside.escaped, ensure.escaped),
                rolled: exit(entry.rolled, inside.rolled, ensure.rolled),
                left: exit(entry.left, inside.left, ensure.left),
            };
        }
        body.or(rescued).or(otherwise)
    }

    /// The block a call is given, run in the frame that writes it (a block sees its method's locals), its
    /// parameters bound to what is `yielded`; what it gives. A block passed as `&name` is that value.
    fn block(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, yielded: Vec<Value>) -> Value {
        let Some(block) = c.block() else { return Value::default() };
        if let Some(arg) = block.as_block_argument_node() {
            if forwards(frame, &arg) {
                return self.yield_to(frame, Args { positional: yielded, keywords: None });
            }
            return arg.expression().map(|e| self.expr(frame, &e)).unwrap_or_default();
        }
        let Some(b) = block.as_block_node() else { return Value::default() };
        self.bind_block(frame, &b, Args { positional: yielded, keywords: None });
        let sent = frame.sent;
        let name = text(&c.name());
        let in_transaction = IN_TRANSACTION.contains(&name.as_str());
        self.transactions += usize::from(in_transaction);
        let value = b.body().map(|body| self.expr(frame, &body)).unwrap_or_default();
        self.transactions -= usize::from(in_transaction);
        if in_transaction {
            // A rollback ends the block, and the transaction, having sent nothing.
            frame.sent.now &= !frame.sent.rolled;
            frame.sent.rolled = sent.rolled;
        }
        // A `next` or `break` before a send ends the block having sent nothing.
        frame.sent.now &= !frame.sent.left;
        frame.sent.left = sent.left;
        // Any other block may run any number of times, none included.
        if !ONCE.contains(&name.as_str()) {
            frame.sent.now = sent.now;
        }
        value
    }

    /// `block.call(x)`, `block.(x)`, `block[x]` (`call`, `[]`, `yield`, `===`) on the frame's `&block` parameter:
    /// the block runs, as for `yield`.
    fn block_call(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>, name: &str) -> Option<Value> {
        let runs = c.receiver().is_some_and(|r| is_block_param(frame, &r)) && matches!(name, "call" | "[]" | "yield" | "===");
        if !runs {
            return None;
        }
        let args = self.arguments(frame, c.arguments());
        Some(self.yield_to(frame, args))
    }

    /// What the call `c` hands the code's method it reaches as its block. A value handed as one (`&:name`,
    /// `&handler`) is read, and is a block the walk cannot see.
    fn handed(&mut self, frame: &mut Frame<'a>, c: &CallNode<'a>) -> Handed<'a> {
        let Some(block) = c.block() else { return Handed::None };
        self.handed_block(frame, &block)
    }

    /// What `super` hands on as its block: the one written with it, else the method's own, as Ruby passes it.
    fn handed_with(&mut self, frame: &mut Frame<'a>, block: Option<Node<'a>>) -> Handed<'a> {
        match block {
            Some(block) => self.handed_block(frame, &block),
            None if frame.block == Given::None => Handed::None,
            None => Handed::On(frame.block),
        }
    }

    fn handed_block(&mut self, frame: &mut Frame<'a>, block: &Node<'a>) -> Handed<'a> {
        if let Some(arg) = block.as_block_argument_node() {
            if forwards(frame, &arg) {
                return Handed::On(frame.block);
            }
            if let Some(e) = arg.expression() {
                self.expr(frame, &e);
            }
            return Handed::On(Given::Unseen);
        }
        block.as_block_node().map_or(Handed::None, Handed::Block)
    }

    /// `yield` with `args` in `frame`: the block it was given runs, in the frame that wrote it, its parameters
    /// bound to `args` in order; what the block hands back. A block the walk cannot see is an `unresolved-call`
    /// gap; with none, nothing runs.
    fn yield_to(&mut self, frame: &Frame<'a>, args: Args) -> Value {
        let i = match frame.block {
            Given::None => return Value::default(),
            Given::Unseen => {
                self.parts.gaps.insert((frame.id.clone(), "unresolved-call yield to the block it is given".to_owned()));
                return Value::default();
            }
            Given::Lent(i) => i,
        };
        // A block already running (a yield from inside itself) is not run again (Rule 1.12), and says so.
        let taken = self.blocks.get_mut(i).and_then(|lent| {
            let node = lent.node.take()?;
            lent.yielded.extend(args.data());
            Some((node, std::mem::take(&mut lent.frame)))
        });
        let Some((node, mut owner)) = taken else {
            self.parts.gaps.insert((frame.id.clone(), "unresolved-call yield to a block already running".to_owned()));
            return Value::default();
        };
        self.bind_block(&mut owner, &node, args);
        let (asked, born) = (self.parts.exchanges.len(), self.parts.data.len());
        let sent = owner.sent;
        let value = node.body().map(|body| self.expr(&mut owner, &body)).unwrap_or_default();
        owner.sent.now = sent.now;
        owner.sent.left = sent.left;
        let run = BlockRun { asked: asked..self.parts.exchanges.len(), made: born..self.parts.data.len() };
        if let Some(lent) = self.blocks.get_mut(i) {
            lent.runs.push(run);
            lent.node = Some(node);
            lent.frame = owner;
            lent.gave.extend(value.data.iter().copied());
        }
        value
    }
}

impl Walk<'_, '_> {
    /// Whether the `raise` call `c` raises again the rollback the innermost running rescue caught: it names nothing, or
    /// the name the rescue bound it to.
    fn rethrows(&self, c: &CallNode<'_>) -> bool {
        let Some(Caught::Rollback(caught)) = self.rescues.last() else { return false };
        let first = c.arguments().and_then(|a| a.arguments().iter().next());
        first.is_none_or(|n| {
            caught.as_deref().is_some_and(|name| n.as_local_variable_read_node().is_some_and(|v| v.name().as_slice() == name))
        })
    }
}

/// The method a call's block names as a symbol (`each(&:pay)`: `pay`).
fn symbol_block(c: &CallNode<'_>) -> Option<String> {
    let arg = c.block()?.as_block_argument_node()?;
    let symbol = arg.expression()?.as_symbol_node()?;
    Some(String::from_utf8_lossy(symbol.unescaped()).into_owned())
}

/// `store`'s one class in `held`, `class`, or `None` once another was seen.
fn one_of(held: &mut BTreeMap<String, Option<String>>, store: String, class: &str) {
    held.entry(store)
        .and_modify(|one| {
            if one.as_deref() != Some(class) {
                *one = None;
            }
        })
        .or_insert_with(|| Some(class.to_owned()));
}

/// Whether the rescue clause `r` catches `ActiveRecord::Rollback`: it names none (`StandardError`), or a class above it.
fn catches_rollback(r: &ruby_prism::RescueNode<'_>) -> bool {
    let names = r.exceptions();
    names.iter().next().is_none() || names.iter().any(|n| CATCH_ROLLBACK.iter().any(|c| c.as_bytes() == unrooted(&n)))
}

/// A constant's text, without the `::` that roots it (`::ActiveRecord::Rollback`).
fn unrooted<'n>(n: &Node<'n>) -> &'n [u8] {
    let path = n.location().as_slice();
    path.strip_prefix(b"::").unwrap_or(path)
}

/// Whether the `raise` call `c` raises `ActiveRecord::Rollback` (or `::ActiveRecord::Rollback`, or a `new` one), which
/// a transaction swallows.
fn rolls_back(c: &CallNode<'_>) -> bool {
    let Some(first) = c.arguments().and_then(|a| a.arguments().iter().next()) else { return false };
    let made = first.as_call_node().filter(|n| n.name().as_slice() == b"new").and_then(|n| n.receiver());
    let target = made.unwrap_or(first);
    target.as_constant_path_node().is_some() && unrooted(&target) == b"ActiveRecord::Rollback"
}

/// Whether record `k` falls in one of a block's `runs`, by the range `of` picks. Runs come in the order the block ran
/// and never overlap (a block is not run again while it runs), so they are searched by halves.
fn within(runs: &[BlockRun], k: usize, of: fn(&BlockRun) -> &Range<usize>) -> bool {
    let i = runs.partition_point(|r| of(r).end <= k);
    runs.get(i).is_some_and(|r| of(r).contains(&k))
}

/// What a bare `super` hands on: the method's own parameters as they now are, positional ones in order and
/// keywords by name.
fn forwarded(frame: &Frame<'_>) -> Args {
    let mut args = Args::default();
    let mut keywords: Option<Value> = None;
    for p in frame.params {
        let value = frame.env.get(&p.name).cloned().unwrap_or_default();
        match p.kind {
            ParamKind::Required | ParamKind::Optional | ParamKind::Rest => args.positional.push(value),
            ParamKind::Keyword => {
                let kw = keywords.get_or_insert_with(Value::default);
                kw.data.extend(value.data.iter().copied());
                kw.fields.insert(p.name.clone(), value);
            }
            ParamKind::KeywordRest => keywords = Some(keywords.unwrap_or_default().or(value)),
            ParamKind::Block => {}
        }
    }
    args.keywords = keywords;
    args
}

/// Whether `&arg` hands on the frame's own block: `&block` for its `&block` parameter (not shadowed by a local), or
/// a bare `&`.
fn forwards(frame: &Frame<'_>, arg: &ruby_prism::BlockArgumentNode<'_>) -> bool {
    arg.expression().map_or(frame.block != Given::None, |e| is_block_param(frame, &e))
}

/// Whether `node` reads the frame's `&block` parameter.
fn is_block_param(frame: &Frame<'_>, node: &Node<'_>) -> bool {
    node.as_local_variable_read_node().is_some_and(|l| {
        let name = text(&l.name());
        frame.block_name.as_deref() == Some(name.as_str()) && !frame.env.contains_key(&name)
    })
}

/// What one name of a destructuring takes (a block's parameters, `a, b = pair`): a local, a field, names in
/// parentheses taking one value apart (`(a, b)`), or nothing the walk follows (a bare `*`, `self.x`, `h[k]`).
enum Target<'n> {
    Local(String),
    Field(String),
    Apart(Spread<'n>),
    Unseen,
}

impl<'n> Target<'n> {
    fn of(node: &Node<'n>) -> Self {
        let local = node
            .as_local_variable_target_node()
            .map(|n| n.name())
            .or_else(|| node.as_required_parameter_node().map(|n| n.name()))
            .or_else(|| node.as_optional_parameter_node().map(|n| n.name()));
        if let Some(name) = local {
            return Self::Local(text(&name));
        }
        let field = node
            .as_instance_variable_target_node()
            .map(|n| n.name())
            .or_else(|| node.as_class_variable_target_node().map(|n| n.name()))
            .or_else(|| node.as_global_variable_target_node().map(|n| n.name()));
        if let Some(name) = field {
            return Self::Field(text(&name));
        }
        if let Some(m) = node.as_multi_target_node() {
            return Self::Apart(Spread::new(m.lefts().iter(), m.rest(), m.rights().iter()));
        }
        Self::Unseen
    }

    /// A rest: `*rest` in an assignment or a block's parameters; a bare `*`, or the `,` of `|a, |`, takes nothing.
    fn rest(node: &Node<'n>) -> Self {
        if let Some(s) = node.as_splat_node() {
            return s.expression().map_or(Self::Unseen, |e| Self::of(&e));
        }
        node.as_rest_parameter_node().and_then(|r| r.name()).map_or(Self::Unseen, |n| Self::Local(text(&n)))
    }
}

/// The names of a destructuring in order: those before a rest, the rest (with where it is written, where its new
/// array is made), those after it.
#[derive(Default)]
struct Spread<'n> {
    before: Vec<Target<'n>>,
    rest: Option<(Box<Target<'n>>, Location<'n>)>,
    after: Vec<Target<'n>>,
}

impl<'n> Spread<'n> {
    fn new(before: impl Iterator<Item = Node<'n>>, rest: Option<Node<'n>>, after: impl Iterator<Item = Node<'n>>) -> Self {
        Self {
            before: before.map(|n| Target::of(&n)).collect(),
            rest: rest.map(|r| (Box::new(Target::rest(&r)), r.location())),
            after: after.map(|n| Target::of(&n)).collect(),
        }
    }

    /// Whether a block with these parameters takes one value apart: `|k, v|`, `|a, *rest|` and `|a, |` do, `|a|`
    /// and `|*all|` take it whole.
    const fn splats(&self) -> bool {
        let named = self.before.len() + self.after.len();
        named >= 2 || (named == 1 && self.rest.is_some())
    }
}

/// Each parameter's name and what it is given. Positional values fill the required and optional parameters,
/// those after a rest parameter from the end, and the rest parameter holds what is left. Keywords go to keyword
/// parameters by name, or are the last positional value of a method that takes no keywords.
fn bind_params(params: &[facts::Param], mut args: Args) -> Vec<(String, Value)> {
    let takes_keywords = params.iter().any(|p| matches!(p.kind, ParamKind::Keyword | ParamKind::KeywordRest));
    let keywords = if takes_keywords { args.keywords.take() } else { None };
    args.positional.extend(args.keywords.take());
    let rest_at = params.iter().position(|p| p.kind == ParamKind::Rest);
    let positional = |p: &&facts::Param| matches!(p.kind, ParamKind::Required | ParamKind::Optional);
    let before: Vec<&facts::Param> = params.iter().take(rest_at.unwrap_or(params.len())).filter(positional).collect();
    let after: Vec<&facts::Param> = rest_at.map(|r| params.iter().skip(r + 1).filter(positional).collect()).unwrap_or_default();
    let mut values = args.positional.into_iter();
    let mut out: Vec<(String, Value)> = before.iter().zip(values.by_ref()).map(|(p, v)| (p.name.clone(), v)).collect();
    let left: Vec<Value> = values.collect();
    let split = left.len().saturating_sub(after.len());
    let (middle, tail) = left.split_at(split);
    if let Some(rest) = rest_at.and_then(|r| params.get(r)) {
        out.push((rest.name.clone(), middle.iter().cloned().fold(Value::default(), Value::or)));
    }
    out.extend(after.iter().zip(tail).map(|(p, v)| (p.name.clone(), v.clone())));
    if let Some(kw) = keywords {
        for p in params {
            match p.kind {
                ParamKind::Keyword => out.extend(kw.fields.get(&p.name).map(|v| (p.name.clone(), v.clone()))),
                ParamKind::KeywordRest => out.push((p.name.clone(), kw.clone())),
                _ => {}
            }
        }
    }
    out
}

/// A hash read by a literal key, and whether it may give nil: `h[:k]` and `h.dig(:k)` may, `h.fetch(:k)`
/// raises instead, and `h.fetch(:k, nil)` may.
fn hash_read(c: &CallNode<'_>) -> Option<(String, bool)> {
    c.receiver()?;
    let args: Vec<Node<'_>> = c.arguments().iter().flat_map(|a| a.arguments().iter()).collect();
    let key = key_text(args.first()?)?;
    let optional = match (text(&c.name()).as_str(), args.len()) {
        ("[]" | "dig", 1) => true,
        ("fetch", 1) => false,
        ("fetch", 2) => args.get(1).is_some_and(|d| d.as_nil_node().is_some()),
        _ => return None,
    };
    Some((key, optional))
}

/// Whether `name` is an Active Record writer of a model's attributes, which changes its object in place:
/// `attributes=`, `assign_attributes`, `write_attribute`, `post[:title] = x` and a column's writer (`title=`).
fn writes_attributes(name: &str) -> bool {
    matches!(name, "assign_attributes" | "write_attribute" | "[]=")
        || name.strip_suffix('=').is_some_and(|n| !n.is_empty() && n.chars().all(|ch| ch == '_' || ch.is_alphanumeric()))
}

/// A literal key's text: `:tag`, `"tag"` and `tag:` are `tag`.
fn key_text(node: &Node<'_>) -> Option<String> {
    let bytes = node.as_symbol_node().map(|s| s.unescaped().to_vec()).or_else(|| node.as_string_node().map(|s| s.unescaped().to_vec()))?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// `obj.x += v`, `obj.x ||= v` and `obj.x &&= v`: the receiver, if written, the reader's name and the value.
/// (`x += v` with no receiver is a local's.)
fn call_write<'pr>(node: &Node<'pr>) -> Option<(Option<Node<'pr>>, String, Node<'pr>)> {
    node.as_call_operator_write_node()
        .map(|w| (w.receiver(), text(&w.read_name()), w.value()))
        .or_else(|| node.as_call_or_write_node().map(|w| (w.receiver(), text(&w.read_name()), w.value())))
        .or_else(|| node.as_call_and_write_node().map(|w| (w.receiver(), text(&w.read_name()), w.value())))
}

/// Whether `node` is a local holding the frame's own object (`me = self`), so a write through it is on `self`.
fn holds_self(frame: &Frame<'_>, node: &Node<'_>) -> bool {
    node.as_local_variable_read_node()
        .and_then(|n| frame.env.get(&text(&n.name())))
        .is_some_and(|v| !frame.this.data.is_empty() && v.data == frame.this.data)
}

/// `h[k] op= v`, `h[k] ||= v` and `h[k] &&= v`: the receiver, if written, the keys and the value.
fn index_write<'pr>(node: &Node<'pr>) -> Option<(Option<Node<'pr>>, Option<ArgumentsNode<'pr>>, Node<'pr>)> {
    node.as_index_operator_write_node()
        .map(|w| (w.receiver(), w.arguments(), w.value()))
        .or_else(|| node.as_index_or_write_node().map(|w| (w.receiver(), w.arguments(), w.value())))
        .or_else(|| node.as_index_and_write_node().map(|w| (w.receiver(), w.arguments(), w.value())))
}

/// The field an expression reads: `@x`, `@@x` or `$x`.
fn field_read(node: &Node<'_>) -> Option<String> {
    node.as_instance_variable_read_node()
        .map(|n| text(&n.name()))
        .or_else(|| node.as_class_variable_read_node().map(|n| text(&n.name())))
        .or_else(|| node.as_global_variable_read_node().map(|n| text(&n.name())))
}

/// A write to a field: its name, the value written and whether the write reads the field first (`@x += v`,
/// `@x ||= v`).
fn field_write<'pr>(node: &Node<'pr>) -> Option<(String, Node<'pr>, bool)> {
    if let Some(w) = node.as_instance_variable_write_node() {
        return Some((text(&w.name()), w.value(), false));
    }
    if let Some(w) = node.as_class_variable_write_node() {
        return Some((text(&w.name()), w.value(), false));
    }
    if let Some(w) = node.as_global_variable_write_node() {
        return Some((text(&w.name()), w.value(), false));
    }
    let reads = node
        .as_instance_variable_operator_write_node()
        .map(|w| (w.name(), w.value()))
        .or_else(|| node.as_instance_variable_or_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_instance_variable_and_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_class_variable_operator_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_class_variable_or_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_class_variable_and_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_global_variable_operator_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_global_variable_or_write_node().map(|w| (w.name(), w.value())))
        .or_else(|| node.as_global_variable_and_write_node().map(|w| (w.name(), w.value())));
    reads.map(|(name, value)| (text(&name), value, true))
}

/// `*x` is `x`.
fn unsplat(node: Node<'_>) -> Node<'_> {
    node.as_splat_node().and_then(|s| s.expression()).unwrap_or(node)
}

/// The pieces of an interpolated string, symbol, regular expression or command.
fn interpolated<'a>(node: &Node<'a>) -> Option<Vec<Node<'a>>> {
    let parts = node
        .as_interpolated_string_node()
        .map(|n| n.parts())
        .or_else(|| node.as_interpolated_symbol_node().map(|n| n.parts()))
        .or_else(|| node.as_interpolated_regular_expression_node().map(|n| n.parts()))
        .or_else(|| node.as_interpolated_x_string_node().map(|n| n.parts()))?;
    // The text between interpolations is no datum; what is interpolated is.
    Some(parts.iter().filter(|p| p.as_string_node().is_none()).collect())
}

/// The class of Ruby's own a literal is, or none for a node that is no literal.
const fn core_class(node: &Node<'_>) -> Option<&'static str> {
    Some(if node.as_array_node().is_some() {
        "Array"
    } else if node.as_hash_node().is_some() {
        "Hash"
    } else if node.as_string_node().is_some()
        || node.as_interpolated_string_node().is_some()
        || node.as_x_string_node().is_some()
        || node.as_interpolated_x_string_node().is_some()
    {
        "String"
    } else if node.as_symbol_node().is_some() || node.as_interpolated_symbol_node().is_some() {
        "Symbol"
    } else if node.as_integer_node().is_some() {
        "Integer"
    } else if node.as_float_node().is_some() {
        "Float"
    } else if node.as_rational_node().is_some() {
        "Rational"
    } else if node.as_imaginary_node().is_some() {
        "Complex"
    } else if node.as_regular_expression_node().is_some() || node.as_interpolated_regular_expression_node().is_some() {
        "Regexp"
    } else if node.as_true_node().is_some() {
        "TrueClass"
    } else if node.as_false_node().is_some() {
        "FalseClass"
    } else {
        return None;
    })
}

/// Finds a `def` by its name and line.
struct FindDef<'f, 'pr> {
    name: &'f str,
    line: u32,
    found: Option<DefNode<'pr>>,
}

impl<'pr> Visit<'pr> for FindDef<'_, 'pr> {
    fn visit_def_node(&mut self, node: &DefNode<'pr>) {
        if self.found.is_some() {
            return;
        }
        if line_of(node.location().start_line()) == self.line && text(&node.name()) == self.name {
            self.found = node.as_node().as_def_node();
            return;
        }
        ruby_prism::visit_def_node(self, node);
    }
}

/// A controller's action as Rails runs it: the filters before it, then those after (`Index::filters`).
#[derive(Debug, Default)]
pub(crate) struct Action<'a> {
    pub(crate) before: Vec<Hooked<'a>>,
    pub(crate) after: Vec<Hooked<'a>>,
}

/// Finds a call again by where it starts: a callback's, for its block. The outermost call there is met first.
struct FindCall<'pr> {
    at: u32,
    found: Option<CallNode<'pr>>,
}

impl<'pr> Visit<'pr> for FindCall<'pr> {
    fn visit_call_node(&mut self, node: &CallNode<'pr>) {
        if self.found.is_some() {
            return;
        }
        if node.location().start() == self.at {
            self.found = node.as_node().as_call_node();
            return;
        }
        ruby_prism::visit_call_node(self, node);
    }
}

/// Reads a construct the walk has no rule for, for the calls and assignments inside it.
struct Sweep<'w, 'f, 'a, 't> {
    walk: &'w mut Walk<'a, 't>,
    frame: &'f mut Frame<'a>,
}

impl<'a> Visit<'a> for Sweep<'_, '_, 'a, '_> {
    fn visit_call_node(&mut self, node: &CallNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_local_variable_write_node(&mut self, node: &ruby_prism::LocalVariableWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_local_variable_operator_write_node(&mut self, node: &ruby_prism::LocalVariableOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_instance_variable_read_node(&mut self, node: &ruby_prism::InstanceVariableReadNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_class_variable_read_node(&mut self, node: &ruby_prism::ClassVariableReadNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_instance_variable_write_node(&mut self, node: &ruby_prism::InstanceVariableWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_instance_variable_operator_write_node(&mut self, node: &ruby_prism::InstanceVariableOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_call_operator_write_node(&mut self, node: &ruby_prism::CallOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_call_or_write_node(&mut self, node: &ruby_prism::CallOrWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_call_and_write_node(&mut self, node: &ruby_prism::CallAndWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_index_operator_write_node(&mut self, node: &ruby_prism::IndexOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_index_or_write_node(&mut self, node: &ruby_prism::IndexOrWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_index_and_write_node(&mut self, node: &ruby_prism::IndexAndWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_instance_variable_or_write_node(&mut self, node: &ruby_prism::InstanceVariableOrWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_instance_variable_and_write_node(&mut self, node: &ruby_prism::InstanceVariableAndWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_class_variable_write_node(&mut self, node: &ruby_prism::ClassVariableWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_class_variable_operator_write_node(&mut self, node: &ruby_prism::ClassVariableOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_class_variable_or_write_node(&mut self, node: &ruby_prism::ClassVariableOrWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_class_variable_and_write_node(&mut self, node: &ruby_prism::ClassVariableAndWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_global_variable_read_node(&mut self, node: &ruby_prism::GlobalVariableReadNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_global_variable_write_node(&mut self, node: &ruby_prism::GlobalVariableWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_global_variable_operator_write_node(&mut self, node: &ruby_prism::GlobalVariableOperatorWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_global_variable_or_write_node(&mut self, node: &ruby_prism::GlobalVariableOrWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_global_variable_and_write_node(&mut self, node: &ruby_prism::GlobalVariableAndWriteNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_return_node(&mut self, node: &ruby_prism::ReturnNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_yield_node(&mut self, node: &ruby_prism::YieldNode<'a>) {
        self.walk.expr(self.frame, &node.as_node());
    }

    fn visit_def_node(&mut self, _: &DefNode<'a>) {}

    fn visit_class_node(&mut self, _: &ruby_prism::ClassNode<'a>) {}

    fn visit_module_node(&mut self, _: &ruby_prism::ModuleNode<'a>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_class_a_literal_is_of_is_one_of_rubys_own() {
        let literals =
            ["\"s\"", "\"#{x}\"", "`#{x}`", ":s", ":\"#{x}\"", "1", "1.0", "1r", "1i", "/r/", "/#{x}/", "true", "false", "[]", "{}"];
        for src in literals {
            let parsed = ruby_prism::parse(src.as_bytes());
            let program = parsed.node();
            let node = program.as_program_node().and_then(|p| p.statements().body().iter().next()).expect(src);
            let walked = core_class(&node).expect(src);
            assert!(RUBY_CLASSES.contains(&walked), "{src}: the walk's {walked}");
            if let Some(fact) = facts::made_class(&node) {
                assert!(RUBY_CLASSES.contains(&fact.as_str()), "{src}: the facts' {fact}");
                assert_eq!(fact, walked, "{src}");
            }
        }
    }

    #[test]
    fn a_node_that_is_no_literal_has_no_class_of_rubys_own() {
        for src in ["nil", "__FILE__", "__LINE__", "x", "X"] {
            let parsed = ruby_prism::parse(src.as_bytes());
            let program = parsed.node();
            let node = program.as_program_node().and_then(|p| p.statements().body().iter().next()).expect(src);
            assert_eq!(core_class(&node), None, "{src}");
        }
    }
}
