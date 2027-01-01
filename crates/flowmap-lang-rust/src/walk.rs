//! The walk through a use case (Rules 1 to 5). From the entry function, each call to a workspace function
//! is an exchange and is entered with its parameters bound to what the caller gave. Each value keeps the datum
//! it came from, named by its first binding, and a box's own names for it are recorded. Destructuring makes
//! parts, a loop's element is a part of its collection, and a call that leaves the workspace makes its result
//! from what it is given (Rule 1.6). A `static` is a store, read and written (Rule 3); a value a box did not
//! make, changed in place, is updated, and the update is got back by each caller that passed it in (Rule 5).
//! Nothing runs: the syntax tree is read, and macros are never expanded.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use flowmap_model::catalog::{Catalog, Hit, Sink};
use flowmap_model::model::{D, Datum, Exchange, Parts};
use flowmap_model::unknown::{UnknownCall, one_line, widen};
use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{BinOp, Block, Expr, FnArg, ImplItem, Item, Member, Pat, Signature, Stmt, Token, TraitItem, UnOp};

use crate::facts::{self, FnFact, TypeKind, line_of, name_of};
use crate::resolve::{Callee, Decl, Index, ModKey, STANDARD, Store};

/// Calls deeper than this are cut off with a `depth-limit` gap (Rule 9), until walks are summarized (Rule 5.1).
const MAX_DEPTH: usize = 24;

/// At most this many function bodies are walked for one use case: without summaries a function is walked once
/// for each call path that reaches it.
const MAX_WALKS: usize = 20_000;

/// Iterator methods whose closure takes the first argument as an accumulator before each element (Rule 1.17).
const FOLDS: [&str; 3] = ["fold", "rfold", "try_fold"];

/// Methods that hand back the value they are called on, the same datum (Rule 2.1).
const SAME: [&str; 22] = [
    "as_deref",
    "as_mut",
    "as_ref",
    "as_slice",
    "as_str",
    "borrow",
    "borrow_mut",
    "clone",
    "cloned",
    "copied",
    "deref",
    "deref_mut",
    "expect",
    "get_mut",
    "into",
    "into_iter",
    "iter",
    "iter_mut",
    "lock",
    "to_owned",
    "unwrap",
    "unwrap_or_default",
];

/// Of those, the ones that hand back a copy or a shared borrow: what they hand back is no mutable borrow.
const SHARES: [&str; 12] =
    ["as_deref", "as_ref", "as_slice", "as_str", "borrow", "clone", "cloned", "copied", "deref", "into", "iter", "to_owned"];

/// The standard library's methods that reach the value a holder holds, with no arguments but `expect`'s message:
/// changing what they hand back changes the holder (`STATE.lock().unwrap().push(x)` writes `STATE`).
const ACCESSORS: [&str; 11] =
    ["as_mut", "borrow", "borrow_mut", "deref", "deref_mut", "expect", "get_mut", "lock", "read", "unwrap", "write"];

/// The standard library's methods that change the value they are called on, from their arguments (Rule 5.2).
const MUTATORS: [&str; 44] = [
    "append",
    "clear",
    "compare_exchange",
    "compare_exchange_weak",
    "dedup",
    "dedup_by_key",
    "drain",
    "extend",
    "extend_from_slice",
    "fetch_add",
    "fetch_and",
    "fetch_max",
    "fetch_min",
    "fetch_or",
    "fetch_sub",
    "fetch_update",
    "fetch_xor",
    "fill",
    "insert",
    "pop",
    "pop_back",
    "pop_front",
    "push",
    "push_back",
    "push_front",
    "push_str",
    "remove",
    "replace",
    "resize",
    "retain",
    "reverse",
    "set",
    "sort",
    "sort_by",
    "sort_by_key",
    "sort_unstable",
    "sort_unstable_by",
    "sort_unstable_by_key",
    "split_off",
    "store",
    "swap",
    "swap_remove",
    "take",
    "truncate",
];

/// Whether the method `name`, given `args` arguments, is a standard mutator. `take` with an argument is the
/// iterator's, and `replace` with two is the string's: both make a new value.
fn mutates(name: &str, args: usize) -> bool {
    match name {
        "take" => args == 0,
        "replace" => args == 1,
        _ => MUTATORS.contains(&name),
    }
}

/// Mutators that hand back what the value held: called on a store, they read it too.
const TAKERS: [&str; 9] = ["drain", "pop", "pop_back", "pop_front", "remove", "replace", "split_off", "swap_remove", "take"];

/// Whether the mutator `name`, called on a value of type `ty`, hands back what the value held: a taker, or an
/// atomic's read-modify-write (`fetch_add`, `compare_exchange`, and `swap` on an atomic, not a slice's).
fn hands_back(name: &str, ty: Option<&str>) -> bool {
    let atomic = || ty.and_then(type_name).is_some_and(|t| t.starts_with("Atomic"));
    TAKERS.contains(&name) || name.starts_with("fetch_") || name.starts_with("compare_exchange") || (name == "swap" && atomic())
}

/// A thread-local's methods that hand its value to a closure: the closure's parameter is the store.
const WITH: [&str; 3] = ["with", "with_borrow", "with_borrow_mut"];

/// Outside functions whose result type their path does not say: what each hands back.
const RETURNS: [(&str, &str); 3] =
    [("std::io::stdout", "std::io::Stdout"), ("std::io::stderr", "std::io::Stderr"), ("std::io::stdin", "std::io::Stdin")];

/// `Option`'s and `Result`'s methods: called on what `Type::f` hands back, which may be either, they are no
/// method of `Type` the catalog could name.
const COMBINATORS: [&str; 16] = [
    "and_then",
    "context",
    "err",
    "is_err",
    "is_none",
    "is_ok",
    "is_some",
    "map",
    "map_err",
    "ok",
    "ok_or",
    "ok_or_else",
    "or_else",
    "unwrap_or",
    "unwrap_or_else",
    "with_context",
];

/// The combinators whose result holds what their receiver's success holds: a `File` through `map_err` is still a
/// `File`. `unwrap_or` and `unwrap_or_else` hand the success itself back.
const ADAPTERS: [&str; 7] = ["context", "map_err", "ok", "ok_or", "ok_or_else", "or_else", "with_context"];

/// Calls that wrap their argument and hand it back: the same datum (Rule 2.1).
const WRAPPERS: [&str; 3] = ["Some", "Ok", "Err"];

/// Types whose methods and constructors hold one value: `Box::new(x)` is `x`, a `Box<Order>` is an `Order`.
const HOLDERS: [&str; 9] = ["Arc", "Box", "Cell", "Cow", "Mutex", "Pin", "Rc", "RefCell", "RwLock"];

/// What an expression evaluates to: its data, the type it was written or found with and the module that type
/// is read in, and, for a struct, what each field holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Value {
    pub(crate) data: BTreeSet<D>,
    pub(crate) ty: Option<String>,
    at: Option<ModKey>,
    fields: BTreeMap<String, Self>,
    /// The store this value is, unread: a thread-local's value handed to `with`'s closure. Using it reads the
    /// store; changing it writes the store.
    store: Option<String>,
    /// A mutable borrow of the data (`&mut x`), wherever it is bound: a call it is handed to may change them.
    mut_borrow: bool,
    /// Its type is guessed from the path that made it (`Type::f` hands back a `Type`), and may be an `Option` or a
    /// `Result` of it.
    guessed: bool,
    /// Its type is already an outside type's whole path (what a call into a crate hands back, `reqwest::Client`),
    /// not a name to read in a module: a renamed dependency's package is no name there.
    resolved: bool,
}

impl Value {
    fn of(d: D) -> Self {
        Self { data: BTreeSet::from([d]), ..Self::default() }
    }

    /// The datum `d`, of the type `ty` written in module `at`.
    pub(crate) fn typed(d: D, ty: Option<String>, at: &ModKey) -> Self {
        Self::of(d).with_type(ty, at)
    }

    /// No datum, but a type: an entry method's receiver, which the actor does not give.
    pub(crate) fn of_type(ty: Option<String>, at: &ModKey) -> Self {
        Self::default().with_type(ty, at)
    }

    /// This value, of the type `ty` written in module `at`.
    fn with_type(self, ty: Option<String>, at: &ModKey) -> Self {
        let at = ty.is_some().then(|| at.clone());
        Self { ty, at, guessed: false, resolved: false, ..self }
    }

    /// Either this or `other`: the data of both, the type both agree on.
    fn or(mut self, other: Self) -> Self {
        self.data.extend(other.data);
        self.mut_borrow |= other.mut_borrow;
        if self.ty.is_none() {
            self.ty = other.ty;
            self.at = other.at;
            self.guessed = other.guessed;
            self.resolved = other.resolved;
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

type Env = BTreeMap<String, Value>;

/// What a `break` may leave: a labelled block, a `loop`, a `for`, which may also not run at all, or a `while`,
/// which leaves wherever its condition has run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Loop,
    Repeat,
    While,
}

/// Where a macro's format string is, whose `{name}`s capture locals: at an argument, none, or not known (any
/// literal may be one).
#[derive(Clone, Copy)]
enum Format {
    At(usize),
    None,
    Any,
}

/// How a jump leaves the body it is in: a `break`, with its value if it has one, or a `continue`.
enum Leave {
    Break(Option<Value>),
    Continue,
}

/// A loop or labelled block that `break` may hand a value to, and what the names held at each `break` or
/// `continue` that leaves or restarts it.
#[derive(Clone)]
struct Target {
    label: Option<String>,
    kind: Kind,
    value: Value,
    envs: Vec<Env>,
    /// How many scopes were open around it: those opened inside it end at a jump out of it.
    depth: usize,
}

/// One way through a branch: what the names held at its end, whether it ended, and its value.
struct Arm {
    env: Env,
    ended: bool,
    value: Value,
}

/// One function running: its box, where its names are read from, and what its locals hold.
#[derive(Clone)]
struct Frame {
    id: String,
    file: String,
    module: ModKey,
    owner: Option<String>,
    /// The function's type parameters: a value of one of these types may be any type.
    generics: BTreeSet<String>,
    /// The items its body declares (`fn helper`), which no `use` names.
    items: BTreeSet<String>,
    env: Env,
    /// For each block, closure or arm being walked, innermost last, what each name it binds held before it.
    scopes: Vec<BTreeMap<String, Option<Value>>>,
    /// The names declared in the scopes still open, in order, rebinding included: what one expression declared
    /// in the scope around it is what it added.
    declared: Vec<String>,
    /// Set when the path being walked has stopped at a `return`, `break` or `continue`, until a loop or block
    /// it jumps out of is left.
    ended: bool,
    targets: Vec<Target>,
    /// What its `return`s hand back.
    returned: Value,
    /// The data the box has as itself (Rule 4.1): given, got back from its calls, read from stores.
    inset: BTreeSet<D>,
    /// What the box, or a call it passed them to, changed in place, with what was written in (Rule 5.4).
    updated: Updated,
    /// What the box, or a call below it, delivered to the use case's actor (Rule 6.3).
    delivered: BTreeSet<D>,
}

/// Where a call's callee and arguments are written, for listing it as written (design: Teaching Flowmap).
struct Written {
    /// The bytes of what is called: a path, or a method's receiver and name (with its turbofish).
    callee: Range<usize>,
    args: Vec<Range<usize>>,
}

impl Written {
    fn new(callee: Range<usize>, args: impl IntoIterator<Item = Span>) -> Self {
        Self { callee, args: args.into_iter().map(|a| a.byte_range()).collect() }
    }

    /// A method call: its receiver and name (with its turbofish), and its arguments.
    fn method(m: &syn::ExprMethodCall) -> Self {
        let end = m.turbofish.as_ref().map_or_else(|| m.method.span(), Spanned::span).byte_range().end;
        Self::new(m.receiver.span().byte_range().start..end, m.args.iter().map(Spanned::span))
    }
}

/// Data changed in place, each with what was written in.
pub(crate) type Updated = BTreeMap<D, BTreeSet<D>>;

/// What a walked body did besides what it handed back: the data it changed in place, and what it delivered to
/// the use case's actor.
#[derive(Default)]
pub(crate) struct Changes {
    pub(crate) updated: Updated,
    pub(crate) delivered: BTreeSet<D>,
}

/// A site's handler (Rule 6.10): the closure or async block the setup made on the site's line, as written, where
/// it starts, and the frame it was made in, which holds what the setup's names held there.
pub(crate) struct Handler {
    made: Made,
    start: usize,
    frame: Frame,
}

impl Handler {
    /// The box it was made in, which it runs in: the entry's, or a function the setup called.
    pub(crate) fn box_id(&self) -> &str {
        &self.frame.id
    }
}

/// What a handler's use case did: what the actor gave it, what it handed back, and what it changed in place.
pub(crate) struct Handled {
    pub(crate) given: BTreeSet<D>,
    pub(crate) got: Value,
    pub(crate) changes: Changes,
}

/// A function made in the code: a closure, or an async block, kept as written.
enum Made {
    Closure(syn::ExprClosure),
    Async(syn::ExprAsync),
}

/// The lines a file makes closures and async blocks on, macro arguments the walk reads included.
#[derive(Default)]
struct MadeOn(BTreeSet<u32>);

impl<'f> Visit<'f> for MadeOn {
    fn visit_expr_closure(&mut self, i: &'f syn::ExprClosure) {
        self.0.insert(line_of(i.span()));
        visit::visit_expr_closure(self, i);
    }

    fn visit_expr_async(&mut self, i: &'f syn::ExprAsync) {
        self.0.insert(line_of(i.span()));
        visit::visit_expr_async(self, i);
    }

    fn visit_macro(&mut self, i: &'f syn::Macro) {
        for e in macro_args(i).unwrap_or_default() {
            self.visit_expr(&e);
        }
    }
}

/// Whether `file` makes a closure or an async block on `line`: a line site names one (Rule 6.17).
pub(crate) fn made_on(file: &syn::File, line: u32) -> bool {
    let mut found = MadeOn::default();
    found.visit_file(file);
    found.0.contains(&line)
}

/// A macro's arguments as the walk reads them: expressions apart by commas, or `[item; count]`. `Err` when its
/// body reads as neither.
fn macro_args(mac: &syn::Macro) -> syn::Result<Vec<Expr>> {
    mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated).map(|p| p.into_iter().collect::<Vec<_>>()).or_else(|_| {
        mac.parse_body_with(|input: syn::parse::ParseStream<'_>| {
            let item: Expr = input.parse()?;
            input.parse::<Token![;]>()?;
            let count: Expr = input.parse()?;
            Ok(vec![item, count])
        })
    })
}

/// One use case's walk: what it found so far.
pub(crate) struct Walk<'w> {
    index: &'w Index<'w>,
    /// What calls that leave the workspace mean (Rules 6.3, 6.7, 6.8).
    catalog: &'w Catalog,
    texts: BTreeMap<&'w str, &'w str>,
    parsed: BTreeMap<String, Option<Rc<syn::File>>>,
    /// A number for each file, for telling calls apart (Rule 1.19).
    file_ids: BTreeMap<String, usize>,
    /// Each part made, by its parent and key: one datum however often it is taken apart.
    made_parts: BTreeMap<(D, String), D>,
    /// The datum each store holds: one per store in a use case (Rule 3.2).
    stores: BTreeMap<String, D>,
    /// The boxes running, outermost first.
    stack: Vec<String>,
    walks: usize,
    /// The use case its data and exchanges are in: a site's setup is case 0, its handler case 1 (Rule 6.10).
    case: usize,
    /// The line a site names (file, line), until the setup makes a closure or async block there.
    site: Option<(String, u32)>,
    /// What the setup made at the site, kept to run as the use case once the setup is done.
    pub(crate) handler: Option<Handler>,
    pub(crate) parts: Parts,
}

impl<'w> Walk<'w> {
    pub(crate) fn new(index: &'w Index<'w>, texts: BTreeMap<&'w str, &'w str>, catalog: &'w Catalog) -> Self {
        Self {
            index,
            catalog,
            texts,
            parsed: BTreeMap::new(),
            file_ids: BTreeMap::new(),
            made_parts: BTreeMap::new(),
            stores: BTreeMap::new(),
            stack: Vec::new(),
            walks: 0,
            case: 0,
            site: None,
            handler: None,
            parts: Parts::default(),
        }
    }

    /// Runs the entry `callee` with `env` its parameters; what it hands back, and what it changed in place.
    pub(crate) fn enter(&mut self, callee: &Callee<'w>, env: BTreeMap<String, Value>) -> (Value, Changes) {
        let Some(file) = self.parse(callee.file) else { return (Value::default(), Changes::default()) };
        let Some(found) = find(&file.items, &callee.fact.scope, callee.fact) else { return (Value::default(), Changes::default()) };
        let mut frame = Self::frame(callee, &found);
        frame.inset = env.values().flat_map(|v| v.data.iter().copied()).collect();
        frame.env = env;
        let (got, changes) = self.body(frame, found.block);
        (if returns_unit(callee.fact) { Value::default() } else { got }, changes)
    }

    /// What the entry's parameters are typed as, by the names their patterns bind: a destructured binding is of
    /// its field's type when the field's struct is known, and untyped otherwise.
    pub(crate) fn param_types(&mut self, callee: &Callee<'w>) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        let Some(file) = self.parse(callee.file) else { return out };
        let Some(found) = find(&file.items, &callee.fact.scope, callee.fact) else { return out };
        let owner = callee.fact.owner.as_deref();
        for input in &found.sig.inputs {
            if let FnArg::Typed(p) = input {
                let ty = Some(written(&facts::ty(&p.ty), owner));
                self.pattern_types(&p.pat, Value::default().with_type(ty, &callee.module), owner, &mut out);
            }
        }
        out
    }

    /// The type each name `pattern` binds has, when `value` is what it takes apart.
    fn pattern_types(&self, pattern: &Pat, value: Value, owner: Option<&str>, out: &mut BTreeMap<String, Value>) {
        match pattern {
            Pat::Ident(p) => {
                if let Some((_, sub)) = &p.subpat {
                    self.pattern_types(sub, value.clone(), owner, out);
                }
                out.insert(name_of(&p.ident), value);
            }
            Pat::Slice(s) => {
                let each = Value { ty: value.ty.as_deref().and_then(element_type), at: value.at, ..Value::default() };
                for elem in s.elems.iter().filter(|p| !matches!(p, Pat::Rest(_))) {
                    self.pattern_types(elem, each.clone(), owner, out);
                }
            }
            Pat::Type(t) if matches!(*t.ty, syn::Type::Infer(_)) => self.pattern_types(&t.pat, value, owner, out),
            Pat::Type(t) => {
                let at = value.at.clone();
                let ty = Some(written(&facts::ty(&t.ty), owner));
                let value = match &at {
                    Some(at) => value.with_type(ty, at),
                    None => value,
                };
                self.pattern_types(&t.pat, value, owner, out);
            }
            Pat::Reference(r) => self.pattern_types(&r.pat, value, owner, out),
            Pat::Paren(p) => self.pattern_types(&p.pat, value, owner, out),
            Pat::Struct(s) => {
                for field in &s.fields {
                    let near = value.at.as_ref().map_or(usize::MAX, |m| m.krate);
                    let (ty, at) = self.field_type(near, &value, &member(&field.member));
                    self.pattern_types(&field.pat, Value { ty, at, ..Value::default() }, owner, out);
                }
            }
            Pat::Tuple(t) => {
                let near = value.at.as_ref().map_or(usize::MAX, |m| m.krate);
                for (i, elem) in positions(&t.elems, self.arity(near, &value)) {
                    let (ty, at) = self.field_type(near, &value, &i.to_string());
                    self.pattern_types(elem, Value { ty, at, ..Value::default() }, owner, out);
                }
            }
            Pat::TupleStruct(t) => {
                let near = value.at.as_ref().map_or(usize::MAX, |m| m.krate);
                for (i, elem) in positions(&t.elems, self.arity(near, &value)) {
                    let part = if let Some(held) = held_of(&t.path) {
                        Value { ty: value.ty.as_deref().and_then(held), ..value.clone() }
                    } else {
                        let (ty, at) = self.field_type(near, &value, &i.to_string());
                        Value { ty, at, ..Value::default() }
                    };
                    self.pattern_types(elem, part, owner, out);
                }
            }
            _ => {}
        }
    }

    /// A new datum: an entry's parameter, which the actor gives.
    pub(crate) fn given(&mut self, datum: Datum) -> D {
        self.parts.data.push(Datum { case: self.case, ..datum });
        self.parts.data.len() - 1
    }

    /// The setup runs to find the closure or async block made on `line` of `file`, which it then keeps
    /// rather than runs (Rule 6.10).
    pub(crate) fn wanting(&mut self, file: &str, line: u32) {
        self.site = Some((file.to_owned(), line));
    }

    /// Whether what the frame makes at `span` is the site's handler: the first closure or async block made on
    /// its line. It is kept, as written, with the frame, to run once the setup is done, and never runs during the setup.
    fn claims(&mut self, frame: &Frame, span: Span, made: impl FnOnce() -> Made) -> bool {
        if self.handler.as_ref().is_some_and(|h| h.frame.file == frame.file && h.start == span.byte_range().start) {
            return true;
        }
        if !self.site.as_ref().is_some_and(|(file, line)| *file == frame.file && *line == line_of(span)) {
            return false;
        }
        self.site = None;
        self.handler = Some(Handler { made: made(), start: span.byte_range().start, frame: frame.clone() });
        true
    }

    /// Runs `handler` as the use case (Rule 6.10): in the box it was made in, with the names the setup left there,
    /// and each name its parameters bind a datum the actor gives, at `at`.
    pub(crate) fn handle(&mut self, handler: Handler, at: &str) -> Handled {
        let Handler { made, mut frame, .. } = handler;
        self.case += 1;
        // Only the names stay: the setup's paths, scopes and effects are its own.
        frame.ended = false;
        frame.returned = Value::default();
        frame.targets.clear();
        frame.scopes.clear();
        frame.declared.clear();
        frame.updated.clear();
        frame.delivered.clear();
        self.stack = vec![frame.id.clone()];
        let mut given = BTreeSet::new();
        let got = match made {
            Made::Closure(c) => {
                for input in &c.inputs {
                    let mut types = BTreeMap::new();
                    let untyped = Value { at: Some(frame.module.clone()), ..Value::default() };
                    self.pattern_types(input, untyped, frame.owner.as_deref(), &mut types);
                    let names = facts::pattern_bindings(input);
                    let one = names.len() == 1;
                    for name in names {
                        let mut value = types.remove(&name).unwrap_or_default();
                        let d = self.given(Datum {
                            name: Some(name.clone()),
                            site: Some(at.to_owned()),
                            at: Some(at.to_owned()),
                            optional: one && value.ty.as_deref().is_some_and(is_optional),
                            locals: vec![(frame.id.clone(), name.clone())],
                            ..Datum::default()
                        });
                        value.data.insert(d);
                        frame.env.insert(name, value);
                        frame.inset.insert(d);
                        given.insert(d);
                    }
                }
                self.isolated(&mut frame, |walk, frame| walk.expr(frame, &c.body))
            }
            Made::Async(a) => self.isolated(&mut frame, |walk, frame| walk.block(frame, &a.block)),
        };
        self.stack.clear();
        Handled { given, got, changes: Changes { updated: frame.updated, delivered: frame.delivered } }
    }

    fn frame(callee: &Callee<'w>, found: &Found<'_>) -> Frame {
        let own = found.sig.generics.type_params();
        let outer = found.outer.into_iter().flat_map(syn::Generics::type_params);
        Frame {
            id: callee.id.clone(),
            file: callee.file.to_owned(),
            module: callee.module.clone(),
            owner: callee.fact.owner.clone(),
            generics: own.chain(outer).map(|p| name_of(&p.ident)).collect(),
            items: BTreeSet::new(),
            env: BTreeMap::new(),
            scopes: Vec::new(),
            declared: Vec::new(),
            ended: false,
            targets: Vec::new(),
            returned: Value::default(),
            inset: BTreeSet::new(),
            updated: Updated::new(),
            delivered: BTreeSet::new(),
        }
    }

    fn body(&mut self, mut frame: Frame, block: &Block) -> (Value, Changes) {
        self.parts.code.entry(frame.id.clone()).or_insert_with(|| format!("{}:{}", frame.file, line_of(block.span())));
        self.stack.push(frame.id.clone());
        self.walks += 1;
        let tail = self.block(&mut frame, block);
        self.stack.pop();
        (frame.returned.or(tail), Changes { updated: frame.updated, delivered: frame.delivered })
    }

    fn parse(&mut self, file: &str) -> Option<Rc<syn::File>> {
        if let Some(parsed) = self.parsed.get(file) {
            return parsed.clone();
        }
        let parsed = self.texts.get(file).and_then(|text| syn::parse_file(text).ok()).map(Rc::new);
        self.parsed.insert(file.to_owned(), parsed.clone());
        parsed
    }

    /// The call `callee`, made in `frame` with `args` (a method's receiver first): an exchange (Rule 1.1), and
    /// the callee walked unless it is already running (Rule 1.12) or the walk is too deep.
    fn call(&mut self, frame: &mut Frame, callee: &Callee<'w>, args: Vec<Value>, span: Span) -> Value {
        let given: BTreeSet<D> = args.iter().flat_map(|a| a.data.iter().copied()).collect();
        // A trait's provided body run for a receiver of a known type has that type for `Self`.
        let provided = callee.fact.owner.is_some() && callee.fact.owner == callee.fact.trait_name;
        let receiver = args
            .first()
            .filter(|_| provided && callee.fact.params.first().is_some_and(|p| p.name == "self"))
            .and_then(|r| Some((type_name(r.ty.as_deref()?)?, r.at.clone()?)));
        let born = self.parts.data.len();
        let (got, Changes { updated, delivered }) = if self.stack.contains(&callee.id) {
            (Value::default(), Changes::default())
        } else if self.stack.len() >= MAX_DEPTH || self.walks >= MAX_WALKS {
            self.parts.gaps.insert((frame.id.clone(), format!("depth-limit {} not entered", callee.id)));
            (Value::default(), Changes::default())
        } else {
            self.run(callee, args)
        };
        // What the callee delivered to the use case's actor goes back through each caller (Rule 6.3).
        let mut back: BTreeSet<D> = got.data.iter().chain(&delivered).copied().collect();
        frame.delivered.extend(delivered);
        // An update is got back by every caller that passed the datum in (Rule 5.4). The caller updates only what
        // it had before the call: a datum made and changed below it is part of what the call made (Rule 5.6).
        for (d, from) in updated {
            self.parts.updates.entry((callee.id.clone(), d)).or_default().extend(&from);
            if given.contains(&d) {
                back.insert(d);
            }
            let made_here = self.parts.data.get(d).is_some_and(|x| x.created_in.as_deref() == Some(frame.id.as_str()));
            if d < born && !made_here {
                let r = self.resolve_in(frame, &from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
        frame.inset.extend(&back);
        self.exchange(frame, &callee.id, given, back, span);
        // A function that never returns ends the path of the call to it.
        if callee.fact.ret.as_deref().is_some_and(|t| t.trim() == "!") {
            frame.ended = true;
            return Value::default();
        }
        let Some(ret) = callee.fact.ret.as_deref() else { return got };
        // Only a return type naming `Self` is read as the receiver's; the rest is read where the function is.
        let (owner, module) = match &receiver {
            Some((name, at)) if ret.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "Self") => (Some(name.as_str()), at),
            _ => (callee.fact.owner.as_deref(), &callee.module),
        };
        got.with_type(Some(written(ret, owner)), module)
    }

    fn run(&mut self, callee: &Callee<'w>, args: Vec<Value>) -> (Value, Changes) {
        let Some(file) = self.parse(callee.file) else { return (Value::default(), Changes::default()) };
        let Some(found) = find(&file.items, &callee.fact.scope, callee.fact) else { return (Value::default(), Changes::default()) };
        let mut frame = Self::frame(callee, &found);
        frame.inset = args.iter().flat_map(|a| a.data.iter().copied()).collect();
        for (input, arg) in found.sig.inputs.iter().zip(args) {
            match input {
                FnArg::Receiver(_) => {
                    let arg = if arg.ty.is_some() { arg } else { arg.with_type(frame.owner.clone(), &frame.module) };
                    self.bind(&mut frame, "self", arg, false);
                }
                FnArg::Typed(p) => {
                    let ty = Some(written(&facts::ty(&p.ty), frame.owner.as_deref()));
                    let arg = arg.with_type(ty, &frame.module);
                    self.pattern(&mut frame, &p.pat, arg);
                }
            }
        }
        let (got, changes) = self.body(frame, found.block);
        (if returns_unit(callee.fact) { Value::default() } else { got }, changes)
    }

    fn exchange(&mut self, frame: &Frame, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>, span: Span) {
        let site = (self.file_id(&frame.file), offset(span));
        self.parts.exchanges.push(Exchange {
            asker: frame.id.clone(),
            answerer: answerer.to_owned(),
            given,
            got,
            case: self.case,
            when: None,
            written: None,
            site: Some(site),
            function: None,
            target: None,
            model: None,
            at: Some(site),
            line: Some(format!("{}:{}", frame.file, line_of(span))),
        });
    }

    fn file_id(&mut self, file: &str) -> usize {
        let next = self.file_ids.len();
        *self.file_ids.entry(file.to_owned()).or_insert(next)
    }

    /// A datum the frame's box makes at `span` from `deps`.
    fn made(&mut self, frame: &Frame, deps: BTreeSet<D>, span: Span, hint: Option<String>) -> D {
        self.parts.data.push(Datum {
            case: self.case,
            created_in: Some(frame.id.clone()),
            deps,
            at: Some(format!("{}:{}", frame.file, line_of(span))),
            site: Some(format!("{}:{}", frame.file, offset(span))),
            hint,
            ..Datum::default()
        });
        self.parts.data.len() - 1
    }

    /// A datum that no box makes: what a call chosen at run time hands back (Rule 9.3).
    fn opaque(&mut self, frame: &Frame, span: Span, hint: Option<String>) -> D {
        self.parts.data.push(Datum {
            case: self.case,
            at: Some(format!("{}:{}", frame.file, line_of(span))),
            site: Some(format!("{}:{}", frame.file, offset(span))),
            hint,
            ..Datum::default()
        });
        self.parts.data.len() - 1
    }

    /// A datum made from `data`, or nothing when there are none.
    fn made_from(&mut self, frame: &Frame, data: BTreeSet<D>, span: Span) -> Value {
        if data.is_empty() { Value::default() } else { Value::of(self.made(frame, data, span, None)) }
    }

    /// A literal, named by its source text until something binds it (Rule 2.4).
    fn literal(&mut self, frame: &Frame, span: Span) -> D {
        let text = self.texts.get(frame.file.as_str()).and_then(|t| t.get(span.byte_range())).map(str::to_owned);
        let d = self.made(frame, BTreeSet::new(), span, None);
        if let Some(datum) = self.parts.data.get_mut(d) {
            datum.literal.clone_from(&text);
            datum.constant = text;
        }
        d
    }

    /// The part `key` of `parent` (Rule 4.4): an element when `element`, else a field.
    fn part(&mut self, parent: D, key: &str, element: bool, optional: bool) -> D {
        if let Some(&d) = self.made_parts.get(&(parent, key.to_owned())) {
            return d;
        }
        let (at, site, store) = self.parts.data.get(parent).map(|p| (p.at.clone(), p.site.clone(), p.store.clone())).unwrap_or_default();
        self.parts.data.push(Datum {
            case: self.case,
            part_of: Some((parent, element)),
            part_key: Some(key.to_owned()),
            optional,
            store,
            at,
            site: site.map(|s| format!("{s}.{key}")),
            ..Datum::default()
        });
        let d = self.parts.data.len() - 1;
        self.made_parts.insert((parent, key.to_owned()), d);
        d
    }

    /// The datum `store` holds: one for the use case, named by the static (Rule 3.2).
    fn store_datum(&mut self, store: &Store<'_>) -> D {
        if let Some(&d) = self.stores.get(&store.id) {
            return d;
        }
        let at = store.id.strip_prefix("store:").and_then(|s| s.split_once('#')).map(|(file, _)| format!("{file}:{}", store.fact.line));
        self.parts.data.push(Datum {
            name: Some(store.fact.name.clone()),
            store: Some(store.id.clone()),
            site: at.clone(),
            at,
            ..Datum::default()
        });
        let d = self.parts.data.len() - 1;
        self.stores.insert(store.id.clone(), d);
        d
    }

    /// The box reads `d` from `store`: an exchange that gets it back, and `reads {d}` (Rule 3.3).
    fn store_read(&mut self, frame: &mut Frame, store: &str, d: D, span: Span) {
        self.store_exchange(frame, store, BTreeSet::new(), BTreeSet::from([d]), span);
        self.parts.reads.entry(frame.id.clone()).or_default().insert(d);
        frame.inset.insert(d);
    }

    /// An exchange with a store. Only a call to a box is one line however many callers reach it (Rule 1.19):
    /// a read and a write of one place stay two.
    fn store_exchange(&mut self, frame: &Frame, store: &str, given: BTreeSet<D>, got: BTreeSet<D>, span: Span) {
        self.exchange(frame, store, given, got, span);
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.site = None;
        }
    }

    /// The box writes `written` into the store's datum `d`: an exchange that gives them, and the store
    /// `updates {d} from {written}` (Rule 3.4). A value with no name takes the store's (Rule 2.3).
    fn store_write(&mut self, frame: &Frame, store: &str, d: D, written: BTreeSet<D>, span: Span) {
        let name = self.parts.data.get(d).and_then(|x| x.name.clone());
        for &w in &written {
            if let Some(datum) = self.parts.data.get_mut(w)
                && datum.name.is_none()
                && datum.literal.is_none()
                && datum.hint.is_none()
            {
                datum.name.clone_from(&name);
            }
        }
        self.store_exchange(frame, store, written.clone(), BTreeSet::new(), span);
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.written = Some(d);
        }
        self.parts.store_updates.entry((store.to_owned(), d)).or_default().extend(written);
    }

    /// `ds` are changed in place with `from` written in (Rule 5.2). Changing a part changes its whole, and a
    /// store's datum is written. Changing what the box made is part of making it (Rule 4.3); anything else the
    /// box updates, from what it has of `from` (Rule 5.4).
    fn mutate(&mut self, frame: &mut Frame, ds: &BTreeSet<D>, from: &BTreeSet<D>, span: Span) {
        for &start in ds {
            let mut d = start;
            while let Some(x) = self.parts.data.get(d)
                && x.store.is_none()
                && let Some((parent, _)) = x.part_of
            {
                d = parent;
            }
            let Some(datum) = self.parts.data.get(d) else { continue };
            if let Some(store) = datum.store.clone() {
                self.store_write(frame, &store, d, from.clone(), span);
            } else if datum.created_in.as_deref() == Some(frame.id.as_str()) {
                if let Some(datum) = self.parts.data.get_mut(d) {
                    datum.deps.extend(from.iter().copied().filter(|x| *x != d));
                }
            } else {
                let r = self.resolve_in(frame, from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
    }

    /// `ys` traced back to what the frame's box has as itself: what it was given, got back or read (Rule 4.1).
    /// A part is its whole, what the box made is what it made it from, and a literal nothing names is nothing.
    fn resolve_in(&self, frame: &Frame, ys: &BTreeSet<D>) -> BTreeSet<D> {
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
            } else if let Some((parent, _)) = datum.part_of {
                todo.push(parent);
            } else if datum.created_in.as_deref() == Some(frame.id.as_str()) {
                todo.extend(datum.deps.iter().copied());
            } else if datum.literal.is_none() || datum.name.is_some() {
                out.insert(y);
            }
        }
        out
    }

    /// The store an expression reaches without reading it, with the store's datum: a `static`, or a
    /// thread-local's value in `with`'s closure, through fields, derefs and the accessors that reach what a
    /// holder holds (`STATE.lock().unwrap()`). The value is the store's datum, of the static's type.
    fn store_root(&mut self, frame: &Frame, e: &Expr) -> Option<(String, D, Value)> {
        match unparen(e) {
            Expr::Path(p) => {
                if let Some(ident) = p.path.get_ident()
                    && let Some(v) = frame.env.get(&name_of(ident))
                {
                    let store = v.store.clone()?;
                    return Some((store, *v.data.first()?, Value { store: None, ..v.clone() }));
                }
                self.static_at(frame, p)
            }
            Expr::MethodCall(m) if self.is_accessor(m) => self.store_root(frame, &m.receiver),
            Expr::Field(f) => self.store_root(frame, &f.base),
            Expr::Index(i) => self.store_root(frame, &i.expr),
            Expr::Unary(syn::ExprUnary { op: UnOp::Deref(_), expr, .. }) => self.store_root(frame, expr),
            Expr::Reference(r) => self.store_root(frame, &r.expr),
            _ => None,
        }
    }

    /// The `static` path `p` names, unread: its store, its datum, and that datum of the static's type.
    fn static_at(&mut self, frame: &Frame, p: &syn::ExprPath) -> Option<(String, D, Value)> {
        if p.qself.is_some() {
            return None;
        }
        let segments: Vec<String> = p.path.segments.iter().map(|s| name_of(&s.ident)).collect();
        let store = self.index.store(&frame.module, &segments)?;
        let d = self.store_datum(&store);
        let value = Value::typed(d, Some(written(&store.fact.ty, None)), &store.module);
        Some((store.id, d, value))
    }

    /// Whether `m` reaches what its receiver holds: a standard accessor, unless a workspace method has its name.
    fn is_accessor(&self, m: &syn::ExprMethodCall) -> bool {
        let name = name_of(&m.method);
        let args = usize::from(name == "expect");
        m.args.len() == args && ACCESSORS.contains(&name.as_str()) && !self.index.has_method(&name)
    }

    /// The value the place `target` names, as far as the names say: a local, the field a struct literal handed
    /// to the call put there, else the value the field is in.
    fn place_value(frame: &Frame, target: &Expr) -> Option<Value> {
        match unparen(target) {
            Expr::Path(p) => frame.env.get(&name_of(p.path.get_ident()?)).cloned(),
            Expr::Field(f) => {
                let whole = Self::place_value(frame, &f.base)?;
                Some(whole.fields.get(&member(&f.member)).cloned().unwrap_or(whole))
            }
            Expr::Index(i) => Self::place_value(frame, &i.expr),
            Expr::Unary(u) => Self::place_value(frame, &u.expr),
            _ => None,
        }
    }

    /// `base.key` read straight from a `static` (`CONFIG.name`, `CONFIG.a.b`): the store and the part read.
    fn store_field(&mut self, frame: &Frame, f: &syn::ExprField) -> Option<(String, D, Value)> {
        let key = member(&f.member);
        let (store, parent, base) = match unparen(&f.base) {
            Expr::Field(inner) => self.store_field(frame, inner)?,
            Expr::Path(p) if p.path.get_ident().is_none_or(|i| !frame.env.contains_key(&name_of(i))) => self.static_at(frame, p)?,
            _ => return None,
        };
        let (ty, at) = self.field_type(frame.module.krate, &base, &key);
        let d = self.part(parent, &key, false, ty.as_deref().is_some_and(is_optional));
        // A store's datum read by a path is named by its last field (Rule 3.3).
        if let Some(datum) = self.parts.data.get_mut(d) {
            datum.name.get_or_insert(key);
        }
        Some((store, d, Value { data: BTreeSet::from([d]), ty, at, ..Value::default() }))
    }

    /// `name` holds `value` in the frame's box: each datum's first name there (Rule 2.8), and its name when it has
    /// none (Rule 2.2) unless `names` is false. A struct's fields are called `name.field` there.
    fn bind(&mut self, frame: &mut Frame, name: &str, value: Value, names: bool) {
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

    /// A `let`, a pattern or a parameter binds `name` to `value` until the scope it is in ends.
    fn declare(&mut self, frame: &mut Frame, name: &str, value: Value) {
        if let Some(scope) = frame.scopes.last_mut()
            && !scope.contains_key(name)
        {
            scope.insert(name.to_owned(), frame.env.get(name).cloned());
        }
        frame.declared.push(name.to_owned());
        self.bind(frame, name, value, true);
    }

    /// Runs `walk` in a new scope: what it declares is gone after it, and what it hid is back.
    fn scoped<T>(&mut self, frame: &mut Frame, walk: impl FnOnce(&mut Self, &mut Frame) -> T) -> T {
        frame.scopes.push(BTreeMap::new());
        let mark = frame.declared.len();
        let out = walk(self, frame);
        unshadow(&mut frame.env, frame.scopes.pop().unwrap_or_default());
        frame.declared.truncate(mark);
        out
    }

    /// One way through a branch, starting from `before`.
    fn arm(&mut self, frame: &mut Frame, before: &Env, walk: impl FnOnce(&mut Self, &mut Frame) -> Value) -> Arm {
        frame.env = before.clone();
        let value = self.scoped(frame, walk);
        Arm { env: std::mem::take(&mut frame.env), ended: std::mem::take(&mut frame.ended), value }
    }

    /// After a branch, each name holds what it held at the end of any way through that did not end, and the
    /// branch's value is theirs. When every way ended, so does the path.
    fn join(frame: &mut Frame, before: Env, arms: Vec<Arm>) -> Value {
        let open: Vec<Arm> = arms.into_iter().filter(|a| !a.ended).collect();
        if open.is_empty() {
            frame.env = before;
            frame.ended = true;
            return Value::default();
        }
        let (envs, values): (Vec<Env>, Vec<Value>) = open.into_iter().map(|a| (a.env, a.value)).unzip();
        frame.env = merge(envs);
        values.into_iter().fold(Value::default(), Value::or)
    }

    /// Runs `walk` as the body of a loop or labelled block, which a `break` hands its value to. After it, each
    /// name holds what it held wherever the walk may leave it: a `break`, a `continue` or the body's end
    /// (except a `loop`'s, which runs again), and before it when a `while` or `for` may not run. The path goes
    /// on after it when any of these reach it, however the body's last way through ended.
    fn target(&mut self, frame: &mut Frame, label: Option<String>, kind: Kind, walk: impl FnOnce(&mut Self, &mut Frame) -> Value) -> Value {
        let before = (kind == Kind::Repeat).then(|| frame.env.clone());
        frame.targets.push(Target { label, kind, value: Value::default(), envs: Vec::new(), depth: frame.scopes.len() });
        let tail = walk(self, frame);
        let Some(target) = frame.targets.pop() else { return tail };
        let mut envs = target.envs;
        if !frame.ended && kind != Kind::Loop {
            envs.push(frame.env.clone());
        }
        envs.extend(before);
        if !envs.is_empty() {
            frame.ended = false;
            frame.env = merge(envs);
        } else if kind == Kind::Loop {
            // A `loop` no `break` leaves runs for ever: nothing after it runs.
            frame.ended = true;
        }
        tail.or(target.value)
    }

    /// A `break` or `continue` to the loop or block `to` names (the innermost loop when none): what the names
    /// hold now is what they may hold after it, and a `break`'s value is its value. A `continue` runs a `loop`
    /// again, so it does not reach what follows one; a `while` or `for` may end at its condition after it.
    fn jump(frame: &mut Frame, to: Option<&str>, leave: Leave) {
        let target = frame.targets.iter_mut().rev().find(|t| if to.is_some() { t.label.as_deref() == to } else { t.kind != Kind::Block });
        if let Some(t) = target {
            // The scopes opened inside the target end here: what they bound is gone after it.
            let mut env = frame.env.clone();
            for scope in frame.scopes.get(t.depth..).unwrap_or_default().iter().rev() {
                unshadow(&mut env, scope.clone());
            }
            match leave {
                Leave::Break(value) => {
                    t.envs.push(env);
                    if let Some(v) = value {
                        t.value = std::mem::take(&mut t.value).or(v);
                    }
                }
                Leave::Continue if matches!(t.kind, Kind::Repeat | Kind::While) => t.envs.push(env),
                Leave::Continue => {}
            }
        }
        frame.ended = true;
    }

    /// The innermost loop may be left here, with what the names hold now, and the path goes on in it.
    fn exit(frame: &mut Frame) {
        let Some(t) = frame.targets.last_mut() else { return };
        let mut env = frame.env.clone();
        for scope in frame.scopes.get(t.depth..).unwrap_or_default().iter().rev() {
            unshadow(&mut env, scope.clone());
        }
        t.envs.push(env);
    }

    fn local(&mut self, frame: &Frame, d: D, local: &str, names: bool) {
        let Some(datum) = self.parts.data.get_mut(d) else { return };
        if names && datum.name.is_none() {
            datum.name = Some(local.to_owned());
        }
        if !datum.locals.iter().any(|(b, _)| *b == frame.id) {
            datum.locals.push((frame.id.clone(), local.to_owned()));
        }
    }

    /// Binds what a pattern takes apart: a struct's fields and a tuple's elements are parts, a slice's are
    /// elements, and `Some(x)`, `Ok(x)` and `Err(x)` are the value itself.
    fn pattern(&mut self, frame: &mut Frame, pattern: &Pat, value: Value) {
        match pattern {
            Pat::Ident(p) => {
                if let Some((_, sub)) = &p.subpat {
                    self.pattern(frame, sub, value.clone());
                }
                self.declare(frame, &name_of(&p.ident), value);
            }
            Pat::Type(t) if matches!(*t.ty, syn::Type::Infer(_)) => self.pattern(frame, &t.pat, value),
            Pat::Type(t) => {
                let ty = Some(written(&facts::ty(&t.ty), frame.owner.as_deref()));
                let value = value.with_type(ty, &frame.module);
                self.pattern(frame, &t.pat, value);
            }
            Pat::Reference(r) => self.pattern(frame, &r.pat, value),
            Pat::Guard(g) => {
                self.pattern(frame, &g.pat, value);
                self.expr(frame, &g.guard);
            }
            Pat::Paren(p) => self.pattern(frame, &p.pat, value),
            // Each alternative binds from the same names; a name holds what any of them bound.
            Pat::Or(o) => {
                let before = frame.env.clone();
                let mut envs = Vec::new();
                for case in &o.cases {
                    frame.env = before.clone();
                    self.pattern(frame, case, value.clone());
                    envs.push(std::mem::take(&mut frame.env));
                }
                frame.env = merge(envs);
            }
            Pat::Struct(s) => {
                for field in &s.fields {
                    let part = self.field(frame, &value, &member(&field.member));
                    self.pattern(frame, &field.pat, part);
                }
            }
            Pat::TupleStruct(t) => {
                for (i, elem) in positions(&t.elems, self.arity(frame.module.krate, &value)) {
                    let part = match held_of(&t.path) {
                        Some(held) => Value { ty: value.ty.as_deref().and_then(held), ..value.clone() },
                        None => self.field(frame, &value, &i.to_string()),
                    };
                    self.pattern(frame, elem, part);
                }
            }
            Pat::Tuple(t) => {
                for (i, elem) in positions(&t.elems, self.arity(frame.module.krate, &value)) {
                    let part = self.field(frame, &value, &i.to_string());
                    self.pattern(frame, elem, part);
                }
            }
            Pat::Slice(s) => {
                let each = self.element(&value);
                for elem in s.elems.iter().filter(|p| !matches!(p, Pat::Rest(_))) {
                    self.pattern(frame, elem, each.clone());
                }
            }
            _ => {}
        }
    }

    /// The field `key` of `value`: what a struct literal put there, else a part of each of its data.
    fn field(&mut self, frame: &Frame, value: &Value, key: &str) -> Value {
        if let Some(v) = value.fields.get(key) {
            return v.clone();
        }
        let (ty, at) = self.field_type(frame.module.krate, value, key);
        let optional = ty.as_deref().is_some_and(is_optional);
        let data = value.data.iter().map(|&d| self.part(d, key, false, optional)).collect();
        Value { data, ty, at, ..Value::default() }
    }

    /// What iterating `value` gives: an element of each of its data.
    fn element(&mut self, value: &Value) -> Value {
        let data = value.data.iter().map(|&d| self.part(d, "[]", true, false)).collect();
        Value { data, ty: value.ty.as_deref().and_then(element_type), at: value.at.clone(), ..Value::default() }
    }

    /// Where the type of `value` is declared, when it is one of the workspace's.
    /// A holder's name (`Box`) is the workspace's own type when it declares one, and a standard holder otherwise.
    fn decl_of(&self, value: &Value) -> Option<Decl> {
        let (at, ty) = (value.at.as_ref()?, value.ty.as_deref()?);
        own_path(ty).and_then(|p| self.index.declared(at, None, &p)).or_else(|| self.index.declared(at, None, &type_path(ty)?))
    }

    /// The name of `value`'s type to look its methods and fields up by: where it is declared, else its name when
    /// it is written bare. A path the workspace does not declare (`sdk::Client`) is an outside type.
    fn type_key(&self, value: &Value) -> (Option<String>, Option<Decl>) {
        let decl = self.decl_of(value);
        let bare = || value.ty.as_deref().filter(|t| type_path(t).is_none_or(|p| p.len() == 1)).and_then(type_name);
        let name = decl.as_ref().map_or_else(bare, |d| Some(d.name.clone()));
        (name, decl)
    }

    /// How many fields `value`'s type has, when it is a tuple or a workspace struct (an enum's variants have their own).
    fn arity(&self, near: usize, value: &Value) -> Option<usize> {
        if let Some(elems) = value.ty.as_deref().and_then(tuple_types) {
            return Some(elems.len());
        }
        let (name, decl) = self.type_key(value);
        let (t, _) = self.index.type_fact(decl.as_ref(), &name?, near)?;
        (t.kind == TypeKind::Struct).then_some(t.fields.len())
    }

    /// The written type of the field `key` of `base`'s type, and the module it is written in.
    fn field_type(&self, near: usize, base: &Value, key: &str) -> (Option<String>, Option<ModKey>) {
        if let Some(elems) = base.ty.as_deref().and_then(tuple_types) {
            let ty = key.parse::<usize>().ok().and_then(|i| elems.get(i)).map(|t| (*t).to_owned());
            let at = ty.as_ref().and_then(|_| base.at.clone());
            return (ty, at);
        }
        let (Some(name), decl) = self.type_key(base) else { return (None, None) };
        let Some((t, at)) = self.index.type_fact(decl.as_ref(), &name, near) else { return (None, None) };
        let ty = t.fields.iter().find(|(k, _)| *k == key).map(|(_, ty)| ty.clone());
        let at = ty.as_ref().and(at);
        (ty, at)
    }

    /// A block's statements in its own scope, up to one that ends the path; its tail is its value unless it ended.
    fn block(&mut self, frame: &mut Frame, block: &Block) -> Value {
        // An item a block declares can be called before it is written, and only inside the block.
        let outer = frame.items.clone();
        frame.items.extend(block.stmts.iter().flat_map(|s| if let Stmt::Item(item) = s { item_names(item) } else { Vec::new() }));
        let value = self.scoped(frame, |walk, frame| {
            let mut tail = Value::default();
            let last = block.stmts.len().saturating_sub(1);
            for (i, stmt) in block.stmts.iter().enumerate() {
                let value = match stmt {
                    Stmt::Local(l) => {
                        walk.let_stmt(frame, l);
                        Value::default()
                    }
                    Stmt::Expr(e, semi) => {
                        let v = walk.expr(frame, e);
                        if semi.is_none() { v } else { Value::default() }
                    }
                    Stmt::Macro(m) => {
                        let v = walk.macro_call(frame, &m.mac);
                        if m.semi_token.is_none() { v } else { Value::default() }
                    }
                    Stmt::Item(item) => {
                        if let Item::Macro(m) = item
                            && let Some(ident) = &m.ident
                        {
                            frame.items.insert(name_of(ident));
                        }
                        Value::default()
                    }
                };
                if frame.ended {
                    return Value::default();
                }
                if i == last {
                    tail = value;
                }
            }
            tail
        });
        frame.items = outer;
        value
    }

    /// `let pat = init;`: a choice bound to a name is one datum made from all of it and from what chose it
    /// (Rules 2.14 and 4.1). A `let … else` block ends its own path.
    fn let_stmt(&mut self, frame: &mut Frame, l: &syn::Local) {
        let Some(init) = &l.init else {
            self.pattern(frame, &l.pat, Value::default());
            return;
        };
        let expr = unparen(&init.expr);
        let (mut value, chose) = match expr {
            Expr::If(i) => self.if_expr(frame, i),
            Expr::Match(m) => self.match_expr(frame, m),
            e => (self.expr(frame, e), BTreeSet::new()),
        };
        if frame.ended {
            return;
        }
        if let Some((_, otherwise)) = &init.diverge {
            let before = frame.env.clone();
            self.arm(frame, &before, |walk, frame| walk.expr(frame, otherwise));
            frame.env = before;
        }
        if matches!(expr, Expr::If(_) | Expr::Match(_)) && value.data.len() > 1 {
            let d = self.made(frame, value.data.iter().copied().chain(chose).collect(), init.expr.span(), None);
            value = Value { data: BTreeSet::from([d]), fields: BTreeMap::new(), ..value };
        }
        self.pattern(frame, &l.pat, value);
    }

    /// What `e` hands on; nothing, and nothing runs, once the path has ended (in an operand before it).
    fn expr(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        if frame.ended {
            return Value::default();
        }
        match e {
            Expr::Lit(l) => Value::of(self.literal(frame, l.lit.span())),
            Expr::Path(p) => self.path_expr(frame, p),
            Expr::Call(c) => self.call_expr(frame, c),
            Expr::MethodCall(m) => self.method_call(frame, m),
            Expr::Field(f) => {
                if let Some((store, d, v)) = self.store_field(frame, f) {
                    self.store_read(frame, &store, d, f.span());
                    return v;
                }
                let base = self.expr(frame, &f.base);
                self.access(frame, &base, &member(&f.member))
            }
            // A struct the box makes is one datum, made from its fields; reading a field of it is the struct
            // (Rule 4.4). Only a struct handed straight to a call is what it holds (Rule 2.5).
            Expr::Struct(s) => {
                let v = self.struct_lit(frame, s, false);
                let hint = s.path.segments.last().map(|seg| written(&name_of(&seg.ident), frame.owner.as_deref()));
                let d = self.made(frame, v.data, s.span(), hint);
                Value::typed(d, v.ty, &frame.module)
            }
            // `&mut` of a place borrows it; of a temporary (`&mut x.clone()`), it borrows nothing the box has.
            Expr::Reference(r) => {
                let v = self.expr(frame, &r.expr);
                Value { mut_borrow: r.mutability.is_some() && is_place(&r.expr), ..v }
            }
            Expr::Paren(p) => self.expr(frame, &p.expr),
            Expr::Group(g) => self.expr(frame, &g.expr),
            Expr::RawAddr(r) => self.expr(frame, &r.expr),
            // A cast is the same datum, of the type it is cast to; `as _` keeps its own.
            Expr::Cast(c) => {
                let v = self.expr(frame, &c.expr);
                if matches!(*c.ty, syn::Type::Infer(_)) {
                    return v;
                }
                let ty = Some(written(&facts::ty(&c.ty), frame.owner.as_deref()));
                v.with_type(ty, &frame.module)
            }
            // `?` hands on the success; the error path is Rule 2.9's, still to come.
            Expr::Try(t) => {
                let v = self.expr(frame, &t.expr);
                Value { ty: v.ty.as_deref().and_then(inner), ..v }
            }
            Expr::Await(a) => self.expr(frame, &a.base),
            Expr::Unary(u) => {
                let v = self.expr(frame, &u.expr);
                if matches!(u.op, UnOp::Deref(_)) { Value { mut_borrow: false, ..v } } else { self.made_from(frame, v.data, u.span()) }
            }
            Expr::Binary(b) => self.binary(frame, b),
            Expr::Assign(a) => {
                let v = self.expr(frame, &a.right);
                self.assign(frame, &a.left, v, false);
                Value::default()
            }
            Expr::Block(b) => match &b.label {
                Some(l) => self.target(frame, Some(name_of(&l.name.ident)), Kind::Block, |walk, frame| walk.block(frame, &b.block)),
                None => self.block(frame, &b.block),
            },
            // A closure runs where it is called or handed to the outside (Rule 1.17); made here, it may be the site's.
            Expr::Closure(c) => {
                self.claims(frame, c.span(), || Made::Closure(c.clone()));
                Value::default()
            }
            Expr::Unsafe(u) => self.block(frame, &u.block),
            Expr::Const(c) => self.block(frame, &c.block),
            // An async block returns from itself, not from the function around it.
            Expr::Async(a) if self.claims(frame, a.span(), || Made::Async(a.clone())) => Value::default(),
            Expr::Async(a) => self.isolated(frame, |walk, frame| walk.block(frame, &a.block)),
            Expr::TryBlock(t) => self.block(frame, &t.block),
            Expr::If(i) => self.if_expr(frame, i).0,
            Expr::Match(m) => self.match_expr(frame, m).0,
            // A `let` condition's value is what it matches, which chooses the branch.
            Expr::Let(l) => {
                let v = self.expr(frame, &l.expr);
                self.pattern(frame, &l.pat, v.clone());
                Value { data: v.data, ..Value::default() }
            }
            _ => self.other_expr(frame, e),
        }
    }

    /// Loops, jumps, collections and macros.
    fn other_expr(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        let label = |l: &Option<syn::Label>| l.as_ref().map(|l| name_of(&l.name.ident));
        match e {
            Expr::ForLoop(f) => {
                let collection = self.expr(frame, &f.expr);
                if frame.ended {
                    return Value::default();
                }
                let each = self.element(&collection);
                return self.target(frame, label(&f.label), Kind::Repeat, |walk, frame| {
                    walk.scoped(frame, |walk, frame| {
                        walk.pattern(frame, &f.pat, each);
                        walk.block(frame, &f.body);
                    });
                    Value::default()
                });
            }
            Expr::While(w) => {
                return self.target(frame, label(&w.label), Kind::While, |walk, frame| {
                    walk.scoped(frame, |walk, frame| {
                        walk.expr(frame, &w.cond);
                        if !frame.ended {
                            Self::exit(frame);
                        }
                        walk.block(frame, &w.body);
                    });
                    Value::default()
                });
            }
            Expr::Loop(l) => {
                return self.target(frame, label(&l.label), Kind::Loop, |walk, frame| {
                    walk.block(frame, &l.body);
                    Value::default()
                });
            }
            Expr::Return(r) => {
                if let Some(x) = &r.expr {
                    let v = self.expr(frame, x);
                    // An operand that ended the path returned, or never returns, on its own.
                    if !frame.ended {
                        frame.returned = std::mem::take(&mut frame.returned).or(v);
                    }
                }
                frame.ended = true;
            }
            Expr::Break(b) => {
                let v = b.expr.as_ref().map(|x| self.expr(frame, x));
                if !frame.ended {
                    Self::jump(frame, b.label.as_ref().map(|l| name_of(&l.ident)).as_deref(), Leave::Break(v));
                }
            }
            Expr::Continue(c) => Self::jump(frame, c.label.as_ref().map(|l| name_of(&l.ident)).as_deref(), Leave::Continue),
            Expr::Tuple(t) => return self.made_from_all(frame, t.elems.iter(), t.span()),
            Expr::Array(a) => return self.collection(frame, a.elems.iter(), a.span()),
            Expr::Repeat(r) => return self.collection(frame, std::iter::once(&*r.expr), r.span()),
            // An inline access is its parent (Rule 4.4).
            Expr::Index(i) => {
                let v = self.expr(frame, &i.expr);
                self.expr(frame, &i.index);
                return Value { ty: v.ty.as_deref().and_then(element_type), ..v };
            }
            Expr::Range(r) => {
                return self.collection(frame, r.start.iter().chain(&r.end).map(|e| &**e), r.span());
            }
            Expr::Macro(m) => return self.macro_call(frame, &m.mac),
            _ => {}
        }
        Value::default()
    }

    fn made_from_all<'e>(&mut self, frame: &mut Frame, parts: impl Iterator<Item = &'e Expr>, span: Span) -> Value {
        let data = parts.flat_map(|e| self.expr(frame, e).data).collect();
        if frame.ended { Value::default() } else { self.made_from(frame, data, span) }
    }

    /// An array or a range: a value the box makes from its parts, even when it has none.
    fn collection<'e>(&mut self, frame: &mut Frame, parts: impl Iterator<Item = &'e Expr>, span: Span) -> Value {
        let data = parts.flat_map(|e| self.expr(frame, e).data).collect();
        if frame.ended { Value::default() } else { Value::of(self.made(frame, data, span, None)) }
    }

    /// An `if`: each way through starts from what the names held before it, and without an `else` the way that
    /// skips it is one of them. Its value, and the data its condition is made from.
    fn if_expr(&mut self, frame: &mut Frame, i: &syn::ExprIf) -> (Value, BTreeSet<D>) {
        // The condition runs on every way through; what an `if let` binds holds only in the `then` branch.
        frame.scopes.push(BTreeMap::new());
        let mark = frame.declared.len();
        let cond = self.expr(frame, &i.cond).data;
        if frame.ended {
            unshadow(&mut frame.env, frame.scopes.pop().unwrap_or_default());
            frame.declared.truncate(mark);
            return (Value::default(), cond);
        }
        // The `then` branch runs in the condition's scope, so a jump out of it leaves what the condition bound.
        let with_bound = frame.env.clone();
        let mut before = frame.env.clone();
        unshadow(&mut before, frame.scopes.last().cloned().unwrap_or_default());
        let mut then = self.arm(frame, &with_bound, |walk, frame| walk.block(frame, &i.then_branch));
        unshadow(&mut then.env, frame.scopes.pop().unwrap_or_default());
        frame.declared.truncate(mark);
        let otherwise = match &i.else_branch {
            Some((_, otherwise)) => self.arm(frame, &before, |walk, frame| walk.expr(frame, otherwise)),
            None => Arm { env: before.clone(), ended: false, value: Value::default() },
        };
        (Self::join(frame, before, vec![then, otherwise]), cond)
    }

    /// A `match`: each arm starts from what the names held before it (Rule 2.14). Its value, and its scrutinee's data.
    fn match_expr(&mut self, frame: &mut Frame, m: &syn::ExprMatch) -> (Value, BTreeSet<D>) {
        let scrutinee = self.expr(frame, &m.expr);
        if frame.ended {
            return (Value::default(), scrutinee.data);
        }
        let before = frame.env.clone();
        let arms = m
            .arms
            .iter()
            .map(|arm| {
                self.arm(frame, &before, |walk, frame| {
                    walk.pattern(frame, &arm.pat, scrutinee.clone());
                    walk.expr(frame, &arm.body)
                })
            })
            .collect();
        (Self::join(frame, before, arms), scrutinee.data)
    }

    fn binary(&mut self, frame: &mut Frame, b: &syn::ExprBinary) -> Value {
        let compound = matches!(
            b.op,
            BinOp::AddAssign(_)
                | BinOp::SubAssign(_)
                | BinOp::MulAssign(_)
                | BinOp::DivAssign(_)
                | BinOp::RemAssign(_)
                | BinOp::BitXorAssign(_)
                | BinOp::BitAndAssign(_)
                | BinOp::BitOrAssign(_)
                | BinOp::ShlAssign(_)
                | BinOp::ShrAssign(_)
        );
        if compound {
            let right = self.expr(frame, &b.right);
            self.assign(frame, &b.left, right, true);
            return Value::default();
        }
        let left = self.expr(frame, &b.left);
        if frame.ended {
            return Value::default();
        }
        let right = if matches!(b.op, BinOp::And(_) | BinOp::Or(_)) {
            // The right side of `&&` and `||` may not run. It runs in the scope around it, so what a let chain
            // binds holds in the branch it guards.
            let before = frame.env.clone();
            let mark = frame.declared.len();
            let value = self.expr(frame, &b.right);
            // What it binds, even a name bound before, hides what the names held: only the way that ran has them.
            let bound: Env = frame
                .declared
                .get(mark..)
                .unwrap_or_default()
                .iter()
                .filter_map(|name| Some((name.clone(), frame.env.get(name)?.clone())))
                .collect();
            let runs = Arm { env: std::mem::take(&mut frame.env), ended: std::mem::take(&mut frame.ended), value };
            let skips = Arm { env: before.clone(), ended: false, value: Value::default() };
            let value = Self::join(frame, before, vec![runs, skips]);
            frame.env.extend(bound);
            value
        } else {
            self.expr(frame, &b.right)
        };
        if frame.ended {
            return Value::default();
        }
        self.made_from(frame, left.data.into_iter().chain(right.data).collect(), b.span())
    }

    /// `target = value` or, `compound`, `target += value`. What picks the place (an index) runs after the value.
    /// A local the box made is one creation however often it is reassigned (Rule 4.3): it is made from `value`
    /// and the place's picks too. Another local now holds `value`, or after `+=` a value made from what it held
    /// and `value`. A place in a value the box did not make (a field, an element, `*x`) changes that value
    /// (Rule 5.2), and a place in a store writes it, from `value` and the picks, unread unless `+=` reads it
    /// first (Rule 3.4).
    fn assign(&mut self, frame: &mut Frame, target: &Expr, mut value: Value, compound: bool) {
        if !frame.ended
            && let Some((store, d, _)) = self.store_root(frame, target)
        {
            // What an accessor is handed and what picks the place run once; `+=` reads the store first.
            self.accessor_args(frame, target);
            let picks = self.picks(frame, target);
            if compound && !frame.ended {
                self.store_read(frame, &store, d, target.span());
            }
            if !frame.ended {
                self.store_write(frame, &store, d, value.data.into_iter().chain(picks).collect(), target.span());
            }
            return;
        }
        let picks = self.picks(frame, target);
        let base = match target {
            Expr::Path(p) => p.path.get_ident().map(name_of),
            Expr::Field(f) => root_name(&f.base),
            Expr::Unary(u) => root_name(&u.expr),
            Expr::Index(i) => root_name(&i.expr),
            _ => None,
        };
        if frame.ended {
            return;
        }
        // A place reached through a call (`*v.get_mut(0).unwrap() = x`, `f().count = x`): the call runs, and what
        // it reaches into changes. Its indexes ran as picks.
        let Some(name) = base else {
            let call = place_base(target);
            if !std::ptr::eq(call, unparen(target)) {
                let place = self.expr(frame, call);
                self.mutate(frame, &place.data, &value.data.iter().chain(&picks).copied().collect(), target.span());
            }
            return;
        };
        let held = frame.env.get(&name).map(|v| v.data.clone()).unwrap_or_default();
        if !matches!(unparen(target), Expr::Path(_)) {
            let held = Self::place_value(frame, target).map_or(held, |v| v.data);
            let from: BTreeSet<D> = value.data.iter().chain(&picks).copied().collect();
            self.mutate(frame, &held, &from, target.span());
            return;
        }
        let own = !held.is_empty()
            && held
                .iter()
                .all(|&d| self.parts.data.get(d).is_some_and(|x| x.part_of.is_none() && x.created_in.as_deref() == Some(&frame.id)));
        if own {
            for d in held {
                if let Some(datum) = self.parts.data.get_mut(d) {
                    datum.deps.extend(value.data.iter().chain(&picks).copied().filter(|x| *x != d));
                }
            }
        } else if matches!(target, Expr::Path(_)) {
            if compound {
                let data = held.into_iter().chain(value.data).collect();
                value = Value { data: self.made_from(frame, data, target.span()).data, ..value };
            }
            // A local keeps the type it was declared with.
            let value = match frame.env.get(&name) {
                Some(old) if value.ty.is_none() => Value { ty: old.ty.clone(), at: old.at.clone(), resolved: old.resolved, ..value },
                _ => value,
            };
            self.bind(frame, &name, value, true);
        }
    }

    /// What picks the place `target` names, walked: the indexes in it.
    fn picks(&mut self, frame: &mut Frame, target: &Expr) -> BTreeSet<D> {
        match target {
            Expr::Index(i) => {
                let mut picks = self.picks(frame, &i.expr);
                picks.extend(self.expr(frame, &i.index).data);
                picks
            }
            Expr::Field(f) => self.picks(frame, &f.base),
            Expr::Unary(u) => self.picks(frame, &u.expr),
            Expr::Paren(p) => self.picks(frame, &p.expr),
            Expr::MethodCall(m) if self.is_accessor(m) => self.picks(frame, &m.receiver),
            _ => BTreeSet::new(),
        }
    }

    /// The arguments of the accessors a store is reached through, walked for what they do: `expect`'s message.
    fn accessor_args(&mut self, frame: &mut Frame, e: &Expr) {
        match unparen(e) {
            Expr::MethodCall(m) if self.is_accessor(m) => {
                self.accessor_args(frame, &m.receiver);
                for a in &m.args {
                    self.expr(frame, a);
                }
            }
            Expr::Field(syn::ExprField { base: inner, .. })
            | Expr::Index(syn::ExprIndex { expr: inner, .. })
            | Expr::Unary(syn::ExprUnary { expr: inner, .. })
            | Expr::Reference(syn::ExprReference { expr: inner, .. }) => self.accessor_args(frame, inner),
            _ => {}
        }
    }

    /// `base.key`: what a struct literal put in the field, else the value itself, typed by the field.
    fn access(&self, frame: &Frame, base: &Value, key: &str) -> Value {
        if let Some(v) = base.fields.get(key) {
            return v.clone();
        }
        let (ty, at) = self.field_type(frame.module.krate, base, key);
        Value { data: base.data.clone(), ty, at, ..Value::default() }
    }

    /// A path: a local, a `static` read (Rule 3.3), else a unit struct the box makes (Rule 1.7).
    fn path_expr(&mut self, frame: &mut Frame, p: &syn::ExprPath) -> Value {
        if let Some(ident) = p.path.get_ident()
            && let Some(v) = frame.env.get(&name_of(ident))
        {
            let v = v.clone();
            // A thread-local's value in `with`'s closure is read where it is used.
            if let Some(store) = &v.store {
                for &d in &v.data {
                    self.store_read(frame, store, d, p.span());
                }
            }
            return Value { store: None, ..v };
        }
        if let Some((store, d, value)) = self.static_at(frame, p) {
            self.store_read(frame, &store, d, p.span());
            return value;
        }
        let segments: Vec<String> = p.path.segments.iter().map(|s| name_of(&s.ident)).collect();
        if p.qself.is_none() && self.index.is_type(&frame.module, frame.owner.as_deref(), &segments) {
            return self.construct(frame, BTreeSet::new(), &segments, p.span());
        }
        if p.qself.is_none()
            && let Some(e) = self.variant_of(frame, &segments)
        {
            return self.construct(frame, BTreeSet::new(), e, p.span());
        }
        Value::default()
    }

    /// The enum a path names a variant of (`Kind::A`, `Self::A`): the path without its last segment.
    fn variant_of<'s>(&self, frame: &Frame, segments: &'s [String]) -> Option<&'s [String]> {
        let (variant, prefix) = segments.split_last()?;
        if prefix.is_empty() {
            return None;
        }
        let decl = self.index.declared(&frame.module, frame.owner.as_deref(), prefix)?;
        let (t, _) = self.index.type_fact(Some(&decl), &decl.name, frame.module.krate)?;
        (t.kind == TypeKind::Enum && t.variants.contains(variant)).then_some(prefix)
    }

    /// Whether a value of type `ty` may be of any type: a trait object, an `impl Trait`, a type parameter, or a
    /// trait. `decl` is where the type is declared, when it resolves; else a trait is found by its name.
    fn any_type(&self, frame: &Frame, ty: &str, decl: Option<&Decl>) -> bool {
        let t = strip(ty);
        if t.starts_with("dyn ") || t.starts_with("impl ") {
            return true;
        }
        let Some(name) = type_name(t) else { return false };
        if frame.generics.contains(&name) {
            return true;
        }
        // A path the workspace does not declare is an outside type, not a workspace trait of its last name.
        decl.map_or_else(
            || type_path(t).is_none_or(|p| p.len() == 1) && self.index.is_trait(&name, frame.module.krate),
            |d| self.index.type_fact(Some(d), &d.name, frame.module.krate).is_some_and(|(f, _)| f.kind == TypeKind::Trait),
        )
    }

    /// A value of the workspace type `segments` names, made by the box from `data`.
    /// Its type is the path as written, which finds the right declaration; its label hint is the type's name.
    fn construct(&mut self, frame: &Frame, data: BTreeSet<D>, segments: &[String], span: Span) -> Value {
        let owner = frame.owner.as_deref();
        let hint = segments.last().map(|last| written(last, owner));
        let d = self.made(frame, data, span, hint);
        Value::typed(d, Some(written(&segments.join("::"), owner)), &frame.module)
    }

    /// A struct literal's fields; `by_key` names each new value by its field (Rule 2.5).
    fn struct_lit(&mut self, frame: &mut Frame, s: &syn::ExprStruct, by_key: bool) -> Value {
        let path: Vec<String> = s.path.segments.iter().map(|seg| name_of(&seg.ident)).collect();
        let ty = Some(written(&path.join("::"), frame.owner.as_deref()));
        let mut out = Value::default().with_type(ty, &frame.module);
        for fv in &s.fields {
            let key = member(&fv.member);
            let v = self.expr(frame, &fv.expr);
            if by_key {
                for &d in &v.data {
                    self.local(frame, d, &key, true);
                }
            }
            out.data.extend(v.data.iter().copied());
            out.fields.insert(key, v);
        }
        if let Some(rest) = &s.rest {
            let r = self.expr(frame, rest);
            out.data.extend(r.data);
        }
        out
    }

    /// An argument: a struct literal handed to a call is what it holds (Rule 2.5).
    fn arg(&mut self, frame: &mut Frame, e: &Expr) -> Value {
        if frame.ended {
            return Value::default();
        }
        match e {
            Expr::Struct(s) => self.struct_lit(frame, s, true),
            _ if let Some(c) = closure_of(e) => {
                self.claims(frame, c.span(), || Made::Closure(c.clone()));
                Value::default()
            }
            _ => self.expr(frame, e),
        }
    }

    fn call_expr(&mut self, frame: &mut Frame, c: &syn::ExprCall) -> Value {
        // A callee that is not a path or a closure runs first.
        let callee = (!matches!(&*c.func, Expr::Path(_)) && closure_of(&c.func).is_none()).then(|| self.expr(frame, &c.func));
        if frame.ended {
            return Value::default();
        }
        let args: Vec<Value> = c.args.iter().map(|a| self.arg(frame, a)).collect();
        if frame.ended {
            return Value::default();
        }
        // A closure called where it is written runs there, its parameters bound to the arguments (Rule 1.12).
        if let Some(f) = closure_of(&c.func) {
            return self.closure(frame, f, &args, &Value::default());
        }
        let closures: Vec<&syn::ExprClosure> = closures(c.args.iter());
        let Expr::Path(p) = &*c.func else {
            self.borrowed_mut(frame, &args, callee.as_ref(), c.span());
            return self.outside(frame, callee.as_ref(), args, &closures, "call", c.span());
        };
        let segments: Vec<String> = p.path.segments.iter().map(|s| name_of(&s.ident)).collect();
        let last = segments.last().cloned().unwrap_or_default();
        let local = p.path.get_ident().and_then(|i| frame.env.get(&name_of(i))).cloned();
        // A local of a callable type (a type parameter, `dyn Fn`, `impl Fn`) may be any function: which one runs is
        // not known, and what it hands back is made by no box (Rule 9.3).
        if let Some(f) = &local
            && f.ty.as_deref().is_some_and(|t| self.any_type(frame, t, None))
        {
            let what = self.text(frame, c.func.span()).unwrap_or_default();
            self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}()")));
            for closure in &closures {
                self.closure(frame, closure, &[], &Value::default());
            }
            return Value::of(self.opaque(frame, c.span(), Some(format!("{last}()"))));
        }
        let local = local.is_some();
        if !local && p.qself.is_none() {
            if let Some(callee) = self.index.function(&frame.module, frame.owner.as_deref(), &segments) {
                return self.call(frame, &callee, args, c.span());
            }
            // A tuple struct's constructor: the box makes the value (Rule 1.7).
            if self.index.is_type(&frame.module, frame.owner.as_deref(), &segments) {
                let data = args.iter().flat_map(|a| a.data.iter().copied()).collect();
                return self.construct(frame, data, &segments, c.span());
            }
            // A derived `Default` of a workspace type: the box makes the value (Rule 1.7).
            if let Some((name, ty)) = segments.split_last()
                && name == "default"
                && args.is_empty()
                && self.index.is_type(&frame.module, frame.owner.as_deref(), ty)
            {
                return self.construct(frame, BTreeSet::new(), ty, c.span());
            }
            if let Some(e) = self.variant_of(frame, &segments) {
                let data = args.iter().flat_map(|a| a.data.iter().copied()).collect();
                return self.construct(frame, data, e, c.span());
            }
            let holder = matches!(segments.as_slice(), [ty, new] if HOLDERS.contains(&ty.as_str()) && new == "new");
            if WRAPPERS.contains(&last.as_str()) || holder {
                return args.into_iter().fold(Value::default(), Value::or);
            }
        }
        // A path into an outside crate means what the catalog says of its whole path (Rules 6.3, 6.7, 6.8).
        let path = (!local && p.qself.is_none()).then(|| self.outside_path(frame, &frame.module, &segments)).flatten();
        let (ty, guessed) = path.as_deref().and_then(returned_type).map_or((None, false), |(ty, guessed)| (Some(ty), guessed));
        let resolved = ty.is_some();
        if let Some(path) = &path {
            let written = Written::new(c.func.span().byte_range(), c.args.iter().map(Spanned::span));
            // `Type::method(&mut x, …)` is `x.method(…)`: its receiver is no argument the catalog counts.
            let owner = path.split_last().map(|(_, owner)| owner);
            let by_path = args.first().is_some_and(|a| owner.is_some_and(|o| self.outside_type(frame, a).as_deref() == Some(o)));
            let (receiver, given) = match args.split_first() {
                Some((receiver, rest)) if by_path => (Some(receiver), rest),
                _ => (None, args.as_slice()),
            };
            if let Some(v) = self.catalog_call(frame, path, receiver, given, &closures, c.span(), &written) {
                return Value { guessed, resolved, ..v.with_type(ty, &frame.module) };
            }
        }
        self.borrowed_mut(frame, &args, None, c.span());
        Value { guessed, resolved, ..self.outside(frame, None, args, &closures, &last, c.span()).with_type(ty, &frame.module) }
    }

    fn method_call(&mut self, frame: &mut Frame, m: &syn::ExprMethodCall) -> Value {
        let name = name_of(&m.method);
        // A store reached through accessors, handed to `with`'s closure or changed by a standard method, is not
        // read for it. A method of the workspace by that name may be what runs, so the store is read as any value.
        let unread = (WITH.contains(&name.as_str()) || mutates(&name, m.args.len())) && !self.index.has_method(&name);
        if unread
            && !frame.ended
            && let Some((store, d, value)) = self.store_root(frame, &m.receiver)
            && !self.method_path(frame, &value, &name).is_some_and(|p| self.covers(&p))
        {
            return self.store_method(frame, m, &name, &store, d, &value);
        }
        let receiver = self.expr(frame, &m.receiver);
        let args: Vec<Value> = m.args.iter().map(|a| self.arg(frame, a)).collect();
        if frame.ended {
            return Value::default();
        }
        let closures: Vec<&syn::ExprClosure> = closures(m.args.iter());
        let near = frame.module.krate;
        // An alias is the type it names (`use b::Item as Thing`).
        let (ty, decl) = self.type_key(&receiver);
        // A trait object, an `impl Trait` or a type parameter may be any type with the method: which one runs is
        // not known, a default body included. Such a call is never entered.
        let any_type = receiver.ty.as_deref().is_some_and(|t| self.any_type(frame, t, decl.as_ref()));
        if any_type {
            if self.index.has_method(&name) {
                let what = self.text(frame, m.receiver.span()).unwrap_or_default();
                self.parts.gaps.insert((frame.id.clone(), format!("dynamic-dispatch {what}.{name}")));
                // What it hands back is made by no box (Rule 9.3); the closures it is given still run.
                for c in &closures {
                    let each = self.element(&receiver);
                    self.closure(frame, c, &[], &each);
                }
                return Value::of(self.opaque(frame, m.span(), Some(format!("{name}()"))));
            }
        } else if let Some(t) = &ty
            && let Some(callee) = self.index.method(t, decl.as_ref(), near, &name)
        {
            return self.call(frame, &callee, std::iter::once(receiver).chain(args).collect(), m.span());
        }
        // A method of an outside crate's type means what the catalog says of it (Rules 6.3, 6.7, 6.8), before what
        // its name alone would.
        let written = Written::method(m);
        let path = self.method_path(frame, &receiver, &name);
        let covered = path.as_deref().is_some_and(|p| self.covers(p));
        if covered
            && let Some(path) = &path
            && let Some(v) = self.catalog_call(frame, path, Some(&receiver), &args, &closures, m.span(), &written)
        {
            return v;
        }
        // A lock's `read()` and `write()` reach what it holds; with arguments they are io's.
        let same = SAME.contains(&name.as_str()) || (matches!(name.as_str(), "read" | "write") && m.args.is_empty());
        if same && closures.is_empty() {
            let unwraps = matches!(name.as_str(), "unwrap" | "expect" | "unwrap_or_default");
            let ty = if unwraps { receiver.ty.as_deref().and_then(inner) } else { receiver.ty.clone() };
            // A copy or a shared borrow of a `&mut T` is a `T`, and borrows nothing mutably.
            if SHARES.contains(&name.as_str()) {
                let ty = ty.map(|t| mut_target(&t).map(str::to_owned).unwrap_or(t));
                return Value { ty, mut_borrow: false, ..receiver };
            }
            return Value { ty, ..receiver };
        }
        // One no entry covers is listed (Rule 1.6).
        if !covered
            && let Some(path) = &path
            && let Some(v) = self.catalog_call(frame, path, Some(&receiver), &args, &closures, m.span(), &written)
        {
            return v;
        }
        let mut from: BTreeSet<D> = args.iter().flat_map(|a| a.data.iter().copied()).collect();
        self.borrowed_mut(frame, &args, Some(&receiver), m.span());
        let mut result = self.outside(frame, Some(&receiver), args, &closures, &name, m.span());
        let unwraps = matches!(name.as_str(), "unwrap_or" | "unwrap_or_else");
        if unwraps || ADAPTERS.contains(&name.as_str()) {
            result.ty = if unwraps { receiver.ty.as_deref().and_then(inner) } else { receiver.ty.clone() };
            result.at.clone_from(&receiver.at);
            result.guessed = receiver.guessed;
            result.resolved = receiver.resolved;
        }
        if mutates(&name, m.args.len()) {
            if !closures.is_empty() {
                from.extend(self.decided(frame, &result, &receiver.data));
            }
            self.mutate(frame, &receiver.data, &from, m.span());
        }
        result
    }

    /// A standard method on a store `value` reached without reading it: `with`'s closures run with the store as
    /// their parameter, and a mutator writes the store from its arguments and what picks the element it changes
    /// (Rule 3.4). One that hands back what the store held, or hands its elements to a closure, reads it too.
    fn store_method(&mut self, frame: &mut Frame, m: &syn::ExprMethodCall, name: &str, store: &str, d: D, value: &Value) -> Value {
        self.accessor_args(frame, &m.receiver);
        let picks = self.picks(frame, &m.receiver);
        let args: Vec<Value> = m.args.iter().map(|a| self.arg(frame, a)).collect();
        if frame.ended {
            return Value::default();
        }
        // A method of an outside crate's type: no entry covers it (one that does is no store method), so it is
        // listed, or dismissed (Rule 1.6).
        if let Some(path) = self.method_path(frame, value, name) {
            self.catalog_call(frame, &path, Some(value), &args, &[], m.span(), &Written::method(m));
        }
        let closures: Vec<&syn::ExprClosure> = closures(m.args.iter());
        if WITH.contains(&name) {
            let value = Value { store: Some(store.to_owned()), ..value.clone() };
            return closures.iter().fold(Value::default(), |out, c| {
                let v = self.closure(frame, c, std::slice::from_ref(&value), &Value::default());
                out.or(v)
            });
        }
        let mut from: BTreeSet<D> = args.iter().flat_map(|a| a.data.iter().copied()).chain(picks).collect();
        let reads = hands_back(name, value.ty.as_deref()) || !closures.is_empty();
        if reads {
            self.store_read(frame, store, d, m.span());
        }
        let receiver = reads.then_some(value);
        self.borrowed_mut(frame, &args, receiver, m.span());
        let result = self.outside(frame, receiver, args, &closures, name, m.span());
        if !closures.is_empty() {
            from.extend(self.decided(frame, &result, &BTreeSet::from([d])));
        }
        self.store_write(frame, store, d, from, m.span());
        result
    }

    /// What the closures of a call that made `result` decided with (`retain`'s predicate), as the frame's box
    /// has it, but for `changed`, the value the call changes.
    fn decided(&self, frame: &Frame, result: &Value, changed: &BTreeSet<D>) -> BTreeSet<D> {
        let deps = result.data.iter().filter_map(|&r| self.parts.data.get(r)).flat_map(|x| x.deps.iter().copied()).collect();
        self.resolve_in(frame, &deps).into_iter().filter(|x| !changed.contains(x)).collect()
    }

    /// The whole path of the method `name` on `receiver`, when its type is an outside crate's: `f.write_all` on a
    /// `File` read after `use std::fs::File` is `std::fs::File::write_all`.
    fn method_path(&self, frame: &Frame, receiver: &Value, name: &str) -> Option<Vec<String>> {
        // `Option`'s and `Result`'s own methods, on a value that is one or may be.
        let wrapped = receiver.guessed || receiver.ty.as_deref().is_some_and(is_wrapper);
        if wrapped && COMBINATORS.contains(&name) {
            return None;
        }
        let mut path = self.outside_type(frame, receiver)?;
        path.push(name.to_owned());
        Some(path)
    }

    /// The whole path of `value`'s type, when it is an outside crate's.
    fn outside_type(&self, frame: &Frame, value: &Value) -> Option<Vec<String>> {
        let ty = type_path(value.ty.as_deref()?)?;
        if value.resolved {
            return Some(ty);
        }
        self.outside_path(frame, value.at.as_ref().unwrap_or(&frame.module), &ty)
    }

    /// The whole path of the outside item `segments` names in module `at`, unless its first name is the frame's
    /// own: a type parameter (`T::default`) or an item its body declares.
    fn outside_path(&self, frame: &Frame, at: &ModKey, segments: &[String]) -> Option<Vec<String>> {
        let first = segments.first()?;
        if frame.generics.contains(first) || frame.items.contains(first) {
            return None;
        }
        self.index.outside(at, segments)
    }

    /// Whether a catalog entry covers the outside call `path`: the entry then says what the call means, whatever
    /// the method's name alone would.
    fn covers(&self, path: &[String]) -> bool {
        let Some((module, rest)) = path.split_first() else { return false };
        let function = rest.join(".");
        let c = self.catalog;
        c.exchange_entry(module, &function).is_some()
            || c.sink(module, &function).is_some()
            || c.fluent_entry(module, &function).is_some()
            || c.ignore_entry(module, &function).is_some()
    }

    /// A call into an outside crate, by its whole `path`, as the catalog has it: an actor answers it (Rule 6.7),
    /// a sink takes its payload (Rules 6.3 and 6.8), or a fluent method hands back its receiver with what it was
    /// given (Rule 6.12). None when the catalog says nothing, or dismisses it: the call is then the box's own
    /// (Rule 1.6), and one into a crate other than the standard library's is listed for a person to teach. The
    /// closures it is given run (Rule 1.17): an actor's answer is their argument, and what they make of it is
    /// what the call hands back.
    #[expect(clippy::too_many_arguments, reason = "a call's parts as written and as walked; a struct would only rename them")]
    fn catalog_call(
        &mut self,
        frame: &mut Frame,
        path: &[String],
        receiver: Option<&Value>,
        args: &[Value],
        closures: &[&syn::ExprClosure],
        span: Span,
        written: &Written,
    ) -> Option<Value> {
        let (module, rest) = path.split_first()?;
        if rest.is_empty() {
            return None;
        }
        let function = rest.join(".");
        if let Some(x) = self.catalog.exchange_entry(module, &function) {
            let (actor, key) = (x.actor.clone(), x.function.clone());
            self.hit(frame, "exchange", module, &key, span);
            let answer = self.ask_actor(frame, &actor, &function, receiver, args, span);
            let made = closures.iter().fold(Value::default(), |out, c| {
                let v = self.closure(frame, c, std::slice::from_ref(&answer), &answer);
                out.or(v)
            });
            return Some(if closures.is_empty() { answer } else { made });
        }
        if let Some(sink) = self.catalog.sink(module, &function).cloned() {
            self.hit(frame, "sink", module, &sink.function, span);
            self.sink_call(frame, &sink, &function, args, span);
            self.run_closures(frame, receiver, closures);
            return Some(Value::default());
        }
        if let Some(f) = self.catalog.fluent_entry(module, &function) {
            let key = f.function.clone();
            self.hit(frame, "fluent", module, &key, span);
            self.run_closures(frame, receiver, closures);
            let receiver = receiver.cloned().unwrap_or_default();
            let data = args.iter().flat_map(|a| a.data.iter().copied()).chain(receiver.data.iter().copied()).collect();
            return Some(Value { data, ..receiver });
        }
        if let Some(i) = self.catalog.ignore_entry(module, &function) {
            let key = i.function.clone();
            self.hit(frame, "ignore", module, &key, span);
        } else if !STANDARD.contains(&module.as_str()) {
            self.unknown(frame, module, &function, span, written);
        }
        None
    }

    /// The catalog entry `module`'s `function` (its own key, `*` and all) applied at `span`.
    fn hit(&mut self, frame: &Frame, kind: &str, module: &str, function: &str, span: Span) {
        let hit = Hit {
            site: format!("{}:{}", frame.file, line_of(span)),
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
    fn unknown(&mut self, frame: &Frame, module: &str, function: &str, span: Span, written: &Written) {
        let keys = widen(module, function);
        let site = format!("{}:{}", frame.file, line_of(span));
        if self.parts.unknown.iter().any(|u| u.site == site && u.keys.first() == keys.first()) {
            return;
        }
        let text = |at: &Range<usize>| self.source(frame, at.clone()).map(one_line).unwrap_or_default();
        let call = UnknownCall {
            site,
            box_id: frame.id.clone(),
            keys,
            callee: text(&written.callee),
            args: written.args.iter().map(text).collect(),
            starts: Vec::new(),
        };
        self.parts.unknown.push(call);
    }

    /// An exchange with the actor that answers a call (Rule 6.7), given the call's receiver (a request being
    /// built) and arguments. The actor makes its answer from them, and the box has it as got back; a `&mut` it
    /// was handed is written from the answer.
    fn ask_actor(&mut self, frame: &mut Frame, actor: &str, function: &str, receiver: Option<&Value>, args: &[Value], span: Span) -> Value {
        let given: BTreeSet<D> = receiver.into_iter().chain(args).flat_map(|a| a.data.iter().copied()).collect();
        let last = function.rsplit('.').next().unwrap_or(function);
        let d = self.opaque(frame, span, Some(format!("{last}()")));
        if let Some(datum) = self.parts.data.get_mut(d) {
            datum.deps.clone_from(&given);
        }
        self.actor_line(format!("actor {actor} : answers {function}"));
        self.exchange(frame, &format!("actor:{actor}"), given, BTreeSet::from([d]), span);
        self.with_function(function);
        frame.inset.insert(d);
        self.borrowed_mut(frame, args, Some(&Value::of(d)), span);
        Value::of(d)
    }

    /// A call the catalog names a sink: it delivers its payload argument (Rule 6.3), to its own actor in an
    /// exchange that gives what the call was handed when it names one (Rule 6.8), else to the use case's actor
    /// through each caller.
    fn sink_call(&mut self, frame: &mut Frame, sink: &Sink, function: &str, args: &[Value], span: Span) {
        let delivered = args.get(sink.payload).map(|a| a.data.clone()).unwrap_or_default();
        if let Some(actor) = &sink.actor {
            let given = args.iter().flat_map(|a| a.data.iter().copied()).collect();
            self.actor_line(format!("actor {actor} : receives {function}"));
            self.exchange(frame, &format!("actor:{actor}"), given, BTreeSet::new(), span);
            self.with_function(function);
        } else {
            let inputs = args.iter().enumerate().filter(|(i, _)| *i != sink.payload).flat_map(|(_, a)| a.data.iter().copied());
            self.parts.sink_inputs.extend(inputs);
            frame.delivered.extend(&delivered);
        }
        if !delivered.is_empty() {
            self.parts.delivers.entry(frame.id.clone()).or_default().extend(delivered);
        }
    }

    fn actor_line(&mut self, line: String) {
        if !self.parts.actors.contains(&line) {
            self.parts.actors.push(line);
        }
    }

    /// The last exchange is a call of the catalog's `function`.
    fn with_function(&mut self, function: &str) {
        if let Some(x) = self.parts.exchanges.last_mut() {
            x.function = Some(function.to_owned());
        }
    }

    /// Each `&mut x`, or value whose type is written `&mut …`, handed to a call that leaves the workspace may be
    /// changed by it, from what else the call is handed (Rule 5.2).
    fn borrowed_mut(&mut self, frame: &mut Frame, args: &[Value], receiver: Option<&Value>, span: Span) {
        for (i, arg) in args.iter().enumerate() {
            if arg.mut_borrow || arg.ty.as_deref().is_some_and(is_mut_ref) {
                let others = args.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, v)| v);
                let from = receiver.into_iter().chain(others).flat_map(|v| v.data.iter().copied()).collect();
                self.mutate(frame, &arg.data, &from, span);
            }
        }
    }

    /// A call that leaves the workspace: the box makes its result from what it hands the call (Rule 1.6). Each
    /// closure it is given runs, with an element of the receiver as its argument (Rule 1.17); a fold's closure
    /// takes the fold's first argument as its accumulator, and `fold`'s result has that argument's type.
    fn outside(
        &mut self,
        frame: &mut Frame,
        receiver: Option<&Value>,
        args: Vec<Value>,
        closures: &[&syn::ExprClosure],
        name: &str,
        span: Span,
    ) -> Value {
        let init = match args.first() {
            Some(init) if FOLDS.contains(&name) && !closures.is_empty() => Some(init.clone()),
            _ => None,
        };
        let mut deps: BTreeSet<D> = receiver.iter().flat_map(|r| r.data.iter().copied()).collect();
        deps.extend(args.into_iter().flat_map(|a| a.data));
        let each = receiver.map(|r| self.element(r)).unwrap_or_default();
        let lead = init.iter().cloned().collect::<Vec<_>>();
        deps.extend(closures.iter().flat_map(|c| self.closure(frame, c, &lead, &each).data).collect::<BTreeSet<D>>());
        let made = Value::of(self.made(frame, deps, span, Some(format!("{name}()"))));
        // `fold` hands back the accumulator; `try_fold` the closure's `Result` or `Option` of it, left untyped.
        match init {
            Some(init) if name != "try_fold" => Value { ty: init.ty, at: init.at, guessed: init.guessed, resolved: init.resolved, ..made },
            _ => made,
        }
    }

    /// Runs each closure a call that leaves the workspace is given, with an element of its receiver as the
    /// argument (Rule 1.17); the data they hand back.
    fn run_closures(&mut self, frame: &mut Frame, receiver: Option<&Value>, closures: &[&syn::ExprClosure]) -> BTreeSet<D> {
        let each = receiver.map(|r| self.element(r)).unwrap_or_default();
        closures.iter().flat_map(|c| self.closure(frame, c, &[], &each).data).collect()
    }

    /// Runs a closure where it is written, in the box that encloses it and in a scope of its own: its parameters
    /// are bound to `args`, and past them to `rest`. A `return` in it ends only the closure.
    fn closure(&mut self, frame: &mut Frame, c: &syn::ExprClosure, args: &[Value], rest: &Value) -> Value {
        if self.claims(frame, c.span(), || Made::Closure(c.clone())) {
            return Value::default();
        }
        self.isolated(frame, |walk, frame| {
            walk.scoped(frame, |walk, frame| {
                for (i, p) in c.inputs.iter().enumerate() {
                    walk.pattern(frame, p, args.get(i).unwrap_or(rest).clone());
                }
                walk.expr(frame, &c.body)
            })
        })
    }

    /// Runs `walk` as a body of its own inside the frame (a closure, an async block): its `return`s, jumps and
    /// ending stay inside it, and its value is its tail or what it returns.
    fn isolated(&mut self, frame: &mut Frame, walk: impl FnOnce(&mut Self, &mut Frame) -> Value) -> Value {
        let outer = std::mem::take(&mut frame.returned);
        let ended = std::mem::take(&mut frame.ended);
        let targets = std::mem::take(&mut frame.targets);
        let v = walk(self, frame);
        let inner = std::mem::replace(&mut frame.returned, outer);
        frame.ended = ended;
        frame.targets = targets;
        v.or(inner)
    }

    /// A macro, never expanded: when its body reads as expressions (`format!("{}", a)`, `vec![a, b]`), the box
    /// makes its result from them and from the names a format string captures (`{name}`).
    fn macro_call(&mut self, frame: &mut Frame, mac: &syn::Macro) -> Value {
        let name = mac.path.segments.last().map(|s| name_of(&s.ident)).unwrap_or_default();
        let exprs = macro_args(mac);
        // The macro its path names, a bare one the standard library's by name unless the body declares it.
        let segments: Vec<String> = mac.path.segments.iter().map(|s| name_of(&s.ident)).collect();
        let path = match (self.index.outside_named(&frame.module, &segments), segments.as_slice()) {
            (Some(path), _) => Some(path),
            (None, [bare]) if !frame.items.contains(bare) => Some(vec!["std".to_owned(), bare.clone()]),
            _ => None,
        };
        // A body that reads as no expressions is still the macro's: the catalog has it, given nothing it can name.
        let Ok(exprs) = exprs else {
            let written = Written::new(mac.path.span().byte_range(), []);
            return self.catalog_macro(frame, path, &[], mac.span(), &written).unwrap_or_default();
        };
        // What the standard library's macros do goes only for them, by the name they resolve to.
        let standard = match path.as_deref() {
            Some([krate, name]) if STANDARD.contains(&krate.as_str()) => name.as_str(),
            _ => "",
        };
        // `write!(dst, …)` is `dst.write_fmt(…)`: its destination is no part of what it formats.
        let writes = matches!(standard, "write" | "writeln");
        let dest = match exprs.first() {
            Some(e) if writes => Some(self.expr(frame, e)),
            _ => None,
        };
        let mut data = BTreeSet::new();
        // Only a formatting macro's format string captures names: the first argument, `write!`'s and `assert!`'s
        // second, `assert_eq!`'s third. A macro known to take none captures nothing; any other may be one, so each
        // of its literals may capture.
        let format = match standard {
            "write" | "writeln" | "assert" | "debug_assert" | "ensure" => Format::At(1),
            "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => Format::At(2),
            "vec" | "matches" | "concat" | "stringify" | "include_str" | "include_bytes" | "env" | "option_env" | "cfg" => Format::None,
            "format" | "format_args" | "print" | "println" | "eprint" | "eprintln" | "panic" | "unreachable" | "todo" | "unimplemented"
            | "trace" | "debug" | "info" | "warn" | "error" | "anyhow" | "bail" | "format_err" => Format::At(0),
            _ => Format::Any,
        };
        // Each argument's own value, for a macro not known to format: a catalog entry may name one of them.
        let mut each = Vec::new();
        for (i, e) in exprs.iter().enumerate().skip(usize::from(writes)) {
            let mut v = self.expr(frame, e);
            if (matches!(format, Format::Any) || matches!(format, Format::At(at) if at == i))
                && let Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = e
            {
                for captured in captures(&s.value()) {
                    v.data.extend(frame.env.get(&captured).map(|v| v.data.clone()).unwrap_or_default());
                }
            }
            data.extend(v.data.iter().copied());
            each.push(v);
        }
        if frame.ended {
            return Value::default();
        }
        // A macro given nothing makes nothing, but `vec![]` and `println!()` (a line all the same); it still
        // reaches the catalog.
        let makes = !exprs.is_empty() || matches!(standard, "vec" | "println" | "eprintln");
        let d = self.made(frame, data, mac.span(), Some(format!("{name}!()")));
        let written = Written::new(mac.path.span().byte_range(), exprs.iter().map(Spanned::span));
        if let Some(dest) = dest {
            // To a destination the catalog knows (stdout), a sink; else what it formats is written into it (Rule 5.2).
            let path = self.method_path(frame, &dest, "write_fmt");
            let known = path.and_then(|path| self.catalog_call(frame, &path, Some(&dest), &[Value::of(d)], &[], mac.span(), &written));
            if known.is_none() {
                self.mutate(frame, &dest.data, &BTreeSet::from([d]), mac.span());
            }
            return Value::default();
        }
        let args = if matches!(format, Format::Any) { each } else { vec![Value::of(d)] };
        if let Some(v) = self.catalog_macro(frame, path, &args, mac.span(), &written) {
            return v;
        }
        if makes { Value::of(d) } else { Value::default() }
    }

    /// A macro call by the whole `path` of the macro, as the catalog has it: by its last name with `!`.
    fn catalog_macro(
        &mut self,
        frame: &mut Frame,
        path: Option<Vec<String>>,
        args: &[Value],
        span: Span,
        written: &Written,
    ) -> Option<Value> {
        let mut path = path?;
        path.last_mut()?.push('!');
        self.catalog_call(frame, &path, None, args, &[], span, written)
    }

    /// The source text at the bytes `at` of the frame's file.
    fn source(&self, frame: &Frame, at: Range<usize>) -> Option<&'w str> {
        self.texts.get(frame.file.as_str())?.get(at)
    }

    fn text(&self, frame: &Frame, span: Span) -> Option<String> {
        let text = self.texts.get(frame.file.as_str())?.get(span.byte_range())?;
        Some(text.chars().filter(|c| !c.is_whitespace()).take(60).collect())
    }
}

/// The names an item binds that a path can start with, all through its block: what it declares and what a `use`
/// brings in. A `macro_rules!`'s macro is seen only after it.
fn item_names(item: &Item) -> Vec<String> {
    let ident = match item {
        Item::Fn(f) => &f.sig.ident,
        Item::Struct(s) => &s.ident,
        Item::Enum(e) => &e.ident,
        Item::Union(u) => &u.ident,
        Item::Trait(t) => &t.ident,
        Item::Type(t) => &t.ident,
        Item::Const(c) => &c.ident,
        Item::Static(s) => &s.ident,
        Item::Mod(m) => &m.ident,
        Item::Use(u) => return use_names(&u.tree, None),
        _ => return Vec::new(),
    };
    vec![name_of(ident)]
}

/// The names a `use` tree binds, `last` being the segment before it (what `self` names).
fn use_names(tree: &syn::UseTree, last: Option<&syn::Ident>) -> Vec<String> {
    match tree {
        syn::UseTree::Path(p) => use_names(&p.tree, Some(&p.ident)),
        syn::UseTree::Name(n) if n.ident == "self" => last.map(name_of).into_iter().collect(),
        syn::UseTree::Name(n) => vec![name_of(&n.ident)],
        syn::UseTree::Rename(r) => vec![name_of(&r.rename)],
        syn::UseTree::Glob(_) => Vec::new(),
        syn::UseTree::Group(g) => g.items.iter().flat_map(|t| use_names(t, last)).collect(),
    }
}

/// A function found again in the syntax tree: its signature, its body, and the generics of the impl or trait it
/// is written in.
pub(crate) struct Found<'f> {
    sig: &'f Signature,
    pub(crate) block: &'f Block,
    outer: Option<&'f syn::Generics>,
    pub(crate) attrs: &'f [syn::Attribute],
}

/// The function `fact` describes, in `items` at the inline modules `scope`.
pub(crate) fn find<'f>(items: &'f [Item], scope: &[String], fact: &FnFact) -> Option<Found<'f>> {
    let here = |sig: &Signature| name_of(&sig.ident) == fact.name && line_of(sig.ident.span()) == fact.line;
    items.iter().find_map(|item| match (item, scope.split_first()) {
        (Item::Fn(f), None) if here(&f.sig) => Some(Found { sig: &f.sig, block: &f.block, outer: None, attrs: &f.attrs }),
        (Item::Impl(imp), None) if facts::impl_names(imp) == (fact.owner.clone().unwrap_or_default(), fact.trait_name.clone()) => {
            imp.items.iter().find_map(|m| match m {
                ImplItem::Fn(m) if here(&m.sig) => {
                    Some(Found { sig: &m.sig, block: &m.block, outer: Some(&imp.generics), attrs: &m.attrs })
                }
                _ => None,
            })
        }
        (Item::Trait(t), None) if fact.owner.as_deref() == Some(name_of(&t.ident).as_str()) => t.items.iter().find_map(|m| match m {
            TraitItem::Fn(m) if here(&m.sig) => {
                m.default.as_ref().map(|block| Found { sig: &m.sig, block, outer: Some(&t.generics), attrs: &m.attrs })
            }
            _ => None,
        }),
        (Item::Mod(m), Some((first, rest))) if name_of(&m.ident) == *first => {
            m.content.as_ref().and_then(|(_, inner)| find(inner, rest, fact))
        }
        _ => None,
    })
}

/// Whether a function hands back nothing: no return type, or `()`.
fn returns_unit(fact: &FnFact) -> bool {
    fact.ret.as_deref().is_none_or(|t| t.trim() == "()")
}

/// Puts back what each name held before a scope that `shadowed` records.
fn unshadow(env: &mut Env, shadowed: BTreeMap<String, Option<Value>>) {
    for (name, before) in shadowed {
        match before {
            Some(v) => env.insert(name, v),
            None => env.remove(&name),
        };
    }
}

/// Each name holds what it holds in any of `envs`.
fn merge(envs: impl IntoIterator<Item = Env>) -> Env {
    let mut out = Env::new();
    for env in envs {
        for (name, v) in env {
            let merged = match out.remove(&name) {
                Some(mine) => mine.or(v),
                None => v,
            };
            out.insert(name, merged);
        }
    }
    out
}

/// `e` without the parentheses around it.
fn unparen(e: &Expr) -> &Expr {
    match e {
        Expr::Paren(p) => unparen(&p.expr),
        Expr::Group(g) => unparen(&g.expr),
        _ => e,
    }
}

/// The closure `e` is, through parentheses.
fn closure_of(e: &Expr) -> Option<&syn::ExprClosure> {
    if let Expr::Closure(c) = unparen(e) { Some(c) } else { None }
}

fn closures<'e>(args: impl Iterator<Item = &'e Expr>) -> Vec<&'e syn::ExprClosure> {
    args.filter_map(closure_of).collect()
}

/// The local a place expression starts from: `a` of `a.b[0]`.
fn root_name(e: &Expr) -> Option<String> {
    match e {
        Expr::Path(p) => p.path.get_ident().map(name_of),
        Expr::Field(f) => root_name(&f.base),
        Expr::Index(i) => root_name(&i.expr),
        Expr::Unary(u) => root_name(&u.expr),
        Expr::Paren(p) => root_name(&p.expr),
        _ => None,
    }
}

/// Whether `ty` is written as a mutable reference, `&mut T`.
fn is_mut_ref(ty: &str) -> bool {
    mut_target(ty).is_some()
}

/// The `T` of a type written `&mut T`.
fn mut_target(ty: &str) -> Option<&str> {
    Some(ty.trim_start().strip_prefix('&')?.trim_start().strip_prefix("mut ")?.trim_start())
}

/// Whether `e` names a place: a name, or a field, element or deref of one.
fn is_place(e: &Expr) -> bool {
    match unparen(e) {
        Expr::Path(_) | Expr::Unary(syn::ExprUnary { op: UnOp::Deref(_), .. }) => true,
        Expr::Field(f) => is_place(&f.base),
        Expr::Index(i) => is_place(&i.expr),
        _ => false,
    }
}

/// The expression a place is in, under its fields, indexes and derefs: `v.get_mut(0).unwrap()` in
/// `v.get_mut(0).unwrap().count`. A place that is only a name is itself.
fn place_base(e: &Expr) -> &Expr {
    match unparen(e) {
        Expr::Field(f) => place_base(&f.base),
        Expr::Index(i) => place_base(&i.expr),
        Expr::Unary(syn::ExprUnary { op: UnOp::Deref(_), expr, .. }) => place_base(expr),
        other => other,
    }
}

fn member(m: &Member) -> String {
    match m {
        Member::Named(i) => name_of(i),
        Member::Unnamed(i) => i.index.to_string(),
    }
}

/// Where a span starts, as a byte offset.
fn offset(span: Span) -> u32 {
    u32::try_from(span.byte_range().start).unwrap_or(u32::MAX)
}

/// The names a format string captures: `{name}` and `{name:?}`, not `{}`, `{0}` or `{{`.
fn captures(format: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = format;
    while let Some(open) = rest.find('{') {
        let after = rest.get(open + 1..).unwrap_or_default();
        if let Some(escaped) = after.strip_prefix('{') {
            rest = escaped;
            continue;
        }
        let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            out.push(name);
        }
        rest = after;
    }
    out
}

/// `ty` with `Self` read as `owner`.
fn written(ty: &str, owner: Option<&str>) -> String {
    let Some(owner) = owner else { return ty.to_owned() };
    let mut out = String::new();
    let mut word = String::new();
    for c in ty.chars().map(Some).chain([None]) {
        match c {
            Some(c) if c.is_alphanumeric() || c == '_' => word.push(c),
            _ => {
                out.push_str(if word == "Self" { owner } else { &word });
                word.clear();
                out.extend(c);
            }
        }
    }
    out
}

/// A type without the references and pointers around it.
fn strip(ty: &str) -> &str {
    let mut t = ty.trim();
    loop {
        let next = t
            .strip_prefix('&')
            .or_else(|| t.strip_prefix("mut "))
            .or_else(|| t.strip_prefix("*const "))
            .or_else(|| t.strip_prefix("*mut "));
        match next {
            Some(n) => t = n.trim_start(),
            None => return t,
        }
    }
}

/// The path a type is written with, holders included: `&Box<a::Order>` is `Box`.
fn own_path(ty: &str) -> Option<Vec<String>> {
    let t = strip(ty);
    if t.starts_with("dyn ") || t.starts_with("impl ") {
        return None;
    }
    let segments: Vec<String> = split_args(t).0.split("::").map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    (!segments.is_empty()).then_some(segments)
}

/// What a wrapper pattern (`Some(x)`, `Ok(x)`, `Err(e)`) holds of its value's type; `None` for a tuple struct.
/// `Err(e)` holds a `Result`'s error, its second type argument.
fn held_of(path: &syn::Path) -> Option<fn(&str) -> Option<String>> {
    let wrapper = path.segments.last().map(|s| name_of(&s.ident))?;
    if !WRAPPERS.contains(&wrapper.as_str()) {
        return None;
    }
    Some(if wrapper == "Err" { error_type } else { inner })
}

/// The position each element of a tuple pattern takes apart: those after a `..` count from the end when the
/// number of fields is known. When it is not, they are keyed by where they are written, so the name still holds
/// a part of the value, though not one a field of known type.
fn positions(elems: &Punctuated<Pat, Token![,]>, count: Option<usize>) -> Vec<(usize, &Pat)> {
    let rest = elems.iter().position(|p| matches!(p, Pat::Rest(_)));
    let after = rest.map_or(0, |r| elems.len() - r - 1);
    let start = count.and_then(|c| c.checked_sub(after));
    elems
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match rest {
            Some(r) if i == r => None,
            Some(r) if i > r => Some((start.map_or(i, |s| s + (i - r - 1)), p)),
            _ => Some((i, p)),
        })
        .collect()
}

/// A path type's head and its type arguments, split at the top level: `HashMap<K, Vec<V>>` is `HashMap`, `[K, Vec<V>]`.
fn split_args(ty: &str) -> (&str, Vec<&str>) {
    let Some((head, rest)) = ty.split_once('<') else { return (ty, Vec::new()) };
    let Some(inner) = rest.strip_suffix('>') else { return (head, Vec::new()) };
    (head, split_top(inner))
}

/// The element types of a tuple type: `(A, B<C, D>)` is `A`, `B<C, D>`.
fn tuple_types(ty: &str) -> Option<Vec<&str>> {
    let inside = strip(ty).strip_prefix('(')?.strip_suffix(')')?;
    Some(split_top(inside).into_iter().filter(|s| !s.is_empty()).collect())
}

/// A list of types split at its top-level commas.
fn split_top(inner: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let (mut depth, mut start) = (0_i32, 0);
    for (i, c) in inner.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                args.extend(inner.get(start..i).map(str::trim));
                start = i + 1;
            }
            _ => {}
        }
    }
    args.extend(inner.get(start..).map(str::trim));
    args
}

/// The path of a type's own name, without references, holders or arguments: `&Box<crate::a::Order>` is
/// `crate`, `a`, `Order`. A trait object or `impl Trait` has none.
fn type_path(ty: &str) -> Option<Vec<String>> {
    let t = strip(ty);
    if t.starts_with("dyn ") || t.starts_with("impl ") {
        return None;
    }
    let (head, args) = split_args(t);
    let segments: Vec<String> = head.split("::").map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    if segments.last().is_some_and(|last| HOLDERS.contains(&last.as_str())) {
        return type_path(args.first()?);
    }
    (!segments.is_empty()).then_some(segments)
}

/// A type's own name, without references, holders, paths or arguments: `&mut Box<crate::a::Order>` is `Order`.
fn type_name(ty: &str) -> Option<String> {
    let t = strip(ty);
    if let Some(bound) = t.strip_prefix("dyn ").or_else(|| t.strip_prefix("impl ")) {
        return type_name(bound.split(" + ").next()?);
    }
    let (head, args) = split_args(t);
    let last = head.rsplit("::").next()?;
    if HOLDERS.contains(&last) {
        return type_name(args.first()?);
    }
    last.chars().next().filter(|c| c.is_alphabetic()).map(|_| last.to_owned())
}

/// What iterating a value of `ty` gives: `Vec<T>`, `[T]`, `&[T; _]` and `Option<T>` give `T`.
fn element_type(ty: &str) -> Option<String> {
    let t = strip(ty);
    if let Some(inside) = t.strip_prefix('[') {
        let inside = inside.strip_suffix(']')?;
        return Some(inside.split_once(';').map_or(inside, |(e, _)| e).trim().to_owned());
    }
    let (head, args) = split_args(t);
    let last = head.rsplit("::").next()?;
    let first = args.first()?;
    if HOLDERS.contains(&last) { element_type(first) } else { Some((*first).to_owned()) }
}

/// What `Err(e)` holds of a value of `ty`: a `Result<T, E>`'s `E`.
fn error_type(ty: &str) -> Option<String> {
    let (head, args) = split_args(strip(ty));
    match head.rsplit("::").next()? {
        "Result" => args.get(1).map(|a| (*a).to_owned()),
        _ => Some(ty.to_owned()),
    }
}

/// What `unwrap` gives of a value of `ty`: an `Option<T>` or `Result<T, E>` gives `T`.
fn inner(ty: &str) -> Option<String> {
    let (head, args) = split_args(strip(ty));
    match head.rsplit("::").next()? {
        "Option" | "Result" => args.first().map(|a| (*a).to_owned()),
        _ => Some(ty.to_owned()),
    }
}

/// The type a call into an outside crate hands back, as far as its `path` says: `File::create` makes a
/// `std::fs::File`, and `io::stdout()` the `Stdout`. A function of a module says nothing. Whether the type is
/// guessed: a `Type::f` may hand back an `Option` or a `Result` of it.
fn returned_type(path: &[String]) -> Option<(String, bool)> {
    let joined = path.join("::");
    if let Some((_, ty)) = RETURNS.iter().find(|(f, _)| *f == joined) {
        return Some(((*ty).to_owned(), false));
    }
    let (_, owner) = path.split_last()?;
    owner.last()?.starts_with(char::is_uppercase).then(|| (owner.join("::"), true))
}

/// Whether `ty` is an `Option` or a `Result`.
fn is_wrapper(ty: &str) -> bool {
    matches!(split_args(strip(ty)).0.rsplit("::").next(), Some("Option" | "Result"))
}

pub(crate) fn is_optional(ty: &str) -> bool {
    split_args(strip(ty)).0.rsplit("::").next() == Some("Option")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_read_by_their_own_names() {
        assert_eq!(type_name("&mut Box<crate::a::Order>").as_deref(), Some("Order"));
        assert_eq!(type_name("dyn Shape + Send").as_deref(), Some("Shape"));
        assert_eq!(type_name("(u8, u8)"), None);
        assert_eq!(type_path("&Box<crate::a::Order>"), Some(vec!["crate".to_owned(), "a".to_owned(), "Order".to_owned()]));
        assert_eq!(type_path("&dyn Shape"), None);
        assert_eq!(element_type("&[Item]").as_deref(), Some("Item"));
        assert_eq!(element_type("Vec<Item>").as_deref(), Some("Item"));
        assert_eq!(element_type("[u8; _]").as_deref(), Some("u8"));
        assert_eq!(inner("Option<String>").as_deref(), Some("String"));
        assert!(is_optional("&Option<HashMap<K, V>>"));
        assert_eq!(written("Option<Self>", Some("Order")), "Option<Order>");
        assert_eq!(captures(concat!("{a} {{b}} {} {0} {", "c:?}")), ["a", "c"]);
    }
}
