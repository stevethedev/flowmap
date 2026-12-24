//! Stages 3 to 6 for one entry.
//!
//! Walks the call tree in execution order, tracking which datum
//! each value is (Rule 2), and records exchanges (Rule 1), store reads and writes (Rule 3),
//! creations with their dependencies (Rule 4), in-place updates carried back to every caller
//! that passed the datum in (Rule 5), deliveries to actors (Rule 6) and React's
//! components, hooks and callback props (Rule 7). Event handlers met on the way become their
//! own use cases. Then writes the trace.

use oxc_ast::AstKind;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionBody, AssignmentExpression, AssignmentOperator, AssignmentTarget, BinaryOperator,
    BindingPattern, CallExpression, ChainElement, Expression, ForStatementLeft, JSXAttribute, JSXAttributeItem, JSXAttributeName,
    JSXAttributeValue, JSXChild, JSXElement, JSXElementName, LogicalOperator, ObjectPropertyKind, PropertyKey, Span, Statement, SwitchCase,
    TSSignature, TSType, TSTypeAnnotation, TSTypeName, TaggedTemplateExpression, UnaryOperator, VariableDeclaration,
};
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map};
use std::path::Path;

use crate::arena::Arena;
use crate::catalog::{EntryPoint, Sink};
use crate::trace::{EMPTY_SET, Trace};
use crate::tsgo::{self, Tsgo, utf16_offset};
use crate::workspace::{FieldValue, FnDef, WRAPPERS, Workspace};
use crate::{AnalyzeError, Entry, Level};

mod summary;

type D = usize;

/// Array methods whose callback receives the elements.
/// Methods that hand their callback parts of the receiver, not the call's result:
/// elements of an array, matches of a string.
const ELEMENT_CALLBACKS: [&str; 11] =
    ["replace", "replaceAll", "map", "forEach", "filter", "find", "findIndex", "some", "every", "flatMap", "findLast"];

/// Declared type, as far as Tier 1 can read it from written annotations.
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash)]
struct Ty {
    optional: bool,
    members: BTreeMap<String, Self>,
    /// A type the file names but does not declare: its module (`""` for a global) and
    /// name, for the catalog (Rule 1.15).
    named: Option<(String, String)>,
    /// The workspace class the written type names, for its methods (Rule 1.15).
    class: Option<(usize, String)>,
}

/// A type that picks what a call runs, by the members that lead to it: a sink's type, a
/// workspace class, or both (`Run::dispatching_types`).
type DispatchingType<'t> = (Vec<&'t str>, Option<&'t (String, String)>, Option<&'t (usize, String)>);

/// The queue a stage runs from, read from its file: a class's `name = X`, where X is a
/// string, a constant the file declares, or an enum member such as `QueueName.PetitionEnrichment`
/// (design: System view). Read as text; nothing runs.
fn stage_queue(ws: &Workspace<'_>, file: usize) -> Option<String> {
    let text = ws.files.at(file).text;
    let value = text.lines().find_map(|l| {
        let t = l.trim();
        let t = ["readonly ", "public ", "static ", "override "].iter().fold(t, |t, m| t.strip_prefix(m).unwrap_or(t));
        let rest = t.strip_prefix("name")?;
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix(':') {
            Some(r) => r.split_once('=')?.1,
            None => rest.strip_prefix('=')?,
        };
        Some(rest.trim().trim_end_matches(';').trim().to_owned())
    })?;
    resolve_const(ws, file, &value, 0).map(|v| kebab_name(&v))
}

fn resolve_const(ws: &Workspace<'_>, file: usize, expr: &str, depth: u8) -> Option<String> {
    let e = expr.split(" satisfies ").next().unwrap_or(expr).trim_end_matches(" as const").trim();
    if depth > 3 {
        return None;
    }
    for q in ['"', '\'', '`'] {
        if let Some(inner) = e.strip_prefix(q).and_then(|e| e.strip_suffix(q)) {
            return Some(inner.to_owned());
        }
    }
    let ident = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    if let Some((en, member)) = e.split_once('.')
        && ident(en)
        && ident(member)
    {
        // `QueueName.PetitionEnrichment`: the member's value in `enum QueueName { … }`.
        for f in &ws.files {
            let Some((_, body)) = f.text.split_once(&format!("enum {en} {{")) else {
                continue;
            };
            let body = body.split('}').next().unwrap_or(body);
            for l in body.lines() {
                if let Some((k, v)) = l.trim().trim_end_matches(',').split_once('=')
                    && k.trim() == member
                {
                    return resolve_const(ws, file, v.trim(), depth + 1);
                }
            }
        }
        return None;
    }
    if ident(e) {
        let text = ws.files.at(file).text;
        let decl = format!("const {e}");
        let line = text.lines().find(|l| {
            let t = l.trim_start().trim_start_matches("export ");
            t.strip_prefix(&decl).is_some_and(|r| r.trim_start().starts_with(['=', ':']))
        })?;
        let rhs = line.split_once('=')?.1.trim().trim_end_matches(';');
        return resolve_const(ws, file, rhs, depth + 1);
    }
    None
}

/// The queue a site keyed by a completion event names: `index.ts:petition-enrichment:completed`
/// is `petition-enrichment` (design: System view).
fn event_of_site(site: &str) -> Option<String> {
    let (_, key) = site.split_once(':')?;
    let (queue, event) = key.rsplit_once(':')?;
    matches!(event, "completed" | "failed").then(|| kebab_name(queue))
}

/// A queue's name from the path it was read by: an enum member's value (`QueueName.Digest`),
/// else the path's last name, in kebab case.
pub(crate) fn queue_name(ws: &Workspace<'_>, path: &str) -> String {
    if path.contains('.')
        && let Some(v) = resolve_const(ws, 0, path, 0)
    {
        return kebab_name(&v);
    }
    kebab_name(path.rsplit('.').next().unwrap_or(path))
}

/// `enrichmentHubspotDelivery` or `EnrichmentHubspotDelivery` as `enrichment-hubspot-delivery`,
/// without trailing `queue`s (`dmReplyStopQueue` is `dm-reply-stop`).
#[must_use]
pub fn kebab_name(s: &str) -> String {
    let s = s.trim_start_matches('#');
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower {
                out.push('-');
            }
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            out.push(c.to_ascii_lowercase());
        } else {
            prev_lower = false;
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    // Every trailing `queue`, so a name normalised twice is normalised once.
    let mut out = out.trim_matches('-');
    while let Some(s) = out.strip_suffix("-queue") {
        out = s;
    }
    out.to_owned()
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

/// A property key's name, for other stages.
pub(crate) fn key_text(k: &PropertyKey<'_>) -> Option<String> {
    key_name(k)
}

/// The key a call names what it registers by, in `text`, its file's source: its first argument
/// when that is a string, a name or a member (no spaces), or an object's `url` or `path`
/// (Rule 6.10). A site `file:KEY` names the function the call is handed.
pub(crate) fn call_key_in(text: &str, c: &CallExpression<'_>) -> Option<String> {
    let of = |e: &Expression<'_>| -> Option<String> {
        match e.without_parentheses() {
            Expression::StringLiteral(sl) => sl.value.as_str().map(str::to_owned),
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => text.get(m.span.start as usize..m.span.end as usize).map(str::to_owned),
            _ => None,
        }
    };
    let first = c.arguments.first()?.as_expression()?;
    if let Expression::ObjectExpression(o) = first.without_parentheses() {
        return o.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p) if matches!(key_name(&p.key).as_deref(), Some("url" | "path")) => of(&p.value),
            _ => None,
        });
    }
    of(first).filter(|k| !k.is_empty() && !k.contains(char::is_whitespace))
}

fn key_name(k: &PropertyKey<'_>) -> Option<String> {
    match k {
        PropertyKey::StaticIdentifier(i) => Some(i.name.to_string()),
        PropertyKey::StringLiteral(s) => s.value.as_str().map(str::to_owned),
        _ => None,
    }
}

fn is_event_prop(name: &str) -> bool {
    name.strip_prefix("on").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// Whether JSX prop `name` is an entry prop: a DOM event's (`onClick`) or one a catalog `jsx` entry point names.
pub(crate) fn is_entry_prop(catalog: &crate::catalog::Catalog, name: &str) -> bool {
    is_event_prop(name)
        || catalog.entry_point.iter().any(|p| matches!(p, EntryPoint::Jsx { props, .. } if crate::catalog::prop_matches(props, name)))
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin {
    /// File, byte offset, and the call path that reached it: one site in two call paths
    /// makes two data.
    Site(usize, u32, u64),
    Part(D, String),
    Entry(usize, String),
    Store(String),
    Event(String),
}

#[derive(Clone, Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent facts about one datum, not states of one machine")]
struct Datum {
    /// Name from the first binding along the flow (Rule 2.2, 2.3).
    name: Option<String>,
    /// Source text of a literal; names it when nothing binds it (Rule 2.4).
    literal: Option<String>,
    /// `Some((parent, is_element))` for projections (Rule 4.4).
    part_of: Option<(D, bool)>,
    /// Box that created it; `None` when an actor gave it or a store holds it.
    created_in: Option<String>,
    /// Use case in which it was created.
    case: usize,
    deps: BTreeSet<D>,
    optional: bool,
    /// Declared type, from the first annotation that describes it.
    ty: Ty,
    /// Each box's own name for it, first binding per box (Rule 2.8).
    locals: Vec<(String, String)>,
    /// The store box holding it, for store data and their parts (Rule 3).
    store: Option<String>,
    /// The constant value of a literal, for slicing (Rule 8.2).
    constant: Option<String>,
    /// The result of a call no tier could resolve: nothing created it (Rule 9.3).
    opaque: bool,
    /// `callee()`, the name of a call result that nothing binds (Rule 2.6).
    hint: Option<String>,
    /// A 2D context: calling its methods draws on its canvas (Rule 5.2).
    context: bool,
    /// A nested object literal passed in a call: one datum, named by its key, holding these (Rule 2.5).
    members: BTreeSet<D>,
    /// Where it was made, `file:line`, for telling same-name data apart (Rule 2.7).
    at: Option<String>,
    /// The expression that made it, without the call path: data made at one site by
    /// different callers share a label (Rule 2.12).
    site: Option<String>,
    /// The return statements that returned it, by box and where the statement starts: twins
    /// that a box returns from different statements are alternatives (Rule 2.12).
    returns: Vec<(String, u32)>,
    /// For a part: its key in the parent, `enrichmentHubspotDelivery` of `fastify.queues`.
    part_key: Option<String>,
    /// An output field made for the use case's actor: it takes the plain name (Rule 2.13).
    output: bool,
    /// For an object literal made into one datum: its keys and what each held (Rule 2.13).
    fields: Vec<(String, BTreeSet<D>)>,
    /// The name the code gives it, while a name from the app replaces it (Rule 2.11).
    #[expect(clippy::option_option, reason = "None: no name from the app; Some(None): one replaced a datum the code gave no name")]
    code_name: Option<Option<String>>,
    /// `n` when it shares its name with another datum in some box: written `name#n` (Rule 2.7).
    number: usize,
    /// The workspace class of an object made by `new C()`, for its methods (Rule 1.11).
    class: Option<(usize, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Bind {
    Var,
    Param,
    Key,
}

/// A store access path: store box, root field, properties below it.
type Chain = (String, String, Vec<String>);

#[derive(Clone)]
enum Val {
    Data(BTreeSet<D>),
    /// An object literal not yet stored anywhere: expands when passed as an argument (Rule 2.5).
    Group(Vec<(String, Self)>, usize, u32),
    /// A workspace function.
    Func(usize, String),
    /// A function expression, by index into `Run::closures`.
    Closure(usize),
    /// React state read through its variable (Rule 7.3).
    StoreRef(Chain),
    /// React state setter (Rule 7.3).
    Setter(Chain),
    /// A `new Promise` executor's `resolve`, by index into `Run::resolved`.
    Resolver(usize),
    /// A workspace module loaded by `import("./x")` (Rule 1.9).
    Module(usize),
    /// The functions a class field may hold, and whether it may hold others (Rule 1.11).
    OneOf(Vec<(usize, String)>, bool),
    Unknown,
}

impl Val {
    fn one(d: D) -> Self {
        Self::Data(BTreeSet::from([d]))
    }
    fn data(&self) -> BTreeSet<D> {
        match self {
            Self::Data(ds) => ds.clone(),
            Self::Group(items, ..) => items.iter().flat_map(|(_, v)| v.data()).collect(),
            _ => BTreeSet::new(),
        }
    }
}

/// How an earlier call's data stand for this one's when its walk is reused (Rule 5.1): the
/// arguments paired, and how the parts the walk reached dispatched once it was done.
struct Remap<'s> {
    pairs: &'s HashMap<D, D>,
    parts: &'s HashMap<D, summary::Dispatch>,
}

/// A function expression with the variables it closes over. It belongs to the box that
/// encloses it (spec: "Paths").
#[derive(Clone)]
struct Closure<'a> {
    def: FnDef<'a>,
    file: usize,
    box_id: String,
    env: HashMap<String, Val>,
    /// The run of its maker's box it was made in (`Frame::inv`).
    inv: u64,
}

/// Something callable, ready to enter.
struct Target<'a> {
    def: FnDef<'a>,
    file: usize,
    box_id: String,
    env: HashMap<String, Val>,
    /// A function expression: entered from its own box, it runs inline.
    closure: bool,
    /// For a closure, the run of its maker's box it was made in (`Frame::inv`).
    inv: u64,
}

/// A call being evaluated, for naming the handlers made in it (Rule 6.15).
#[derive(Clone)]
struct CallAt {
    /// The call's key, when a site may name it by one.
    key: Option<String>,
    /// The argument a call entry point names as its handler, when it names one.
    handler: Option<Span>,
    /// That handler is a local's value (`registerAfter("x", () => …, job)`), not a function written there: walked as
    /// an entry, a parameter may hold none, and the call's other arguments then run.
    by_value: bool,
    span: Span,
    file: usize,
}

#[derive(Clone)]
struct Handler {
    closure: usize,
    /// The DOM event prop, `onClick`; empty for a function handed to something outside,
    /// such as a route handler (Rule 6.10).
    prop: String,
    site: String,
    /// The site the entry named it by, when not `site`: `App.tsx:openFolder`.
    named: Option<String>,
}

struct Frame {
    file: usize,
    box_id: String,
    /// Which run of a box's own body this is (`Run::live`): a closure's frame keeps its maker's.
    inv: u64,
    /// Class of a method's box, for `this` (Rule 3.1).
    class: Option<String>,
    locals: HashMap<String, Val>,
    ret: Vec<Val>,
    /// Box-level data: given, got back, read (Rule 4.1, Rule 9 "In").
    inset: BTreeSet<D>,
    /// Data this box (or a callee it passed them to) updated, with what was written in.
    updated: BTreeMap<D, BTreeSet<D>>,
    /// Data this box (or a callee) delivered to an actor (Rule 6.3).
    delivered: BTreeSet<D>,
    /// The data reused walks below it made: made below its call (Rule 5.6).
    made_below: summary::Spans,
    /// Depth of branches and loops constants did not decide.
    uncertain: usize,
    /// A `return` or `throw` on a certain path ran: the rest of the body does not.
    done: bool,
    /// Source text of the undecided conditions around the code running now (Rule 8.6).
    conds: Vec<String>,
}

impl Frame {
    fn new(file: usize, box_id: String) -> Self {
        let fname = box_id.split_once('#').map_or("", |(_, n)| n);
        let class = fname.split_once('.').map(|(c, _)| c.to_owned());
        Self {
            file,
            box_id,
            inv: 0,
            class,
            locals: HashMap::new(),
            ret: Vec::new(),
            inset: BTreeSet::new(),
            updated: BTreeMap::new(),
            delivered: BTreeSet::new(),
            made_below: summary::Spans::default(),
            uncertain: 0,
            done: false,
            conds: Vec::new(),
        }
    }

    /// The function part of the box id: `List` in `List.tsx#List`.
    fn fn_name(&self) -> &str {
        self.box_id.split_once('#').map_or("", |(_, n)| n)
    }
}

#[derive(Clone, Debug)]
struct Exchange {
    asker: String,
    answerer: String,
    given: BTreeSet<D>,
    got: BTreeSet<D>,
    case: usize,
    /// The undecided conditions of the asker's own branches it ran in (Rule 8.6).
    when: Option<String>,
    /// For a store write: the store's datum.
    written: Option<D>,
    /// The call in the code, for a call to a box: the same call reached by several
    /// callers is one line (Rule 1.19).
    site: Option<(usize, u32)>,
    /// For an exchange with an actor: the catalog function it was, such as
    /// `PrismaClient.enrichmentReview.create` (design: System view).
    function: Option<String>,
    /// What the actor's side is called, when the code says: the queue a job is added to,
    /// `enrichment-hubspot-delivery` (design: System view).
    target: Option<String>,
    /// The call it was made in, while the run goes on; `rel:line` once it ends (design:
    /// Jumping to the code).
    at: Option<(usize, u32)>,
    line: Option<String>,
}

/// What makes two exchanges one line (Rule 1.19): asker, answerer, use case, condition, store
/// datum written, call, catalog function, target, the call it was made in, and the receiver
/// a sink named its queue by: a reuse names each receiver's queue again (Rule 6.14).
type LineKey<'x> = (
    &'x str,
    &'x str,
    usize,
    &'x Option<String>,
    Option<D>,
    Option<(usize, u32)>,
    &'x Option<String>,
    &'x Option<String>,
    Option<(usize, u32)>,
    Box<[D]>,
);

/// What a walk records on the run rather than in its frame, kept while a walk that may be
/// reused runs so a later call like it can be given the same, for its own data (Rule 5.1).
#[derive(Clone, PartialEq, Eq, Hash)]
enum Effect {
    /// The box and the local name, as [`Run::sym`] numbers them.
    Bind(D, Bind, u32, u32),
    Read(String, D),
    StoreWrite(String, D, BTreeSet<D>, bool),
    Deliver(String, BTreeSet<D>),
    SinkInputs(BTreeSet<D>),
    SinkResult(D),
    Called(BTreeSet<D>),
    Update(String, D, BTreeSet<D>),
    /// A store was written from a value read by this key (`field_paths`): a queue it holds
    /// is named by it (Rule 6.14).
    FieldPath(String, String),
    /// A line like the run's exchange `like` (its boxes, call and condition), carrying these,
    /// and the receiver a queue's name was read from, when it was (Rule 6.14).
    Line(usize, Box<[D]>, Box<[D]>, Option<D>, Box<[D]>),
    /// A declared type given to a datum: of a parameter it was bound to, or a field (Rule 1.15).
    Typed(D, Box<Ty>),
    /// What a reused walk made, made from these too (Rule 5.1).
    Inputs(D, Box<[D]>, Box<[D]>),
    /// A datum the box created, changed there, made from these too (Rule 4.3).
    Deps(D, Box<[D]>),
}

impl Effect {
    /// Whether any datum it names is one `f` holds for.
    fn any(&self, mut f: impl FnMut(D) -> bool) -> bool {
        match self {
            Self::Bind(d, ..) | Self::Read(_, d) | Self::SinkResult(d) | Self::Typed(d, _) => f(*d),
            Self::StoreWrite(_, d, ds, _) | Self::Update(_, d, ds) => f(*d) || ds.iter().any(|x| f(*x)),
            Self::Deliver(_, ds) | Self::SinkInputs(ds) | Self::Called(ds) => ds.iter().any(|x| f(*x)),
            Self::Line(_, given, got, written, receiver) => {
                given.iter().chain(got.iter()).chain(written).chain(receiver.iter()).any(|x| f(*x))
            }
            Self::Inputs(d, deps, members) => f(*d) || deps.iter().chain(members.iter()).any(|x| f(*x)),
            Self::Deps(d, deps) => f(*d) || deps.iter().any(|x| f(*x)),
            Self::FieldPath(..) => false,
        }
    }
}

/// The Tier 2 compiler a run may ask. A copy of a run asks none: copies are made only of
/// Tier 1 runs, for stage events that share one setup.
struct TsgoSlot<'w>(Option<&'w mut Tsgo>);

impl Clone for TsgoSlot<'_> {
    fn clone(&self) -> Self {
        TsgoSlot(None)
    }
}

/// A catalog entry applied at byte `start` of file `file`: named by its line once the walk is done
/// (`finish`), so a file with many covered calls is not read again for each.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct HitAt {
    file: usize,
    start: u32,
    kind: &'static str,
    module: String,
    function: String,
    box_id: String,
}

#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one walk: quiet, finding site handlers, a schedule's setup, a limit met"
)]
struct Run<'w, 'a> {
    ws: &'w Workspace<'a>,
    /// Absolute path of the workspace root, for Tier 2 queries.
    root: &'w Path,
    tsgo: TsgoSlot<'w>,
    /// Data used as callees: functions, not data (Rule 1.2).
    called: BTreeSet<D>,
    /// `(box, kind and detail)`.
    gaps: BTreeSet<(String, String)>,
    /// The gap of each call the walk could not follow, by the opaque datum it returned: a
    /// schedule keeps those whose result its add is given (Rule 6.18).
    gap_data: BTreeMap<D, (String, String)>,
    /// Calls out of the workspace no catalog entry covers, by site and exact key (design: Teaching Flowmap).
    unknown: BTreeMap<(String, crate::unknown::Key), crate::unknown::UnknownCall>,
    /// Each call key (`file:KEY`) and the function the walk would find by it: the first one a
    /// call with that key is handed, as the site walk does (Rule 6.16). `None`: one made
    /// elsewhere, or named, so no start is offered by the key.
    start_keys: HashMap<String, Option<(usize, u32)>>,
    /// Where each function a line site can find starts (file and offset), and in what order the
    /// walk first made it: a line site finds the first one made on its line (Rule 6.16). Not
    /// another argument of a call entry point than its handler (Rule 6.15).
    made: BTreeMap<(usize, u32), usize>,
    /// The catalog entries applied, and where (design: Teaching Flowmap).
    hits: BTreeSet<HitAt>,
    data: Arena<Datum>,
    intern: HashMap<Origin, D>,
    closures: Arena<Closure<'a>>,
    exchanges: Vec<Exchange>,
    stack: Vec<String>,
    inline_depth: usize,
    /// The deepest the walk has checked the limits at: boxes running, functions inlined
    /// (`None`: none yet). A walk that may be reused starts them where its call is.
    deepest: usize,
    deepest_inline: Option<usize>,
    /// Store data a constructor wrote to its own class's fields, and those written elsewhere.
    inits: BTreeSet<(String, D)>,
    later: BTreeSet<(String, D)>,
    /// The next `enter` writes no exchange: a getter run for the function it returns.
    quiet: bool,
    case: usize,
    actors: Vec<String>,
    handlers: Vec<Handler>,
    handler_sites: HashSet<String>,
    /// `file:line` of the one handler an entry with a `site` runs.
    site: Option<String>,
    /// Sites of several use cases with one setup, whose handlers the setup collects.
    wanted: HashSet<String>,
    literal_types: HashMap<(usize, u32), Option<String>>,
    /// Call sites on the way to the current frame: part of each datum's identity.
    sites: Vec<(usize, u32)>,
    /// The call site the next `invoke` enters from.
    call_at: Option<(usize, u32)>,
    /// The entry names a function by its line, not a DOM event: any function made there.
    site_handler: bool,
    /// The box of the event or site handler running: a function made in it now runs only inside
    /// that handler, and an entry holds one site, so it offers no start (Rule 6.16).
    deferred: Option<String>,
    /// Functions made while their box ran as a handler (`deferred`), or while the run of their
    /// box's own body they were made in had ended (`live`), by index into `closures`: they offer no start.
    deferred_closures: HashSet<usize>,
    /// The runs of boxes' own bodies going on now (the entry's, and functions entered that are not
    /// closures), each by its own number (`Frame::inv`). A closure that runs after the run that made
    /// it returned is not live, even while a later run of its maker is, and a function made in it is
    /// never made when the maker is walked as an entry (Rule 6.16).
    live: HashSet<u64>,
    /// The number the last run of a box's own body took (`live`).
    last_inv: u64,
    /// While a closure an earlier run made is called in a later one, the runs that did not make it
    /// (after the first, up to the second): walked as an entry, such a run was handed it and does not
    /// know it, so a function made in one of them during the call offers no start (Rule 6.16).
    supplied: Vec<(u64, u64)>,
    /// Boxes, other than the entry, where constants pruned a branch (`prune`) or a `switch`'s
    /// cases, and the boxes that called them there: walked as an entry they may run another branch,
    /// so a key there may find another function (Rule 6.16).
    decided: HashSet<String>,
    /// Boxes above a box a recursion cut-off reached again (Rule 1.12): walked as an entry, the
    /// cut falls elsewhere in the cycle and the boxes run in another order, so a key there may find
    /// another function (Rule 6.16).
    cycled: HashSet<String>,
    /// Boxes above the entry when a call met the depth or inline cut-off (`MAX_DEPTH`, `MAX_INLINE`):
    /// walked as an entry, a deeper call runs and may hand a function with a key there first (Rule 6.16).
    depth_cut: HashSet<String>,
    /// Per file, the names of the functions its DOM event and entry-point props hand
    /// (`onClick={save}`), read from the whole file once it is needed (`jsx_handler_named`).
    jsx_handlers: HashMap<usize, HashSet<String>>,
    /// Per file, where its DOM event and entry-point props start whose handler a line site finds by the line
    /// without its being made there (`onClick={save as Handler}`), read with `jsx_handlers`.
    jsx_lines: HashMap<usize, Vec<u32>>,
    /// Per file, where every function and arrow in its text starts, sorted, read once it is
    /// needed (`line_has_other_fn`).
    fn_starts: HashMap<usize, Vec<u32>>,
    /// How many times `decided` was extended: a walk that moved it decided its callers, and a
    /// reuse of it decides the callers it has then (`Summary::decides`).
    decisions: usize,
    /// Where the functions those decisions skipped start (file, start), once each however often
    /// the walk passes: walked as an entry, one may be the first on a line that the function this
    /// walk made there shares (Rule 6.16).
    pruned: BTreeSet<(usize, u32)>,
    /// The use case's actor, as the entry names it.
    entry_actor: String,
    /// The DOM event an entry with a site names (`Blur`): only a prop for that event is its
    /// handler, when one element hands one function to several (Rule 6.15).
    entry_event: Option<String>,
    /// The names arguments were read by, per call site: `fastify.queues.enrichmentHubspotDelivery`
    /// is `enrichmentHubspotDelivery` (design: System view).
    arg_paths: HashMap<(usize, u32), Vec<Option<String>>>,
    /// The names an object argument's properties were read by, by call and argument.
    arg_field_paths: HashMap<(usize, u32, usize), Vec<(String, String)>>,
    /// The name a parameter's value was read by, by box and parameter.
    param_paths: HashMap<(String, String), String>,
    /// The name a field's value was read by, by store.
    field_paths: HashMap<String, String>,
    /// The name the value an assignment writes was read by, while it is written.
    write_path: Option<String>,
    /// The target a sink call's argument names, while the call is made (Rule 6.14).
    #[expect(clippy::option_option, reason = "None: no sink call is being made; Some(None): one is, naming no target")]
    sink_target: Option<Option<String>>,
    /// The functions an object literal held when it became a datum (Rule 1.21).
    fn_fields: BTreeMap<D, Vec<(String, Val)>>,
    /// The call being made, for the exchanges made in it.
    cur: Option<(usize, u32)>,
    /// Where the expression a `return` gives starts, while it is evaluated (Rule 2.14).
    return_at: Option<u32>,
    /// The calls being evaluated, innermost last, for naming handlers (Rule 6.15).
    call_keys: Vec<CallAt>,
    /// Parameter types the catalog gives a function handed to a framework (Rule 6.12).
    param_types: HashMap<usize, (String, Vec<String>)>,
    /// Results of sink calls, which the use case's actor does not get back.
    sink_results: BTreeSet<D>,
    /// Values passed to each `new Promise` executor's `resolve`.
    resolved: Arena<BTreeSet<D>>,
    /// Sink arguments other than the payload: they shape a delivery (Rule 8.4).
    sink_inputs: BTreeSet<D>,
    /// For an entry with a site: the props its render was given.
    setup_given: Option<(String, BTreeSet<D>)>,
    /// What the actor gave the setup's entry (its parameters), apart from the store reads
    /// `setup_given` also holds: a schedule's Scheduler gives only these (Rule 6.18).
    setup_params: BTreeSet<D>,
    /// The entry box's store reads the setup dropped into `setup_given`, and its reads, for a
    /// schedule to read again as its own.
    setup_store_reads: Vec<Exchange>,
    setup_reads: Option<BTreeSet<D>>,
    /// The setup's requests to actors it dropped, with the actor lines it declared: a schedule
    /// keeps those whose answers its add is given (Rule 6.18).
    setup_asked: (Vec<Exchange>, Vec<String>),
    /// The setup's store writes it dropped, with what each store datum was written from: a
    /// schedule keeps those that feed its add (Rule 6.18).
    setup_writes: (Vec<Exchange>, StoreUpdates),
    /// The setup's gaps of calls it could not follow, by the datum each returned (`gap_data`).
    setup_gaps: BTreeMap<D, (String, String)>,
    /// Whether the use case is a schedule the setup made (Rule 6.18).
    scheduled: bool,
    /// Data made at a source site, for their `at` (Rule 2.7).
    sites_of: Vec<(D, usize, u32)>,
    reads: BTreeMap<String, BTreeSet<D>>,
    updates: BTreeMap<(String, D), BTreeSet<D>>,
    store_updates: BTreeMap<(String, D), BTreeSet<D>>,
    delivers: BTreeMap<String, BTreeSet<D>>,
    /// What a value a workspace seam made was made from by name: the queue client
    /// `createQueue(QueueName.Digest)` returns is the digest queue's (Rule 6.18).
    made_by: HashMap<D, String>,
    /// The schedules the setup made that a wanted site names: kept when the setup's own
    /// effects are dropped, as the use case itself (Rule 6.18).
    schedules: Vec<Scheduled>,
    /// How many repeating adds the walk has met, wanted or not: a walk that met one is not
    /// reused, since a later call's add may name a wanted site this one did not (Rule 6.18).
    repeating_adds: usize,
    /// What walks of boxes gave their callers, for later calls like them (Rule 5.1).
    summaries: HashMap<summary::Digest, std::sync::Arc<summary::Summary>>,
    /// For exchanges with a queue named by its receiver, that receiver (Rule 6.14): a reuse
    /// names the queue again from its own.
    receivers: HashMap<usize, Box<[D]>>,
    /// Recursion cut-offs met by the walks running now: where the box was on the stack, and the box.
    cuts: Vec<(usize, String)>,
    /// A walk running now met the depth or inline limit: what it gives depends on where it ran.
    limited: bool,
    /// How each datum given to a call was made, worked out the first time it was given.
    idents: summary::Memo,
    /// Effects recorded while a walk that may be reused runs (`recording` of them), in order,
    /// by their numbers in `effects`.
    journal: Vec<u32>,
    /// The effects journals and summaries name, each kept once.
    effects: summary::Table<Effect>,
    recording: usize,
    /// Where the data of each walk being recorded start, innermost last.
    recording_born: Vec<D>,
    /// The boxes walks entered while one is recorded, by [`summary::box_hash`], in order.
    entered: Vec<u64>,
    /// The stores walks read while one is recorded, each with how it dispatched then, in order.
    read_stores: Vec<(D, u64)>,
    /// The parts of data reached while a walk that may be reused runs, each as it was found,
    /// in order.
    read_parts: Vec<(D, summary::Found)>,
    /// The stores sinks named a queue by while a walk that may be reused runs, each with the
    /// queue it named: see [`summary::Summary::queues`].
    read_queues: Vec<(D, Option<String>)>,
    /// Above zero while a call that may be summarized binds its parameters: the parts it
    /// reaches are noted in `read_parts` before its walk records.
    binding: usize,
    /// The box ids and local names journalled binds use, numbered (`sym`).
    syms: Arena<String>,
    sym_of: HashMap<String, u32>,
}

/// A repeatable job a setup adds: its site `file:<queue>:schedule`, the exchange that gives the
/// job to the queue, the box that adds it and what it delivers, and the line naming the actor.
#[derive(Clone, Debug)]
struct Scheduled {
    site: String,
    exchange: Exchange,
    box_id: String,
    delivered: BTreeSet<D>,
    actor: String,
}

/// The name an event prop's handler goes by: `openFolder` in `onClick={openFolder}` or
/// `onClick={this.openFolder}`; inline functions have none.
/// The object and member name of `a.b` or `a.#b`.
fn member_of<'x, 'a>(e: &'x Expression<'a>) -> Option<(&'x Expression<'a>, String)> {
    match e.without_parentheses() {
        Expression::StaticMemberExpression(m) => Some((&m.object, m.property.name.to_string())),
        Expression::PrivateFieldExpression(m) => Some((&m.object, format!("#{}", m.field.name))),
        _ => None,
    }
}

pub(crate) fn handler_name<'x>(a: &'x JSXAttribute<'x>) -> Option<&'x str> {
    let Some(JSXAttributeValue::ExpressionContainer(x)) = &a.value else {
        return None;
    };
    match x.expression.as_expression()?.without_parentheses() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(m) => Some(m.property.name.as_str()),
        _ => None,
    }
}

/// The name a value, or a member of one, is read from, in the shapes `peek_fn` reads (`job`, `jobs.run`).
fn member_root<'x>(e: &'x Expression<'x>) -> Option<&'x str> {
    match e.without_parentheses() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(m) => match &m.object {
            Expression::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `b`, `a` remapped, holds the same data and functions: remapping makes a function
/// again only when what it closes over moved.
fn same_val(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Data(x), Val::Data(y)) => x == y,
        (Val::Group(x, ..), Val::Group(y, ..)) => x.len() == y.len() && x.iter().zip(y).all(|((_, v), (_, w))| same_val(v, w)),
        (Val::Closure(x), Val::Closure(y)) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// The first of `listed` that is written in a call (`suggest::handler_arg`) and gave a function
/// when the call ran: the argument an entry point registers (Rule 6.15).
fn first_handed_fn(listed: &[usize], written: &[Argument<'_>], vals: &[Val]) -> Option<usize> {
    listed
        .iter()
        .copied()
        .find(|&i| crate::suggest::handler_arg(written, i).is_some() && matches!(vals.get(i), Some(Val::Func(..) | Val::Closure(_))))
}

/// A branch constants may skip (`if`, `switch` case, conditional), and where the functions the
/// walk could make in it start (Rule 6.16).
trait Branch {
    fn visit(&self, v: &mut FnStarts);
    fn fn_starts(&self) -> Vec<u32> {
        let mut v = FnStarts(Vec::new());
        self.visit(&mut v);
        v.0
    }
}

impl Branch for Statement<'_> {
    fn visit(&self, v: &mut FnStarts) {
        v.visit_statement(self);
    }
}

impl Branch for Expression<'_> {
    fn visit(&self, v: &mut FnStarts) {
        v.visit_expression(self);
    }
}

impl Branch for SwitchCase<'_> {
    fn visit(&self, v: &mut FnStarts) {
        v.visit_switch_case(self);
    }
}

/// Where the functions and arrows inside a visited node start, nested ones too.
struct FnStarts(Vec<u32>);

impl<'a> Visit<'a> for FnStarts {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(f) => self.0.push(f.span.start),
            AstKind::ArrowFunctionExpression(a) => self.0.push(a.span.start),
            _ => {}
        }
    }
}

/// A file's props and the handler names they hand (`onClick={save}`), and the props whose handler a line site
/// finds by its line, not a name, without its being made there (`onClick={save as Handler}`), with where each starts.
#[derive(Default)]
struct JsxHandlers {
    named: Vec<(String, String)>,
    by_line: Vec<(String, u32)>,
}

impl<'a> Visit<'a> for JsxHandlers {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        let AstKind::JSXAttribute(a) = kind else { return };
        let JSXAttributeName::Identifier(n) = &a.name else { return };
        if let Some(h) = handler_name(a) {
            self.named.push((n.name.to_string(), h.to_owned()));
        } else if let Some(JSXAttributeValue::ExpressionContainer(x)) = &a.value
            && let Some(e) = x.expression.as_expression()
            && !matches!(e.get_inner_expression(), Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
        {
            self.by_line.push((n.name.to_string(), a.span.start));
        }
    }
}

/// After an undecided branch: a local holds what either side left in it.
fn join_locals(into: &mut HashMap<String, Val>, other: HashMap<String, Val>) {
    for (k, v) in other {
        match into.get_mut(&k) {
            None => {
                into.insert(k, v);
            }
            Some(cur) => {
                let (a, b) = (cur.data(), v.data());
                if a != b && (matches!(cur, Val::Data(_) | Val::Group(..)) || matches!(v, Val::Data(_))) {
                    *cur = Val::Data(a.union(&b).copied().collect());
                }
            }
        }
    }
}

/// The class whose `this.props` a store chain reads, if it does.
fn props_of(chain: &Chain) -> Option<String> {
    let (store, root, _) = chain;
    let member = store.strip_prefix("store:")?.rsplit_once('#')?.1;
    let (class, field) = member.rsplit_once('.')?;
    (root == "props" && field == "props").then(|| class.to_owned())
}

const MAX_DEPTH: usize = 64;
const MAX_INLINE: usize = 32;
const MAX_HANDLERS: usize = 256;

/// # Errors
///
/// `AnalyzeError::EntryNotFound` when the workspace defines no entry function, and
/// `AnalyzeError::SiteNotFound` when the entry's `site` names no handler.
pub fn run<'w>(ws: &'w Workspace<'_>, entry: &Entry, root: &'w Path, tsgo: Option<&'w mut Tsgo>) -> Result<Model, AnalyzeError> {
    // An entry with a site and no event runs the same setup however many use cases share it,
    // so a use case reads the same alone and in the system view.
    if entry.site.is_some() && entry.event.is_none() {
        let base = Entry { site: None, ..entry.clone() };
        let wanted = entry.site.iter().cloned().collect();
        let (r, file) = setup(ws, &base, root, tsgo, wanted)?;
        return finish(r, entry, file);
    }
    let (r, file) = setup(ws, entry, root, tsgo, HashSet::new())?;
    finish(r, entry, file)
}

/// Several use cases with one entry and actor, each a site of a function it hands out (stage events, routes).
///
/// The setup runs once, collecting every site's handler, and each use case runs its own handler on a copy
/// of it (Rule 6.10). Tier 1 only.
#[must_use]
pub fn run_sites<'w>(ws: &'w Workspace<'_>, entries: &[Entry], root: &'w Path) -> Vec<Result<Model, AnalyzeError>> {
    let mut out = Vec::with_capacity(entries.len());
    run_sites_each(ws, entries, root, &mut |_, m| {
        out.push(m);
        std::ops::ControlFlow::Continue(())
    });
    out
}

/// As `run_sites`, each site's result handed to `each` (with its index in `entries`) as soon as it
/// is run, in order. When `each` breaks, the sites after it are not run.
pub fn run_sites_each<'w>(
    ws: &'w Workspace<'_>,
    entries: &[Entry],
    root: &'w Path,
    each: &mut dyn FnMut(usize, Result<Model, AnalyzeError>) -> std::ops::ControlFlow<()>,
) {
    let Some(first) = entries.first() else {
        return;
    };
    let wanted: HashSet<String> = entries.iter().filter_map(|e| e.site.clone()).collect();
    let base = Entry { site: None, ..first.clone() };
    let shared = setup(ws, &base, root, None, wanted);
    for (i, e) in entries.iter().enumerate() {
        let m = match &shared {
            Ok((r, file)) => finish(r.clone(), e, *file),
            // The error is each use case's own: run them one by one for it.
            Err(_) => run(ws, e, root, None),
        };
        if each(i, m).is_break() {
            return;
        }
    }
}

/// Runs the entry's own body: the use case itself, or for an entry with a site, the setup
/// that hands its handler out.
#[expect(clippy::too_many_lines, reason = "a use case's setup steps, in the order they run")]
fn setup<'w, 'a>(
    ws: &'w Workspace<'a>,
    entry: &Entry,
    root: &'w Path,
    tsgo: Option<&'w mut Tsgo>,
    wanted: HashSet<String>,
) -> Result<(Run<'w, 'a>, usize), AnalyzeError> {
    let (file, def) = ws.find(&entry.entry).ok_or_else(|| AnalyzeError::EntryNotFound(entry.entry.clone()))?;
    let shared = !wanted.is_empty();
    let mut r = Run {
        ws,
        root,
        tsgo: TsgoSlot(tsgo),
        wanted,
        called: BTreeSet::new(),
        gaps: BTreeSet::new(),
        gap_data: BTreeMap::new(),
        unknown: BTreeMap::new(),
        start_keys: HashMap::new(),
        made: BTreeMap::new(),
        hits: BTreeSet::new(),
        data: Arena::new(),
        intern: HashMap::new(),
        closures: Arena::new(),
        exchanges: Vec::new(),
        stack: vec![entry.entry.clone()],
        inline_depth: 0,
        deepest: 0,
        deepest_inline: None,
        inits: BTreeSet::new(),
        later: BTreeSet::new(),
        quiet: false,
        case: 0,
        actors: vec![format!("actor {} : entry {}", entry.actor, entry.entry)],
        handlers: Vec::new(),
        handler_sites: HashSet::new(),
        site: None,
        literal_types: HashMap::new(),
        sites: Vec::new(),
        call_at: None,
        site_handler: entry.event.is_none() && (entry.site.is_some() || shared),
        deferred: None,
        deferred_closures: HashSet::new(),
        live: HashSet::new(),
        last_inv: 0,
        supplied: Vec::new(),
        decided: HashSet::new(),
        cycled: HashSet::new(),
        depth_cut: HashSet::new(),
        jsx_handlers: HashMap::new(),
        jsx_lines: HashMap::new(),
        fn_starts: HashMap::new(),
        decisions: 0,
        pruned: BTreeSet::new(),
        entry_actor: entry.actor.clone(),
        entry_event: entry.event.clone().filter(|_| entry.site.is_some()),
        call_keys: Vec::new(),
        return_at: None,
        arg_paths: HashMap::new(),
        arg_field_paths: HashMap::new(),
        param_paths: HashMap::new(),
        field_paths: HashMap::new(),
        write_path: None,
        sink_target: None,
        fn_fields: BTreeMap::new(),
        cur: None,
        param_types: HashMap::new(),
        sink_results: BTreeSet::new(),
        resolved: Arena::new(),
        sink_inputs: BTreeSet::new(),
        setup_given: None,
        setup_params: BTreeSet::new(),
        setup_store_reads: Vec::new(),
        setup_asked: (Vec::new(), Vec::new()),
        setup_writes: (Vec::new(), BTreeMap::new()),
        setup_gaps: BTreeMap::new(),
        setup_reads: None,
        scheduled: false,
        sites_of: Vec::new(),
        reads: BTreeMap::new(),
        updates: BTreeMap::new(),
        store_updates: BTreeMap::new(),
        delivers: BTreeMap::new(),
        made_by: HashMap::new(),
        schedules: Vec::new(),
        repeating_adds: 0,
        summaries: HashMap::new(),
        receivers: HashMap::new(),
        cuts: Vec::new(),
        limited: false,
        idents: summary::Memo::new(),
        journal: Vec::new(),
        effects: summary::Table::new(),
        recording: 0,
        recording_born: Vec::new(),
        entered: Vec::new(),
        read_stores: Vec::new(),
        read_parts: Vec::new(),
        read_queues: Vec::new(),
        binding: 0,
        syms: Arena::new(),
        sym_of: HashMap::new(),
    };
    let mut frame = Frame::new(file, entry.entry.clone());
    let mut given = BTreeSet::new();
    r.site.clone_from(&entry.site);
    if let Some(event) = entry.event.as_ref().filter(|_| entry.site.is_none()) {
        // An event actor gives the event (Rule 6.1).
        let d = r.event_datum(&entry.entry, event);
        given.insert(d);
        if let Some(p) = def.params().items.first() {
            r.bind_pattern(&mut frame, &p.pattern, Val::one(d), &Ty::default(), Bind::Param);
        }
    } else {
        // The actor gives the entry's parameters (Rule 1.8); a destructured props object
        // gives its properties.
        for (i, p) in def.params().items.iter().enumerate() {
            let ty = r.ann_ty_in(file, p.type_annotation.as_deref());
            if let BindingPattern::ObjectPattern(obj) = &p.pattern {
                for prop in &obj.properties {
                    let Some(k) = key_name(&prop.key) else {
                        continue;
                    };
                    let mty = ty.members.get(&k).cloned().unwrap_or_default();
                    let d = r.datum(Origin::Entry(i, k.clone()));
                    r.data.at_mut(d).optional = mty.optional;
                    r.data.at_mut(d).ty = mty.clone();
                    given.insert(d);
                    r.bind_pattern(&mut frame, &prop.value, Val::one(d), &mty, Bind::Param);
                }
                continue;
            }
            let d = r.datum(Origin::Entry(i, String::new()));
            r.data.at_mut(d).optional = p.optional || ty.optional;
            given.insert(d);
            r.bind_pattern(&mut frame, &p.pattern, Val::one(d), &ty, Bind::Param);
        }
        // `(request, ...rest)`: the rest parameter is one datum.
        if let Some(rest) = &def.params().rest {
            let d = r.datum(Origin::Entry(def.params().items.len(), String::new()));
            given.insert(d);
            r.bind_pattern(&mut frame, &rest.rest.argument, Val::one(d), &Ty::default(), Bind::Param);
        }
    }
    frame.inset.extend(&given);
    // Live only while its own body runs: the handlers `finish` runs come after (Rule 6.16).
    r.walk_body(&mut frame, def, false);
    // A site the render never reaches (the code moved, or the name is wrong) is an error,
    // not an empty diagram.
    if let Some(site) = r.site.as_ref().filter(|_| r.handlers.is_empty()) {
        return Err(AnalyzeError::SiteNotFound(site.clone()));
    }
    let mut got: BTreeSet<D> = if entry.event.is_some() && entry.site.is_none() {
        BTreeSet::new()
    } else {
        // An object literal returned to the actor has no name to take (Rule 2.3): the
        // actor gets what it holds, `{ uid }` gives uid.
        r.returned(&frame, &entry.entry.clone())
    };
    for (d, from) in std::mem::take(&mut frame.updated) {
        r.updates.entry((entry.entry.clone(), d)).or_default().extend(from);
        if given.contains(&d) {
            got.insert(d);
        }
    }
    got.extend(&frame.delivered);
    if r.site.is_some() || shared {
        // The render only sets up the handler at the entry's site; it is not a use case
        // (Rule 6.2). What the entry's box read from stores while rendering reaches the
        // handler as the render saw it, like its props, so it is given to the box rather
        // than read again. Other render calls stay: slicing keeps those the handler uses.
        let declared = std::mem::take(&mut r.actors);
        // What the setup itself sends out (a server's other handlers, run as functions
        // handed to unseen callees) is not this use case: only what it computes stays, for
        // the handler to use. Its requests to actors and its store writes are kept aside, for a schedule.
        let (writes, kept): (Vec<Exchange>, Vec<Exchange>) =
            std::mem::take(&mut r.exchanges).into_iter().partition(|x| x.answerer.starts_with("store:") && !x.given.is_empty());
        let (asked, kept): (Vec<Exchange>, Vec<Exchange>) = kept.into_iter().partition(|x| x.answerer.starts_with("actor:"));
        r.exchanges = kept;
        r.setup_asked = (asked.into_iter().filter(|x| !x.got.is_empty()).collect(), declared);
        r.setup_writes = (writes, std::mem::take(&mut r.store_updates));
        r.sink_inputs.clear();
        r.delivers.clear();
        r.gaps.clear();
        r.setup_gaps = std::mem::take(&mut r.gap_data);
        let entry_box = entry.entry.clone();
        r.setup_params.clone_from(&given);
        let mut store_reads = Vec::new();
        r.exchanges.retain(|x| {
            let read = x.asker == entry_box && x.answerer.starts_with("store:") && x.given.is_empty();
            if read {
                given.extend(&x.got);
                store_reads.push(x.clone());
            }
            !read
        });
        r.setup_store_reads = store_reads;
        r.setup_reads = r.reads.remove(&entry_box);
        r.setup_given = Some((entry.entry.clone(), given));
        // The setup's walks are not the handlers' (each runs as its own use case, Rule 6.2),
        // and what they recorded was just dropped: no call reuses them.
        r.summaries.clear();
        r.effects = summary::Table::new();
        r.receivers.clear();
    } else {
        r.exchanges.push(Exchange {
            asker: format!("actor:{}", entry.actor),
            answerer: entry.entry.clone(),
            given,
            got,
            case: 0,
            when: None,
            written: None,
            site: None,
            function: None,
            target: None,
            at: None,
            line: None,
        });
    }
    Ok((r, file))
}

/// What each store datum was written from, by store and datum (`Run::store_updates`).
type StoreUpdates = BTreeMap<(String, D), BTreeSet<D>>;

/// A schedule is the setup's own add, kept: the Scheduler starts it (Rule 6.18). Whether
/// the setup made one for `site`.
fn keep_schedules(r: &mut Run<'_, '_>, entry: &Entry, site: &str) -> bool {
    let scheduled: Vec<Scheduled> = r.schedules.iter().filter(|s| s.site == site).cloned().collect();
    if scheduled.is_empty() {
        return false;
    }
    // The setup is the use case, and the Scheduler gives it what an actor gives a function it
    // starts: its parameters. What its entry read from stores it reads again, as its own. The
    // setup stays one (`setup_given`), so slicing keeps of it only what the add uses.
    let given = std::mem::take(&mut r.setup_params);
    let reads = std::mem::take(&mut r.setup_store_reads);
    r.exchanges.extend(reads);
    if let Some(reads) = r.setup_reads.take() {
        r.reads.entry(entry.entry.clone()).or_default().extend(reads);
    }
    r.scheduled = true;
    r.actors = vec![format!("actor {} : schedule {site}", entry.actor)];
    // A request the setup made to an actor, or a store write, is the schedule's when what it
    // gives back or writes is part of what an add is given (`const settings = await fetch(…)`,
    // `payload = input`), through updates too (`job.settings = settings`), as lineage follows
    // them; the setup's other requests and writes stay out.
    let (writes, store_updates) = std::mem::take(&mut r.setup_writes);
    let mut made_from: BTreeMap<D, Vec<D>> = BTreeMap::new();
    for ((_, d), from) in r.updates.iter().chain(&store_updates) {
        made_from.entry(*d).or_default().extend(from);
    }
    let mut feeds = BTreeSet::new();
    let mut todo: Vec<D> = scheduled.iter().flat_map(|s| s.exchange.given.iter().copied()).collect();
    while let Some(d) = todo.pop() {
        if feeds.insert(d) {
            let datum = r.data.at(d);
            todo.extend(&datum.deps);
            // A nested literal's group holds its data as members (`{ data: { settings } }`).
            todo.extend(&datum.members);
            todo.extend(datum.part_of.map(|(p, _)| p));
            todo.extend(made_from.get(&d).into_iter().flatten());
        }
    }
    r.store_updates.extend(store_updates.into_iter().filter(|((_, d), _)| feeds.contains(d)));
    let gaps = std::mem::take(&mut r.setup_gaps);
    r.gaps.extend(gaps.into_iter().filter(|(d, _)| feeds.contains(d)).map(|(_, g)| g));
    r.exchanges.extend(writes.into_iter().filter(|x| x.written.is_some_and(|d| feeds.contains(&d))));
    let (asked, declared) = std::mem::take(&mut r.setup_asked);
    for x in asked.into_iter().filter(|x| x.got.iter().any(|d| feeds.contains(d))) {
        let actor = x.answerer.strip_prefix("actor:").unwrap_or(&x.answerer);
        if let Some(line) = x.function.as_ref().map(|f| format!("actor {actor} : answers {f}"))
            && declared.contains(&line)
            && !r.actors.contains(&line)
        {
            r.actors.push(line);
        }
        r.exchanges.push(x);
    }
    r.exchanges.push(Exchange {
        asker: format!("actor:{}", entry.actor),
        answerer: entry.entry.clone(),
        given,
        got: BTreeSet::new(),
        case: 0,
        when: None,
        written: None,
        site: None,
        function: None,
        target: None,
        at: None,
        line: None,
    });
    for s in scheduled {
        if !r.actors.contains(&s.actor) {
            r.actors.push(s.actor);
        }
        r.exchanges.push(s.exchange);
        if !s.delivered.is_empty() {
            r.delivers.entry(s.box_id).or_default().extend(s.delivered);
        }
    }
    true
}

/// Runs the handlers the setup collected, for `entry`'s site when it has one, and closes
/// the run into its model.
fn finish(mut r: Run<'_, '_>, entry: &Entry, file: usize) -> Result<Model, AnalyzeError> {
    let ws = r.ws;
    if !r.wanted.is_empty() {
        let site = entry.site.clone().unwrap_or_default();
        r.handlers.retain(|h| h.named.as_ref().unwrap_or(&h.site) == &site);
        if !keep_schedules(&mut r, entry, &site) && r.handlers.is_empty() {
            return Err(AnalyzeError::SiteNotFound(site));
        }
        r.wanted.clear();
        r.site.clone_from(&entry.site);
    }
    // Running a handler can add more (functions handed to unseen callees, Rule 1.17).
    let mut i = 0;
    while i < MAX_HANDLERS
        && let Some(h) = r.handlers.get(i).cloned()
    {
        i += 1;
        r.run_handler(&h);
    }
    // Where each file's lines start, found once: a big file has thousands of places to name.
    let mut newlines: HashMap<usize, Vec<usize>> = HashMap::new();
    // `rel:line` of byte `start`, counted as `Run::line_of` does (an offset past the end is on the last line).
    let mut line = |file: usize, start: u32| {
        let f = ws.files.at(file);
        let nl = newlines.entry(file).or_insert_with(|| f.text.match_indices('\n').map(|(i, _)| i).collect());
        format!("{}:{}", f.rel, nl.partition_point(|i| *i < start as usize) + 1)
    };
    let hits: BTreeSet<crate::catalog::Hit> = std::mem::take(&mut r.hits)
        .into_iter()
        .map(|h| crate::catalog::Hit {
            site: line(h.file, h.start),
            kind: h.kind.to_owned(),
            module: h.module,
            function: h.function,
            box_id: h.box_id,
        })
        .collect();
    let mut line_at = |file: usize, start: u32| {
        // Some sites are synthetic (past the end of the text): they have no line.
        ws.files.at(file).text.get(..start as usize)?;
        Some(line(file, start))
    };
    for (d, file, start) in std::mem::take(&mut r.sites_of) {
        if let Some(at) = line_at(file, start) {
            r.data.at_mut(d).at = Some(at);
        }
    }
    for x in &mut r.exchanges {
        x.line = x.site.or(x.at).and_then(|(f, s)| line_at(f, s));
    }
    // Where each box of the code is written, to open it at (design: Jumping to the code).
    let mut code = BTreeMap::new();
    let boxes = r
        .exchanges
        .iter()
        .flat_map(|x| [&x.asker, &x.answerer])
        .chain(r.reads.keys())
        .chain(r.delivers.keys())
        .chain(r.updates.keys().map(|(b, _)| b))
        .chain(r.store_updates.keys().map(|(b, _)| b));
    for b in boxes {
        if code.contains_key(b) || b.starts_with("actor:") {
            continue;
        }
        let at = if let Some((f, def)) = ws.find(b) {
            line_at(f, def.span_start())
        } else {
            // A store, `store:file#field`: where the name is first written in its file.
            let path = b.strip_prefix("store:").unwrap_or(b);
            let (rel, name) = path.split_once('#').unwrap_or((path, ""));
            ws.files.iter().position(|f| f.rel == rel).and_then(|i| {
                let last = name.rsplit('.').next().unwrap_or(name);
                let pos = (!last.is_empty()).then(|| ws.files.at(i).text.find(last)).flatten().unwrap_or(0);
                #[expect(clippy::cast_possible_truncation, reason = "files are at most 1 MB, so offsets fit in u32")]
                line_at(i, pos as u32)
            })
        };
        if let Some(at) = at {
            code.insert(b.clone(), at);
        }
    }
    let mut model = Model {
        code,
        called: r.called,
        gaps: r.gaps,
        unknown: r.unknown.into_values().collect(),
        hits: hits.into_iter().collect(),
        data: r.data,
        exchanges: r.exchanges,
        actors: r.actors,
        sink_inputs: r.sink_inputs,
        setup_given: r.setup_given,
        scheduled: r.scheduled,
        reads: r.reads,
        updates: r.updates,
        store_updates: r.store_updates,
        delivers: r.delivers,
        init_only: r.inits.difference(&r.later).cloned().collect(),
        diagnostics: crate::diagnostics::Diagnostics::default(),
        consumes: (entry.actor == "Queue")
            // `index.ts:social-ingestion-filter:completed`: the event it runs on, else its stage's queue.
            .then(|| entry.site.as_deref().and_then(event_of_site).or_else(|| stage_queue(ws, file)))
            .flatten(),
    };
    model.number();
    Ok(model)
}

impl<'a> Run<'_, 'a> {
    fn datum(&mut self, origin: Origin) -> D {
        if let Some(d) = self.intern.get(&origin) {
            return *d;
        }
        let d = self.data.len();
        self.data.push(Datum { case: self.case, ..Datum::default() });
        if let Origin::Site(file, start, _) = &origin {
            self.sites_of.push((d, *file, *start));
            self.data.at_mut(d).site = Some(format!("{file}:{start}"));
        }
        // A part of a datum made at a site is made there too: `result.openaiResponse`.
        if let Origin::Part(p, k) = &origin {
            self.data.at_mut(d).site = self.data.at(*p).site.as_ref().map(|s| format!("{s}.{k}"));
        }
        self.intern.insert(origin, d);
        d
    }

    fn opaque(&mut self, frame: &Frame, start: u32) -> D {
        let d = self.datum(self.site(frame.file, start));
        self.data.at_mut(d).opaque = true;
        d
    }

    fn site(&self, file: usize, start: u32) -> Origin {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.sites.hash(&mut h);
        self.case.hash(&mut h);
        Origin::Site(file, start, h.finish())
    }

    fn event_datum(&mut self, site: &str, event: &str) -> D {
        let d = self.datum(Origin::Event(site.to_owned()));
        self.data.at_mut(d).name.get_or_insert_with(|| event.to_owned());
        d
    }

    /// What a call's arguments show as given: an object literal expands into its keys, and
    /// an object literal nested in one is a single datum named by its key (Rule 2.5).
    fn shown_args(&mut self, frame: &Frame, args: &[Val]) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        for a in args {
            match a {
                Val::Group(items, ..) => {
                    for (k, v) in items {
                        out.extend(self.shown_item(frame, k, v));
                    }
                }
                v => out.extend(v.data()),
            }
        }
        out
    }

    fn shown_item(&mut self, frame: &Frame, key: &str, v: &Val) -> BTreeSet<D> {
        let Val::Group(inner, file, start) = v else {
            return v.data();
        };
        let members: BTreeSet<D> = inner.iter().flat_map(|(k, v)| self.shown_item(frame, k, v)).collect();
        if members.is_empty() {
            return members;
        }
        let g = self.datum(self.site(*file, *start));
        let datum = self.data.at_mut(g);
        datum.name.get_or_insert_with(|| key.to_owned());
        datum.created_in.get_or_insert_with(|| frame.box_id.clone());
        datum.members.extend(members);
        self.idents.forget(g);
        BTreeSet::from([g])
    }

    /// A value made in `frame`'s box at `start`, from `deps`.
    fn fresh(&mut self, frame: &Frame, start: u32, deps: BTreeSet<D>) -> D {
        let d = self.datum(self.site(frame.file, start));
        let datum = self.data.at_mut(d);
        datum.created_in.get_or_insert_with(|| frame.box_id.clone());
        datum.deps.extend(deps.into_iter().filter(|x| *x != d));
        self.idents.forget(d);
        d
    }

    fn part(&mut self, parent: D, key: &str, elem: bool, ty: &Ty) -> D {
        let len = self.data.len();
        let d = self.datum(Origin::Part(parent, key.to_owned()));
        // Only while a walk that may be reused notes it: a type's hash is not free.
        let had = (self.recording > 0 || self.binding > 0).then(|| summary::dispatch(self.data.at(d)));
        self.data.at_mut(d).part_of = Some((parent, elem));
        self.data.at_mut(d).part_key = Some(key.to_owned());
        self.data.at_mut(d).optional |= ty.optional;
        if self.data.at(d).ty.members.is_empty() {
            self.data.at_mut(d).ty = ty.clone();
        }
        // As the walk found it: a part it made, as it was made.
        if let Some(had) = had {
            let made = d >= len;
            let state = if made { summary::dispatch(self.data.at(d)) } else { had };
            self.read_parts.push((d, summary::Found { state, made }));
        }
        d
    }

    fn line_of(&self, file: usize, start: u32) -> String {
        let f = self.ws.files.at(file);
        let line = f.text.bytes().take(start as usize).filter(|b| *b == b'\n').count() + 1;
        format!("{}:{line}", f.rel)
    }

    // ----- stores (Rule 3) -----

    /// The access path of `e` when it reads a store: `this.field.a.b` in a method, or a
    /// module store binding `name.a.b`.
    #[expect(clippy::many_single_char_names, reason = "one-letter names for AST nodes, as in the rest of the walk")]
    fn store_chain(&self, frame: &Frame, e: &Expression<'_>) -> Option<Chain> {
        let file = self.ws.files.at(frame.file);
        match e {
            Expression::Identifier(id) => {
                let n = id.name.as_str();
                (!frame.locals.contains_key(n) && file.stores.contains(n))
                    .then(|| (format!("store:{}#{n}", file.rel), n.to_owned(), Vec::new()))
            }
            Expression::PrivateFieldExpression(m) => {
                let p = format!("#{}", m.field.name);
                if let Expression::ThisExpression(_) = &m.object {
                    let class = frame.class.as_ref()?;
                    if file.fns.contains_key(&format!("{class}.{p}")) {
                        return None;
                    }
                    return Some((format!("store:{}#{class}.{p}", file.rel), p, Vec::new()));
                }
                let (b, r, mut props) = self.store_chain(frame, &m.object)?;
                props.push(p);
                Some((b, r, props))
            }
            Expression::StaticMemberExpression(m) => {
                let p = m.property.name.to_string();
                if let Expression::ThisExpression(_) = &m.object {
                    let class = frame.class.as_ref()?;
                    if file.fns.contains_key(&format!("{class}.{p}")) {
                        return None;
                    }
                    return Some((format!("store:{}#{class}.{p}", file.rel), p, Vec::new()));
                }
                let (b, r, mut props) = self.store_chain(frame, &m.object)?;
                props.push(p);
                Some((b, r, props))
            }
            _ => None,
        }
    }

    /// The datum at the end of a store path, named by its last property (Rule 3.3).
    fn store_datum(&mut self, chain: &Chain) -> D {
        let (store, root, props) = chain;
        let mut d = self.datum(Origin::Store(store.clone()));
        self.data.at_mut(d).name.get_or_insert_with(|| root.trim_start_matches('#').to_owned());
        self.data.at_mut(d).store = Some(store.clone());
        for p in props {
            d = self.part(d, p, false, &Ty::default());
            self.data.at_mut(d).name.get_or_insert_with(|| p.trim_start_matches('#').to_owned());
            self.data.at_mut(d).store = Some(store.clone());
        }
        d
    }

    /// `this.props…` in a class component: data its renderer gave it, not a store (Rule 7.6).
    /// The Host gives them to the method that reads them, at render.
    fn props_read(&mut self, frame: &mut Frame, chain: &Chain, class: &str, local: Option<&str>) -> Val {
        let d = self.store_datum(chain);
        let mut cur = Some(d);
        while let Some(x) = cur {
            self.data.at_mut(x).store = None;
            cur = self.data.at(x).part_of.map(|(p, _)| p);
        }
        if let Some(l) = local {
            self.bind(d, Bind::Var, &frame.box_id.clone(), l);
        }
        let rel = self.ws.files.at(frame.file).rel.clone();
        let actor = format!("actor Host : render {rel}#{class}");
        if !self.actors.contains(&actor) {
            self.actors.push(actor);
        }
        self.exchange("actor:Host", &frame.box_id.clone(), BTreeSet::from([d]), BTreeSet::new());
        // A walk that read the props depends on how calls on them dispatch, as for a store.
        if self.recording > 0 {
            self.read_stores.push((d, self.store_state(d)));
        }
        frame.inset.insert(d);
        Val::one(d)
    }

    fn store_read(&mut self, frame: &mut Frame, chain: &Chain, local: Option<&str>) -> Val {
        if let Some(class) = props_of(chain) {
            return self.props_read(frame, chain, &class, local);
        }
        let d = self.store_datum(chain);
        if let Some(l) = local {
            self.bind(d, Bind::Var, &frame.box_id.clone(), l);
        }
        let conds = frame.conds.clone();
        self.exchange_when(&frame.box_id, &chain.0, BTreeSet::new(), BTreeSet::from([d]), &conds);
        self.effect(Effect::Read(frame.box_id.clone(), d));
        if self.recording > 0 {
            self.read_stores.push((d, self.store_state(d)));
        }
        frame.inset.insert(d);
        Val::one(d)
    }

    /// How calls on `d`, which a reused walk made, would dispatch differently were it made
    /// anew: its class, 2D context, and the learned types, its members' included, that pick
    /// what a call runs: a workspace class's methods (Rule 1.15), or a way back to an actor (a
    /// sink's, Rule 6.12). Other named types are not checked: a catalog type that is no sink's
    /// still reaches its actor, but checking every named type costs a third more on `hedge build`.
    fn made_state(&self, d: D) -> u64 {
        let datum = self.data.at(d);
        summary::hash_of(&(self.dispatching_types(&datum.ty), &datum.class, datum.context))
    }

    /// The types in `ty` and its members that pick what a call runs, each with the members that
    /// lead to it: a workspace class, or a sink's type (Rule 6.12).
    fn dispatching_types<'t>(&self, ty: &'t Ty) -> Vec<DispatchingType<'t>> {
        let mut out = Vec::new();
        let mut todo = vec![(Vec::new(), ty)];
        while let Some((path, t)) = todo.pop() {
            let sink = t.named.as_ref().filter(|(m, n)| self.ws.catalog.sink_type(m, n));
            if sink.is_some() || t.class.is_some() {
                out.push((path.clone(), sink, t.class.as_ref()));
            }
            for (k, m) in &t.members {
                let mut p = path.clone();
                p.push(k.as_str());
                todo.push((p, m));
            }
        }
        out.sort();
        out
    }

    /// What a walk that read store `d` depended on: how calls on it dispatch, and the key the
    /// queue it holds was read by (`field_paths`).
    fn store_state(&self, d: D) -> u64 {
        let datum = self.data.at(d);
        let path = datum.store.as_ref().and_then(|s| self.field_paths.get(s));
        summary::hash_of(&(summary::dispatch(datum), path))
    }

    /// The queue a sink given store `d` as its receiver sends to (Rule 6.14).
    fn store_queue(&self, d: D) -> Option<String> {
        self.queue_key(&BTreeSet::from([d]))
    }

    fn store_write(&mut self, frame: &Frame, store: &str, d: D, written: BTreeSet<D>) {
        if let Some(p) = self.write_path.take() {
            self.effect(Effect::FieldPath(store.to_owned(), p));
        }
        // A value with no name takes the field it is written to: `this.#routers = [router]`
        // (Rule 2.3).
        let field = self.data.at(d).name.clone();
        for w in &written {
            let w = self.data.at_mut(*w);
            if w.name.is_none() && w.literal.is_none() && w.hint.is_none() {
                w.name.clone_from(&field);
            }
        }
        let conds = frame.conds.clone();
        self.exchange_when(&frame.box_id, store, written.clone(), BTreeSet::new(), &conds);
        if let Some(x) = self.exchanges.last_mut() {
            x.written = Some(d);
        }
        // A constructor setting its own class's field initializes the object; it changes
        // no state the use case had (Rule 3.8).
        let own = frame
            .box_id
            .split_once('#')
            .and_then(|(_, n)| n.strip_suffix(".constructor"))
            .is_some_and(|class| store.contains(&format!("#{class}.")));
        self.effect(Effect::StoreWrite(store.to_owned(), d, written, own));
    }

    /// Records an effect on the run, and keeps it while a walk that may be reused runs.
    fn effect(&mut self, e: Effect) {
        if self.recording > 0 {
            self.journal(&e);
        }
        match e {
            Effect::Bind(d, kind, box_id, local) => {
                let (b, l) = (self.syms.at(box_id as usize).clone(), self.syms.at(local as usize).clone());
                self.bind_now(d, kind, &b, &l);
            }
            Effect::Read(box_id, d) => {
                self.reads.entry(box_id).or_default().insert(d);
            }
            Effect::StoreWrite(store, d, written, own) => {
                let key = (store, d);
                if own {
                    self.inits.insert(key.clone());
                } else {
                    self.later.insert(key.clone());
                }
                self.store_updates.entry(key).or_default().extend(written);
            }
            Effect::Deliver(box_id, ds) => self.delivers.entry(box_id).or_default().extend(ds),
            Effect::SinkInputs(ds) => self.sink_inputs.extend(ds),
            Effect::SinkResult(d) => {
                self.sink_results.insert(d);
            }
            Effect::Called(ds) => self.called.extend(ds),
            Effect::Update(box_id, d, from) => self.updates.entry((box_id, d)).or_default().extend(from),
            Effect::FieldPath(store, path) => {
                self.field_paths.insert(store, path);
            }
            Effect::Line(like, given, got, written, receiver) => {
                let mut x = Exchange {
                    given: given.iter().copied().collect(),
                    got: got.iter().copied().collect(),
                    written,
                    ..self.like(like).clone()
                };
                if !receiver.is_empty() {
                    // The line keeps the queue it had when it was walked; a receiver of this
                    // call's own is named again.
                    if self.receivers.get(&like) != Some(&receiver) {
                        x.target = self.queue_key(&receiver.iter().copied().collect());
                    }
                    self.receivers.insert(self.exchanges.len(), receiver);
                }
                self.exchanges.push(x);
            }
            Effect::Typed(d, ty) => {
                self.fill_ty(d, &ty);
            }
            Effect::Inputs(d, deps, members) => {
                let x = self.data.at_mut(d);
                x.deps.extend(deps.iter());
                x.members.extend(members.iter());
                self.idents.forget(d);
            }
            Effect::Deps(d, deps) => {
                self.data.at_mut(d).deps.extend(deps.iter().filter(|x| **x != d));
                self.idents.forget(d);
            }
        }
    }

    /// Gives `d` what of `ty` it lacks, and keeps that for a later call like this one.
    fn give_ty(&mut self, d: D, ty: &Ty) {
        // Only what it changes: a datum that had its type has nothing to give again.
        if self.fill_ty(d, ty) && self.recording > 0 {
            self.journal(&Effect::Typed(d, Box::new(ty.clone())));
        }
    }

    /// Fills in what `d`'s type lacks from `ty`; whether that changed anything.
    fn fill_ty(&mut self, d: D, ty: &Ty) -> bool {
        let x = &mut self.data.at_mut(d).ty;
        let members = x.members.is_empty() && !ty.members.is_empty();
        let named = x.named.is_none() && ty.named.is_some();
        let class = x.class.is_none() && ty.class.is_some();
        if members {
            x.members = ty.members.clone();
        }
        if named {
            x.named.clone_from(&ty.named);
        }
        if class {
            x.class.clone_from(&ty.class);
        }
        members || named || class
    }

    fn exchange(&mut self, asker: &str, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>) {
        self.exchange_when(asker, answerer, given, got, &[]);
    }

    fn exchange_when(&mut self, asker: &str, answerer: &str, given: BTreeSet<D>, got: BTreeSet<D>, conds: &[String]) {
        let when = (!conds.is_empty()).then(|| conds.join(" && "));
        self.exchanges.push(Exchange {
            asker: asker.to_owned(),
            answerer: answerer.to_owned(),
            given,
            got,
            case: self.case,
            when,
            written: None,
            site: None,
            function: None,
            target: None,
            at: self.cur,
            line: None,
        });
    }

    /// The source text of a condition, on one line and at most 80 characters (Rule 8.6).
    fn cond_text(&self, frame: &Frame, e: &Expression<'_>) -> String {
        let span = e.span();
        let text = self.ws.files.at(frame.file).source(span);
        let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if one.chars().count() > 80 { format!("{}…", one.chars().take(79).collect::<String>()) } else { one }
    }

    /// `!x` for a plain name or member, `!(…)` otherwise.
    fn negate(text: &str) -> String {
        if text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '$') {
            format!("!{text}")
        } else if let Some(inner) =
            text.strip_prefix('!').filter(|t| t.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '#')))
        {
            inner.to_owned()
        } else {
            format!("!({text})")
        }
    }

    // ----- mutation (Rule 5) -----

    /// `ds` are changed in place with `from` written in.
    fn mutate(&mut self, frame: &mut Frame, ds: BTreeSet<D>, from: &BTreeSet<D>) {
        // Changing a part changes its whole: `ctx.fillRect()` updates the canvas.
        let ds: BTreeSet<D> = ds
            .into_iter()
            .map(|mut d| {
                while let Some((p, _)) = self.data.at(d).part_of {
                    if self.data.at(d).store.is_some() {
                        break;
                    }
                    d = p;
                }
                d
            })
            .collect();
        for d in ds {
            if let Some(store) = self.data.at(d).store.clone() {
                self.store_write(frame, &store, d, from.clone());
            } else if self.data.at(d).created_in.as_deref() == Some(frame.box_id.as_str()) {
                // Changing what this box created is part of creating it (Rule 4.3). An effect:
                // a reused walk changes this call's datum so too.
                let add: Box<[D]> = from.iter().copied().filter(|x| *x != d).collect();
                self.effect(Effect::Deps(d, add));
            } else {
                let r = self.resolve_in(frame, from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
    }

    /// Traces data to the box-level data of `frame`: given, got back or read (Rule 4.1).
    fn resolve_in(&self, frame: &Frame, ys: &BTreeSet<D>) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for y in ys {
            self.res_in(frame, *y, &mut seen, &mut out);
        }
        out
    }

    fn res_in(&self, frame: &Frame, y: D, seen: &mut BTreeSet<D>, out: &mut BTreeSet<D>) {
        if !seen.insert(y) {
            return;
        }
        if frame.inset.contains(&y) {
            out.insert(y);
            return;
        }
        let datum = self.data.at(y);
        if let Some((parent, _)) = datum.part_of {
            return self.res_in(frame, parent, seen, out);
        }
        if datum.literal.is_some() && datum.name.is_none() {
            return;
        }
        if datum.created_in.as_deref() == Some(frame.box_id.as_str()) {
            for d in datum.deps.clone() {
                self.res_in(frame, d, seen, out);
            }
            return;
        }
        out.insert(y);
    }

    // ----- binding (Rule 2) -----

    fn bind(&mut self, d: D, kind: Bind, box_id: &str, local: &str) {
        if self.recording > 0 {
            let e = Effect::Bind(d, kind, self.sym(box_id), self.sym(local));
            self.journal(&e);
        }
        self.bind_now(d, kind, box_id, local);
    }

    /// Keeps an effect in the journal, for the walks being recorded.
    fn journal(&mut self, e: &Effect) {
        let id = self.effects.id(e);
        self.journal.push(id);
    }

    /// The number of a box id or local name in journalled binds.
    fn sym(&mut self, text: &str) -> u32 {
        if let Some(n) = self.sym_of.get(text) {
            return *n;
        }
        #[expect(clippy::cast_possible_truncation, reason = "a run binds far fewer than 2^32 names")]
        let n = self.syms.len() as u32;
        self.syms.push(text.to_owned());
        self.sym_of.insert(text.to_owned(), n);
        n
    }

    fn bind_now(&mut self, d: D, kind: Bind, box_id: &str, local: &str) {
        let datum = self.data.at_mut(d);
        match kind {
            // A key names only a new value: one nothing has named yet, made in this box (Rule 2.5).
            Bind::Key if datum.name.is_some() || datum.created_in.as_deref() != Some(box_id) => {
                return;
            }
            // A literal keeps its source text when only a parameter binds it (Rule 2.4).
            Bind::Param if datum.literal.is_some() && datum.name.is_none() => return,
            _ => {}
        }
        if datum.name.is_none() {
            datum.name = Some(local.to_owned());
        }
        if !datum.locals.iter().any(|(b, _)| b == box_id) {
            datum.locals.push((box_id.to_owned(), local.to_owned()));
        }
    }

    /// Records `prefix.key` local names for the items of a group bound to a parameter.
    fn bind_group_locals(&mut self, items: &[(String, Val)], box_id: &str, prefix: &str) {
        for (k, v) in items {
            let local = format!("{prefix}.{k}");
            match v {
                Val::Data(ds) => {
                    for d in ds.clone() {
                        self.bind(d, Bind::Param, box_id, &local);
                    }
                }
                Val::Group(inner, ..) => self.bind_group_locals(&inner.clone(), box_id, &local),
                _ => {}
            }
        }
    }

    /// Turns an object literal that is being stored or returned into one datum.
    fn materialize(&mut self, frame: &Frame, v: Val) -> Val {
        match v {
            Val::Group(ref items, file, start) => {
                let fields: Vec<(String, BTreeSet<D>)> = items.iter().map(|(k, iv)| (k.clone(), iv.data())).collect();
                let deps = v.data();
                let d = if file == frame.file {
                    self.fresh(frame, start, deps)
                } else {
                    #[expect(clippy::cast_possible_truncation, reason = "a run makes far fewer than 2^32 data")]
                    let origin = self.site(frame.file, u32::MAX - self.data.len() as u32);
                    let d = self.datum(origin);
                    self.data.at_mut(d).created_in = Some(frame.box_id.clone());
                    self.data.at_mut(d).deps = deps;
                    self.idents.forget(d);
                    d
                };
                self.data.at_mut(d).fields = fields;
                // `return { aiScoreCompleted: (context, job) => … }`: the functions it holds
                // stay callable through the datum (Rule 1.21).
                let fns: Vec<(String, Val)> =
                    items.iter().filter(|(_, iv)| matches!(iv, Val::Closure(_) | Val::Func(..))).cloned().collect();
                if !fns.is_empty() {
                    self.fn_fields.insert(d, fns);
                }
                Val::one(d)
            }
            other => other,
        }
    }

    fn bind_pattern(&mut self, frame: &mut Frame, pat: &BindingPattern<'_>, v: Val, ty: &Ty, kind: Bind) {
        match pat {
            BindingPattern::BindingIdentifier(id) => {
                let name = id.name.as_str();
                match &v {
                    Val::Data(ds) => {
                        for d in ds.clone() {
                            self.bind(d, kind, &frame.box_id.clone(), name);
                            self.give_ty(d, ty);
                        }
                    }
                    Val::Group(items, ..) if kind == Bind::Param => {
                        self.bind_group_locals(&items.clone(), &frame.box_id.clone(), name);
                    }
                    _ => {}
                }
                frame.locals.insert(name.to_owned(), v);
            }
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    let Some(k) = key_name(&prop.key) else {
                        continue;
                    };
                    let declared = |r: &Self, ds: &BTreeSet<D>| {
                        ty.members.get(&k).cloned().or_else(|| ds.iter().find_map(|d| r.data.at(*d).ty.members.get(&k).cloned()))
                    };
                    let mty = declared(self, &v.data()).unwrap_or_default();
                    let sub = match &v {
                        Val::Group(items, ..) => items.iter().find(|(ik, _)| *ik == k).map_or(Val::Unknown, |(_, iv)| iv.clone()),
                        // `const { mark } = useMarker()`: a function the datum holds stays callable
                        // when destructured, as it is through `marker.mark()` (Rule 1.21).
                        Val::Data(ds) if let Some(f) = self.fn_field(ds, &k) => f,
                        Val::Data(ds) => {
                            let mut fields = BTreeSet::new();
                            for p in ds {
                                let field = self.part(*p, &k, false, &mty);
                                // `send({ openai }: Providers)` given a ProvidersContainer:
                                // openai is that class's field, and holds its class.
                                if self.data.at(field).class.is_none()
                                    && let Some((cf, c)) = self.data.at(*p).class.clone()
                                {
                                    self.data.at_mut(field).class = self.field_class(cf, &c, &k);
                                }
                                fields.insert(field);
                            }
                            Val::Data(fields)
                        }
                        Val::Module(f) => self.export(*f, &k),
                        _ => Val::Unknown,
                    };
                    self.bind_pattern(frame, &prop.value, sub, &mty, kind);
                }
            }
            BindingPattern::AssignmentPattern(a) => {
                // `{ dispatchCompleted = dispatchAfterBioLinkCompleted }` given no such key:
                // the default, when it names a function.
                let v = match (&v, a.right.without_parentheses()) {
                    (Val::Unknown, Expression::Identifier(id)) => match frame.locals.get(id.name.as_str()) {
                        Some(f @ (Val::Func(..) | Val::Closure(_))) => f.clone(),
                        Some(_) => v,
                        None => match self.ws.resolve(frame.file, id.name.as_str()) {
                            Some((f, n)) => Val::Func(f, n),
                            None => v,
                        },
                    },
                    _ => v,
                };
                self.bind_pattern(frame, &a.left, v, ty, kind);
            }
            // `const [a, b] = pair`: each element is a part of its parent (Rule 4.4); from
            // `Promise.all([…])`, each is that element's own value.
            BindingPattern::ArrayPattern(arr) => {
                for (i, el) in arr.elements.iter().enumerate() {
                    let Some(el) = el else { continue };
                    let sub = match &v {
                        Val::Group(items, ..) => {
                            items.iter().find(|(ik, _)| *ik == i.to_string()).map_or(Val::Unknown, |(_, iv)| iv.clone())
                        }
                        other => other.clone(),
                    };
                    self.bind_pattern(frame, el, sub, &Ty::default(), kind);
                }
                if let Some(rest) = &arr.rest {
                    self.bind_pattern(frame, &rest.argument, v, &Ty::default(), kind);
                }
            }
        }
    }

    // ----- statements -----

    /// `exec_body` for a function entered; one that is not a closure is a run of its own, live
    /// while it runs. A closure runs in its maker's run (`Frame::inv`, set by the caller).
    fn walk_body(&mut self, frame: &mut Frame, def: FnDef<'a>, closure: bool) {
        if closure {
            self.exec_body(frame, def);
            return;
        }
        self.last_inv += 1;
        frame.inv = self.last_inv;
        self.live.insert(frame.inv);
        self.exec_body(frame, def);
        self.live.remove(&frame.inv);
    }

    fn exec_body(&mut self, frame: &mut Frame, def: FnDef<'a>) {
        match def {
            FnDef::Func(f) => {
                if let Some(body) = &f.body {
                    self.hoist(frame, &body.statements);
                    for s in &body.statements {
                        self.exec(frame, s);
                    }
                }
            }
            FnDef::Arrow(a) => match &a.body {
                ArrowFunctionBody::FunctionBody(body) => {
                    self.hoist(frame, &body.statements);
                    for s in &body.statements {
                        self.exec(frame, s);
                    }
                }
                other => {
                    if let Some(e) = other.as_expression() {
                        let v = self.eval(frame, e);
                        let v = self.materialize(frame, v);
                        frame.ret.push(v);
                    }
                }
            },
        }
    }

    /// Function declarations in a body exist before its first statement runs:
    /// `return dispatch(0)` above `async function dispatch(i) { … }`.
    fn hoist(&mut self, frame: &mut Frame, stmts: &'a [Statement<'a>]) {
        for st in stmts {
            if let Statement::FunctionDeclaration(f) = st
                && let Some(id) = &f.id
                && f.body.is_some()
            {
                let v = self.closure(frame, FnDef::Func(f));
                if let Val::Closure(i) = v {
                    self.closures.at_mut(i).env.insert(id.name.to_string(), Val::Closure(i));
                }
                frame.locals.insert(id.name.to_string(), v);
            }
        }
    }

    #[expect(clippy::too_many_lines, reason = "one arm per kind of statement; the rules for each sit side by side")]
    fn exec(&mut self, frame: &mut Frame, stmt: &'a Statement<'a>) {
        if frame.done {
            return;
        }
        match stmt {
            Statement::VariableDeclaration(v) => self.declare(frame, v),
            Statement::ExpressionStatement(e) => {
                self.eval(frame, &e.expression);
            }
            Statement::ReturnStatement(r) => {
                if let Some(arg) = &r.argument {
                    self.return_at = Some(arg.without_parentheses().span().start);
                    let v = self.eval(frame, arg);
                    self.return_at = None;
                    let v = self.materialize(frame, v);
                    for d in v.data() {
                        let at = (frame.box_id.clone(), r.span.start);
                        if !self.data.at(d).returns.contains(&at) {
                            self.data.at_mut(d).returns.push(at);
                        }
                    }
                    frame.ret.push(v);
                }
                frame.done |= frame.uncertain == 0;
            }
            Statement::ThrowStatement(t) => {
                self.eval(frame, &t.argument);
                frame.done |= frame.uncertain == 0;
            }
            Statement::BlockStatement(b) => {
                for s in &b.body {
                    self.exec(frame, s);
                }
            }
            // A branch that constants rule out is pruned (Rule 8.2).
            Statement::IfStatement(i) => match self.prune(frame, &i.test, &i.consequent, i.alternate.as_ref()) {
                Some(true) => self.exec(frame, &i.consequent),
                Some(false) => {
                    if let Some(alt) = &i.alternate {
                        self.exec(frame, alt);
                    }
                }
                None => {
                    self.eval(frame, &i.test);
                    let cond = self.cond_text(frame, &i.test);
                    frame.uncertain += 1;
                    // Each branch starts from the locals before it; afterwards a local holds
                    // what either branch left in it.
                    let before = frame.locals.clone();
                    frame.conds.push(cond.clone());
                    self.exec(frame, &i.consequent);
                    frame.conds.pop();
                    let then_locals = std::mem::replace(&mut frame.locals, before);
                    if let Some(alt) = &i.alternate {
                        frame.conds.push(Self::negate(&cond));
                        self.exec(frame, alt);
                        frame.conds.pop();
                    }
                    join_locals(&mut frame.locals, then_locals);
                    frame.uncertain -= 1;
                }
            },
            Statement::SwitchStatement(sw) => {
                let value = self.constant(frame, &sw.discriminant);
                if value.is_none() {
                    self.eval(frame, &sw.discriminant);
                    frame.uncertain += 1;
                }
                let tests: Vec<Option<String>> = sw.cases.iter().map(|c| c.test.as_ref().and_then(|t| self.constant(frame, t))).collect();
                let any_matches = value.is_some() && tests.contains(&value);
                let mut running = false;
                for (case, test) in sw.cases.iter().zip(&tests) {
                    let matches = match (&value, &case.test) {
                        (None, _) => true,
                        (Some(_), None) => !running && !any_matches,
                        (Some(v), Some(_)) => test.as_ref() == Some(v),
                    };
                    running |= matches;
                    if !running {
                        // Constants skipped the case (Rule 8.2).
                        self.mark_decided(frame, case);
                        continue;
                    }
                    let pushed = value.is_none() && case.test.is_some();
                    if let Some(t) = case.test.as_ref().filter(|_| pushed) {
                        let cond = format!("{} === {}", self.cond_text(frame, &sw.discriminant), self.cond_text(frame, t));
                        frame.conds.push(cond);
                    }
                    for s in &case.consequent {
                        if matches!(s, Statement::BreakStatement(_)) && value.is_some() {
                            running = false;
                            break;
                        }
                        self.exec(frame, s);
                        // A decided case also ends at `return` or `throw`.
                        if value.is_some() && matches!(s, Statement::ReturnStatement(_) | Statement::ThrowStatement(_)) {
                            running = false;
                            break;
                        }
                    }
                    if pushed {
                        frame.conds.pop();
                    }
                    if value.is_none() {
                        running = false;
                    }
                }
                if value.is_none() {
                    frame.uncertain -= 1;
                }
            }
            Statement::ForOfStatement(f) => {
                let coll = self.eval(frame, &f.right).data();
                let elems: BTreeSet<D> = coll.iter().map(|c| self.part(*c, "[]", true, &Ty::default())).collect();
                if let ForStatementLeft::VariableDeclaration(decl) = &f.left
                    && let Some(d) = decl.declarations.first()
                {
                    self.bind_pattern(frame, &d.id, Val::Data(elems), &Ty::default(), Bind::Var);
                }
                self.uncertain(frame, &f.body);
            }
            Statement::ForStatement(f) => self.uncertain(frame, &f.body),
            Statement::WhileStatement(w) => self.uncertain(frame, &w.body),
            Statement::DoWhileStatement(w) => self.uncertain(frame, &w.body),
            // A `try` block may stop at any statement.
            Statement::TryStatement(t) => {
                frame.uncertain += 1;
                for s in &t.block.body {
                    self.exec(frame, s);
                }
                // The handler runs when the block throws; the box that catches the error
                // makes it.
                if let Some(h) = &t.handler {
                    frame.conds.push("throws".into());
                    if let Some(p) = &h.param {
                        let err = self.fresh(frame, h.span.start, BTreeSet::new());
                        self.bind_pattern(frame, &p.pattern, Val::one(err), &Ty::default(), Bind::Var);
                    }
                    for s in &h.body.body {
                        self.exec(frame, s);
                    }
                    frame.conds.pop();
                }
                frame.uncertain -= 1;
                if let Some(f) = &t.finalizer {
                    for s in &f.body {
                        self.exec(frame, s);
                    }
                }
            }
            _ => {}
        }
    }

    /// Runs `body` as a path constants did not decide.
    fn uncertain(&mut self, frame: &mut Frame, body: &'a Statement<'a>) {
        frame.uncertain += 1;
        self.exec(frame, body);
        frame.uncertain -= 1;
    }

    fn declare(&mut self, frame: &mut Frame, v: &'a VariableDeclaration<'a>) {
        for d in &v.declarations {
            // `const [s, setS] = useState(init)` is a store (Rule 7.3).
            if let (BindingPattern::ArrayPattern(arr), Some(Expression::CallExpression(c))) = (&d.id, &d.init)
                && matches!(self.hook_name(frame, &c.callee).as_deref(), Some("useState" | "useReducer"))
            {
                self.eval_args(frame, &c.arguments);
                let names: Vec<Option<&str>> = arr
                    .elements
                    .iter()
                    .map(|e| match e {
                        Some(BindingPattern::BindingIdentifier(id)) => Some(id.name.as_str()),
                        _ => None,
                    })
                    .collect();
                if let Some(Some(state)) = names.first() {
                    let chain =
                        (format!("store:{}#{}.{state}", self.ws.files.at(frame.file).rel, frame.fn_name()), state.to_string(), Vec::new());
                    frame.locals.insert(state.to_string(), Val::StoreRef(chain.clone()));
                    if let Some(Some(setter)) = names.get(1) {
                        frame.locals.insert(setter.to_string(), Val::Setter(chain));
                    }
                }
                continue;
            }
            let val = d.init.as_ref().map_or(Val::Unknown, |init| self.eval(frame, init));
            // `const [a, b] = await Promise.all([…])` takes the elements apart unmade.
            let val = match (&d.id, &val) {
                (BindingPattern::ArrayPattern(_), Val::Group(..)) => val,
                _ => self.materialize(frame, val),
            };
            let ty = self.ann_ty_in(frame.file, d.type_annotation.as_deref());
            self.bind_pattern(frame, &d.id, val, &ty, Bind::Var);
        }
    }

    // ----- expressions -----

    fn literal(&mut self, frame: &Frame, span: Span) -> Val {
        let text = self.ws.files.at(frame.file).source(span);
        let d = self.fresh(frame, span.start, BTreeSet::new());
        self.data.at_mut(d).literal.get_or_insert_with(|| text.to_owned());
        self.idents.forget(d);
        let unquoted = text.strip_prefix(['"', '\'', '`']).and_then(|t| t.strip_suffix(['"', '\'', '`'])).unwrap_or(text);
        self.data.at_mut(d).constant.get_or_insert_with(|| unquoted.to_owned());
        Val::one(d)
    }

    /// The constant value of `e`, when the forward pass knows it (Rule 8.2).
    fn constant(&mut self, frame: &Frame, e: &Expression<'_>) -> Option<String> {
        match e {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::NumericLiteral(n) => Some(n.value.to_string()),
            Expression::BooleanLiteral(b) => Some(b.value.to_string()),
            Expression::NullLiteral(_) => Some("null".into()),
            Expression::ParenthesizedExpression(p) => self.constant(frame, &p.expression),
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(Val::Data(ds)) if ds.len() == 1 => ds.iter().next().and_then(|d| self.data.at(*d).constant.clone()),
                _ => None,
            },
            // A property of a local object literal, else (`EXPORT_IMAGE_TYPES.png`) the
            // literal type Tier 2 knows for a member of something outside the function.
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(id) if frame.locals.contains_key(id.name.as_str()) => match frame.locals.get(id.name.as_str()) {
                    Some(Val::Group(items, ..)) => {
                        let v = items.iter().find(|(k, _)| k == m.property.name.as_str())?.1.clone();
                        let ds = v.data();
                        (ds.len() == 1).then(|| ds.iter().next().and_then(|d| self.data.at(*d).constant.clone())).flatten()
                    }
                    _ => None,
                },
                _ => self.literal_type(frame, m.property.span.start),
            },
            _ => None,
        }
    }

    /// Tier 2: the value of a string, number or boolean literal type at `start`.
    fn literal_type(&mut self, frame: &Frame, start: u32) -> Option<String> {
        // Only Tier 2 knows literal types: Tier 1 asks nothing, and finds no position to ask at.
        self.tsgo.0.as_ref()?;
        let key = (frame.file, start);
        if let Some(v) = self.literal_types.get(&key) {
            return v.clone();
        }
        let file = self.ws.files.at(frame.file);
        let pos = utf16_offset(file.text, start as usize);
        let path = self.root.join(&file.rel);
        let ty = self.tsgo.0.as_mut()?.type_string_at(&path, pos).ok().flatten();
        let v = ty.and_then(|t| {
            if let Some(q) = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
                return Some(q.to_owned());
            }
            (t == "true" || t == "false" || t.parse::<f64>().is_ok()).then_some(t)
        });
        self.literal_types.insert(key, v.clone());
        v
    }

    /// `decide`, for a branch it prunes: a box other than the entry that pruned one is kept
    /// (`decided`), since walked as an entry its parameters are unknown and both branches run.
    /// `yes` and `no` are the branches, so the one pruned is kept too (`pruned`).
    fn prune<B: Branch>(&mut self, frame: &Frame, test: &Expression<'_>, yes: &B, no: Option<&B>) -> Option<bool> {
        let d = self.decide(frame, test);
        match (d, no) {
            (Some(true), Some(no)) => self.mark_decided(frame, no),
            // No branch skipped, but the test may have been cut short (`flag || helper()`): walked as an entry it runs.
            (Some(true), None) => {
                self.decide_callers(&frame.box_id);
            }
            (Some(false), _) => self.mark_decided(frame, yes),
            (None, _) => {}
        }
        d
    }

    /// Notes that constants skipped `skipped` in `frame`'s box, unless that box is the entry,
    /// which runs alike when walked on its own. The boxes on the stack above it, the entry's
    /// own aside, are decided too: walked as an entry, the constant they passed down is unknown
    /// (Rule 6.16). Where the skipped branch's functions start is kept in `pruned`: only a line
    /// one starts on can find it first.
    fn mark_decided<B: Branch>(&mut self, frame: &Frame, skipped: &B) {
        if self.decide_callers(&frame.box_id) {
            self.pruned.extend(skipped.fn_starts().into_iter().map(|start| (frame.file, start)));
        }
    }

    /// Marks `at` and the boxes on the stack above it, the entry aside, decided; false when `at`
    /// is the entry. A reused walk that decided (`Summary::decides`) decides the callers it has
    /// now (Rule 6.16).
    fn decide_callers(&mut self, at: &str) -> bool {
        let Some((entry, above)) = self.stack.split_first() else { return false };
        if entry == at {
            return false;
        }
        self.decided.extend(above.iter().filter(|b| *b != entry).cloned());
        self.decided.insert(at.to_owned());
        self.decisions = self.decisions.wrapping_add(1);
        true
    }

    /// A recursion cut-off at `b`, the box at `at` on the stack (Rule 1.12). The boxes above it
    /// are `cycled`; a reused walk that met one (`Summary::needs`) cuts the callers it has now.
    fn cut(&mut self, at: usize, b: &str) {
        self.cuts.push((at, b.to_owned()));
        self.cycled.extend(self.stack.iter().skip(at.saturating_add(1)).cloned());
    }

    /// Whether constants decide `test`: `===`, `!==`, `==`, `!=`, `!`, literal booleans.
    fn decide(&mut self, frame: &Frame, test: &Expression<'_>) -> Option<bool> {
        match test {
            Expression::BooleanLiteral(b) => Some(b.value),
            Expression::ParenthesizedExpression(p) => self.decide(frame, &p.expression),
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => self.decide(frame, &u.argument).map(|b| !b),
            Expression::BinaryExpression(b) => {
                let eq = match b.operator {
                    BinaryOperator::StrictEquality | BinaryOperator::Equality => true,
                    BinaryOperator::StrictInequality | BinaryOperator::Inequality => false,
                    _ => return None,
                };
                let l = self.constant(frame, &b.left)?;
                let r = self.constant(frame, &b.right)?;
                Some((l == r) == eq)
            }
            Expression::LogicalExpression(l) => {
                let a = self.decide(frame, &l.left);
                let b = self.decide(frame, &l.right);
                match l.operator {
                    LogicalOperator::Or => match (a, b) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (Some(false), Some(false)) => Some(false),
                        _ => None,
                    },
                    LogicalOperator::And => match (a, b) {
                        (Some(false), _) | (_, Some(false)) => Some(false),
                        (Some(true), Some(true)) => Some(true),
                        _ => None,
                    },
                    LogicalOperator::Coalesce => None,
                }
            }
            Expression::Identifier(_) => match self.constant(frame, test)?.as_str() {
                "true" => Some(true),
                "false" | "null" | "0" | "" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    fn closure(&mut self, frame: &Frame, def: FnDef<'a>) -> Val {
        self.closures.push(Closure { def, file: frame.file, box_id: frame.box_id.clone(), env: frame.locals.clone(), inv: frame.inv });
        let c = self.closures.len() - 1;
        if self.deferred.as_deref() == Some(frame.box_id.as_str())
            || !self.live.contains(&frame.inv)
            || self.supplied.iter().any(|&(after, to)| frame.inv > after && frame.inv <= to)
        {
            self.deferred_closures.insert(c);
        }
        let at = (frame.file, def.span_start());
        // An entry whose site is a function made on that line, with no event: the function
        // is the use case, handed to something outside (`f.route({ handler })`) that calls it
        // (Rule 6.10).
        // A site names it by line, or by the key of the call it is handed to, which does not
        // move when lines above it change: `enrichment-queue.ts:SUBMIT_ROUTE`.
        // A call entry point names only the argument it says is the handler, by key or by line, so
        // `registerAfter("x", () => before(), () => job())` names the second function.
        let start = def.span_start();
        // Keys are read with their file (`call_here`), so a call in another file names nothing here.
        // Only a function made inside the call takes its key: one a factory makes in its own body
        // (`makeHandler("digest", {})`) is not what a later `process("digest", …)` hands.
        let by_key = self
            .call_keys
            .last()
            .filter(|c| c.file == frame.file && (c.span.start..c.span.end).contains(&start) && c.handler.is_none_or(|h| h.start == start))
            .and_then(|c| c.key.clone());
        // Never one inside another argument of a registration around it, however deep
        // (`wrap(() => before())`), by line or by key (`wrap("x", …)` in `registerAfter("x", …)`):
        // one the handler makes is its own.
        let outside = self.outside_other_args(frame.file, start);
        if let Some(k) = &by_key
            && outside
            && !self.start_keys.contains_key(k)
        {
            self.start_keys.insert(k.clone(), Some(at));
        }
        // What a line site can find, in the order the walk makes it (`first_on_line`).
        if outside {
            let order = self.made.len();
            self.made.entry(at).or_insert(order);
        } else if self.by_value_other_arg(frame.file, start) && self.decide_callers(&frame.box_id) {
            // Walked as an entry, the handler may be unknown and this one run: it may be first on its line (Rule 6.16).
            self.pruned.insert(at);
        }
        if self.site_handler
            && outside
            && let Some(s) =
                self.site_match(&self.line_of(frame.file, start)).or_else(|| by_key.as_deref().and_then(|k| self.site_match(k)))
            && self.handler_sites.insert(s.clone())
        {
            self.handlers.push(Handler { closure: c, prop: String::new(), site: s, named: None });
        }
        Val::Closure(c)
    }

    /// Whether what starts at `start` in `file` is outside every other argument of the call entry
    /// point registrations around it: in the handler a registration names, or in no registration
    /// (Rule 6.15). The nearest registration that holds it decides: one the handler makes is its
    /// own, and one made in an argument that runs first (`registerAfter("x", () => { registerJob("y", …) }, …)`)
    /// is held to its own handler, not the outer one's.
    fn outside_other_args(&self, file: usize, start: u32) -> bool {
        for c in self.call_keys.iter().rev().filter(|c| c.file == file) {
            let Some(h) = c.handler else { continue };
            if (h.start..h.end).contains(&start) {
                return true;
            }
            if (c.span.start..c.span.end).contains(&start) {
                return false;
            }
        }
        true
    }

    /// Whether `start` is in another argument than the handler of the nearest call entry point around it, one whose
    /// handler is a local's value (`CallAt::by_value`).
    fn by_value_other_arg(&self, file: usize, start: u32) -> bool {
        self.call_keys
            .iter()
            .rev()
            .filter(|c| c.file == file && (c.span.start..c.span.end).contains(&start))
            .find(|c| c.handler.is_some())
            .is_some_and(|c| c.by_value && c.handler.is_some_and(|h| !(h.start..h.end).contains(&start)))
    }

    #[expect(clippy::too_many_lines, reason = "one arm per kind of expression; the rules for each sit side by side")]
    #[expect(clippy::many_single_char_names, reason = "one-letter names for AST nodes, as in the rest of the walk")]
    fn eval(&mut self, frame: &mut Frame, e: &'a Expression<'a>) -> Val {
        match e {
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_) => self.literal(frame, e.span()),
            Expression::TemplateLiteral(t) => {
                if t.expressions.is_empty() {
                    return self.literal(frame, t.span);
                }
                let deps = t.expressions.iter().flat_map(|x| self.eval(frame, x).data()).collect();
                Val::one(self.fresh(frame, t.span.start, deps))
            }
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                match frame.locals.get(name) {
                    Some(Val::StoreRef(chain)) => {
                        let chain = chain.clone();
                        return self.store_read(frame, &chain, Some(name));
                    }
                    Some(v) => return v.clone(),
                    None => {}
                }
                if let Some(chain) = self.store_chain(frame, e) {
                    return self.store_read(frame, &chain, Some(name));
                }
                match self.ws.resolve(frame.file, name) {
                    Some((f, n)) => Val::Func(f, n),
                    None => Val::Unknown,
                }
            }
            // A getter of a known class runs: `c.res`, `this.req` (Rule 1.11).
            Expression::StaticMemberExpression(_) | Expression::PrivateFieldExpression(_) if self.getter_of(frame, e).is_some() => {
                let (f, name) = self.getter_of(frame, e).unwrap_or_default();
                self.call_at = Some((frame.file, e.span().start));
                self.target(Val::Func(f, name)).map_or(Val::Unknown, |t| self.invoke(frame, t, &[]))
            }
            // A field that holds a function holds no data (Rule 1.2): `this.#notFoundHandler`.
            Expression::StaticMemberExpression(_) | Expression::PrivateFieldExpression(_) if self.function_field(frame, e) => {
                self.field_functions(frame, e)
            }
            Expression::PrivateFieldExpression(_) => self.store_chain(frame, e).map_or(Val::Unknown, |chain| {
                let v = self.store_read(frame, &chain, None);
                self.tag_field_class(frame, e, &v);
                v
            }),
            Expression::StaticMemberExpression(_) if self.store_chain(frame, e).is_some() => {
                let chain = self.store_chain(frame, e).unwrap_or_default();
                let v = self.store_read(frame, &chain, None);
                self.tag_field_class(frame, e, &v);
                v
            }
            Expression::StaticMemberExpression(m) => match self.eval(frame, &m.object) {
                // A member of something unknown that Tier 2 types as a literal is that
                // constant, named by its source text (Rule 2.4).
                Val::Unknown if self.tsgo.0.is_some() => match self.literal_type(frame, m.property.span.start) {
                    Some(c) => {
                        let v = self.literal(frame, m.span);
                        for d in v.data() {
                            self.data.at_mut(d).constant = Some(c.clone());
                        }
                        v
                    }
                    None => Val::Unknown,
                },
                // `(await import("./image")).decodePngMetadata` (Rule 1.9).
                Val::Module(f) => self.export(f, &m.property.name),
                Val::Group(items, ..) => items.into_iter().find(|(k, _)| k == m.property.name.as_str()).map_or(Val::Unknown, |(_, v)| v),
                // An inline projection is its parent (Rule 4.4).
                Val::Data(ds) => self.fn_field(&ds, &m.property.name).unwrap_or(Val::Data(ds)),
                _ => Val::Unknown,
            },
            Expression::ComputedMemberExpression(m) => {
                self.eval(frame, &m.expression);
                match self.eval(frame, &m.object) {
                    d @ Val::Data(_) => d,
                    _ => Val::Unknown,
                }
            }
            Expression::CallExpression(c) => self.call(frame, c),
            Expression::NewExpression(n) => {
                self.note_arg_paths(frame, n.span.start, &n.arguments);
                let args = self.eval_args(frame, &n.arguments);
                // `new Promise((resolve) => …)`: the promise is what is passed to `resolve`.
                if let Expression::Identifier(id) = &n.callee
                    && id.name == "Promise"
                    && !frame.locals.contains_key("Promise")
                    && let Some(t) = args.first().and_then(|a| self.target(a.clone()))
                {
                    let r = self.resolved.len();
                    self.resolved.push(BTreeSet::new());
                    self.resolved.push(BTreeSet::new());
                    self.invoke(frame, t, &[Val::Resolver(r), Val::Resolver(r + 1)]);
                    let value = self.resolved.at(r).clone();
                    if !value.is_empty() {
                        return Val::Data(value);
                    }
                }
                let deps = args.iter().flat_map(Val::data).collect();
                // `new C(…)` of a workspace class: an exchange with its constructor when it
                // has one (Rule 1.7); the asker creates the instance, which knows its class.
                let class = match &n.callee {
                    Expression::Identifier(id) if !frame.locals.contains_key(id.name.as_str()) => {
                        self.ws.resolve_class(frame.file, id.name.as_str())
                    }
                    _ => None,
                };
                if let Some((cf, c)) = &class
                    && let Some((f, ctor)) = self.ws.method(*cf, c, "constructor")
                    && let Some(t) = self.target(Val::Func(f, ctor))
                {
                    self.call_at = Some((frame.file, n.span.start));
                    self.invoke(frame, t, &args);
                }
                let d = self.fresh(frame, n.span.start, deps);
                // `new Queue("reports")`, Queue from an outside package: a value of that type, as if
                // written (Rule 1.15); so is `new bull.Queue("reports")` through a `*` or default import.
                if class.is_none()
                    && let Some(named) = self.outside_class(frame, &n.callee)
                {
                    self.data.at_mut(d).ty.named = Some(named);
                }
                // Made for the name it was given, which names the queue a sink on it goes to
                // (Rule 6.18): `new Queue("reports")`, `new BullMQQueueClient(name, …)`; a string whole,
                // in kebab case, so `new Queue("daily digest")` is `daily-digest`.
                if let Some(p) = self.expr_name(frame, n.arguments.first().and_then(|a| a.as_expression())) {
                    self.made_by.insert(d, p);
                }
                if class.is_some() {
                    self.data.at_mut(d).class = class;
                }
                Val::one(d)
            }
            Expression::ArrowFunctionExpression(a) => self.closure(frame, FnDef::Arrow(a)),
            Expression::FunctionExpression(f) => self.closure(frame, FnDef::Func(f)),
            Expression::JSXElement(el) => self.eval_jsx(frame, el),
            Expression::JSXFragment(fr) => {
                let deps = self.eval_children(frame, &fr.children);
                let d = self.fresh(frame, fr.span.start, deps);
                self.data.at_mut(d).name.get_or_insert_with(|| "<>".into());
                Val::one(d)
            }
            Expression::ObjectExpression(o) => {
                let mut items = Vec::new();
                for p in &o.properties {
                    match p {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            let Some(k) = key_name(&p.key) else { continue };
                            let v = self.eval(frame, &p.value);
                            for d in v.data() {
                                self.bind(d, Bind::Key, &frame.box_id.clone(), &k);
                            }
                            items.push((k, v));
                        }
                        ObjectPropertyKind::SpreadProperty(s) => match self.eval(frame, &s.argument) {
                            Val::Group(inner, ..) => items.extend(inner),
                            v => items.push(("...".into(), v)),
                        },
                    }
                }
                Val::Group(items, frame.file, o.span.start)
            }
            Expression::ArrayExpression(a) => {
                let mut deps = BTreeSet::new();
                for el in &a.elements {
                    match el {
                        ArrayExpressionElement::SpreadElement(s) => deps.extend(self.eval(frame, &s.argument).data()),
                        ArrayExpressionElement::Elision(_) => {}
                        other => {
                            if let Some(x) = other.as_expression() {
                                deps.extend(self.eval(frame, x).data());
                            }
                        }
                    }
                }
                Val::one(self.fresh(frame, a.span.start, deps))
            }
            Expression::BinaryExpression(b) => {
                let mut deps = self.eval(frame, &b.left).data();
                deps.extend(self.eval(frame, &b.right).data());
                Val::one(self.fresh(frame, b.span.start, deps))
            }
            Expression::LogicalExpression(b) => {
                let mut deps = self.eval(frame, &b.left).data();
                // The right side runs only on one outcome of the left (Rule 8.6).
                let left = self.cond_text(frame, &b.left);
                let cond = match b.operator {
                    LogicalOperator::And => left,
                    LogicalOperator::Or => Self::negate(&left),
                    LogicalOperator::Coalesce => format!("{left} == null"),
                };
                frame.conds.push(cond);
                let right = self.eval(frame, &b.right);
                frame.conds.pop();
                deps.extend(right.data());
                Val::one(self.fresh(frame, b.span.start, deps))
            }
            Expression::ConditionalExpression(c) => {
                match self.prune(frame, &c.test, &c.consequent, Some(&c.alternate)) {
                    Some(true) => return self.eval(frame, &c.consequent),
                    Some(false) => return self.eval(frame, &c.alternate),
                    None => {}
                }
                let returned = self.return_at == Some(c.span.start);
                let mut deps = self.eval(frame, &c.test).data();
                let cond = self.cond_text(frame, &c.test);
                frame.conds.push(cond.clone());
                if returned {
                    self.return_at = Some(c.consequent.without_parentheses().span().start);
                }
                let yes = self.eval(frame, &c.consequent);
                frame.conds.pop();
                frame.conds.push(Self::negate(&cond));
                if returned {
                    self.return_at = Some(c.alternate.without_parentheses().span().start);
                }
                let no = self.eval(frame, &c.alternate);
                frame.conds.pop();
                // `return c ? a : b` gives a or b; the test decides which, it is not part of
                // what is returned (Rule 2.14). A choice that is bound stays one named value.
                if returned && let Some(v) = self.choice(&[yes.clone(), no.clone()]) {
                    return v;
                }
                deps.extend(yes.data());
                deps.extend(no.data());
                Val::one(self.fresh(frame, c.span.start, deps))
            }
            Expression::UnaryExpression(u) => {
                let deps = self.eval(frame, &u.argument).data();
                Val::one(self.fresh(frame, u.span.start, deps))
            }
            Expression::AwaitExpression(a) => self.eval(frame, &a.argument),
            // A literal specifier is a workspace module Tier 1 can follow (Rule 1.9).
            Expression::ImportExpression(i) => match &i.source {
                Expression::StringLiteral(spec) => {
                    self.ws.resolve_module(frame.file, spec.value.as_str().unwrap_or("")).map_or(Val::Unknown, Val::Module)
                }
                _ => Val::Unknown,
            },
            Expression::ParenthesizedExpression(p) => self.eval(frame, &p.expression),
            Expression::TSAsExpression(t) => self.eval(frame, &t.expression),
            Expression::TSSatisfiesExpression(t) => self.eval(frame, &t.expression),
            Expression::TSNonNullExpression(t) => self.eval(frame, &t.expression),
            Expression::TSTypeAssertion(t) => self.eval(frame, &t.expression),
            Expression::SequenceExpression(s) => {
                let mut last = Val::Unknown;
                for x in &s.expressions {
                    last = self.eval(frame, x);
                }
                last
            }
            Expression::AssignmentExpression(a) => self.assign(frame, a),
            Expression::TaggedTemplateExpression(t) => self.tagged(frame, t),
            // `res?.setHeader(…)`, `req?.cookies?.uid`: read as the plain call or access.
            Expression::ChainExpression(ch) => match &ch.expression {
                ChainElement::CallExpression(c) => self.call(frame, c),
                ChainElement::TSNonNullExpression(t) => self.eval(frame, &t.expression),
                el => el.as_member_expression().map_or(Val::Unknown, |m| match self.eval(frame, m.object()) {
                    // An inline projection is its parent (Rule 4.4).
                    d @ Val::Data(_) => d,
                    Val::Group(items, ..) => m
                        .static_property_name()
                        .and_then(|k| items.into_iter().find(|(n, _)| Some(n.as_str()) == k.as_str()))
                        .map_or(Val::Unknown, |(_, v)| v),
                    _ => Val::Unknown,
                }),
            },
            _ => Val::Unknown,
        }
    }

    /// ``client.$executeRaw`UPDATE … ${patch}` ``: a call given the template's values. Every exchange
    /// made while it runs was made at the template, as in `call`.
    fn tagged(&mut self, frame: &mut Frame, t: &'a TaggedTemplateExpression<'a>) -> Val {
        let was = self.cur.replace((frame.file, t.span.start));
        let v = self.tagged_here(frame, t);
        self.cur = was;
        v
    }

    fn tagged_here(&mut self, frame: &mut Frame, t: &'a TaggedTemplateExpression<'a>) -> Val {
        let args: Vec<Val> = t.quasi.expressions.iter().map(|x| self.eval(frame, x)).collect();
        let receiver = self.receiver_data(frame, &t.tag);
        // Tried in a call's order (`call_inner`): sink, callback, then an actor that answers.
        // ``sql`INSERT … ${row}` ``, a tag the catalog names a sink: sent out like a call (Rule 6.9).
        if let Some((sk, function)) = self.sink(frame, &t.tag) {
            // The value a sink's `target_arg` picks names where it goes (Rule 6.14).
            self.sink_target = sk.target_arg.map(|i| self.expr_name(frame, t.quasi.expressions.get(i)));
            self.hit(frame, "sink", &sk.module, &sk.function, t.span.start);
            return self.sink_call(frame, &sk, &function, &args, t.span.start, &receiver);
        }
        let name = self.call_name(frame, &t.tag, &receiver);
        let fluent = name.as_ref().and_then(|(m, f, _)| self.ws.catalog.fluent_entry(m, f)).cloned();
        let callback = name.as_ref().and_then(|(m, f, _)| Some((self.ws.catalog.callback_entry(m, f)?.clone(), m.clone(), f.clone())));
        // A `[[callback]]` tag runs the functions among its values, given a value of its
        // type, and is what they return (`styled.div`color: ${(p) => p.c}``, Rule 6.11).
        // Each entry applied is recorded by its own key, as for a call.
        if let Some((entry, module, function)) = &callback {
            self.hit(frame, "callback", &entry.module, &entry.function, t.span.start);
            if let Some(out) = self.run_callbacks(frame, module, function, &args, t.span.start) {
                return out;
            }
        } else if let Some((entry, function)) = self.answering_actor(frame, &t.tag) {
            self.hit(frame, "exchange", &entry.module, &entry.function, t.span.start);
            return self.ask_actor(frame, &entry.actor, &function, &args, t.span.start);
        }
        // A `[[fluent]]` tag is its receiver (Rule 6.12).
        if let Some(entry) = &fluent {
            self.hit(frame, "fluent", &entry.module, &entry.function, t.span.start);
            if !receiver.is_empty() {
                return Val::Data(receiver);
            }
        }
        if callback.is_none() && fluent.is_none() {
            let given: Vec<Span> = t.quasi.expressions.iter().map(GetSpan::span).collect();
            // A template hands no function: never an entry point's registration (Rule 6.15).
            self.note_unknown(frame, &t.tag, name, &given, t.span.start, None);
        }
        // Named like an unbound call result (Rule 2.6): `Prisma.sql`…`` is sql().
        let deps = args.iter().flat_map(Val::data).collect();
        let d = self.fresh(frame, t.span.start, deps);
        let tag = match &t.tag {
            Expression::StaticMemberExpression(m) => Some(m.property.name.as_str()),
            Expression::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        };
        if let Some(tag) = tag {
            self.data.at_mut(d).hint.get_or_insert_with(|| format!("{tag}()"));
        }
        Val::one(d)
    }

    fn assign(&mut self, frame: &mut Frame, a: &'a AssignmentExpression<'a>) -> Val {
        self.write_path = self.path_of(frame, &a.right);
        let v = self.assign_inner(frame, a);
        self.write_path = None;
        v
    }

    fn assign_inner(&mut self, frame: &mut Frame, a: &'a AssignmentExpression<'a>) -> Val {
        let right = self.eval(frame, &a.right);
        let right = self.materialize(frame, right);
        let file = self.ws.files.at(frame.file);
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left
            && !frame.locals.contains_key(id.name.as_str())
            && file.stores.contains(id.name.as_str())
        {
            let chain = (format!("store:{}#{}", file.rel, id.name), id.name.to_string(), Vec::new());
            let d = self.store_datum(&chain);
            self.store_write(frame, &chain.0, d, right.data());
        } else if let Some((f, setter)) = self.setter_of(frame, &a.left) {
            // `c.res = r` runs the setter (Rule 1.11).
            self.call_at = Some((frame.file, a.span.start));
            if let Some(t) = self.target(Val::Func(f, setter)) {
                self.invoke(frame, t, std::slice::from_ref(&right));
            }
        } else if let AssignmentTarget::PrivateFieldExpression(m) = &a.left {
            let key = format!("#{}", m.field.name);
            let chain = match &m.object {
                Expression::ThisExpression(_) => {
                    frame.class.as_ref().map(|class| (format!("store:{}#{class}.{key}", file.rel), key.clone(), Vec::new()))
                }
                obj => self.store_chain(frame, obj).map(|(b, r, mut props)| {
                    props.push(key.clone());
                    (b, r, props)
                }),
            };
            if let Some(chain) = chain {
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, right.data());
            } else {
                let target = self.eval(frame, &m.object).data();
                self.mutate(frame, target, &right.data());
            }
        } else if let AssignmentTarget::StaticMemberExpression(m) = &a.left
            && matches!(m.object, Expression::ThisExpression(_))
            && let Some(class) = frame.class.clone()
            && file.box_name(&format!("{class}.{}", m.property.name)).is_none()
        {
            // `this.statusCode = code`: a write to the field's store (Rule 3.2).
            let p = m.property.name.to_string();
            let chain = (format!("store:{}#{class}.{p}", file.rel), p, Vec::new());
            let d = self.store_datum(&chain);
            self.store_write(frame, &chain.0, d, right.data());
        } else if let AssignmentTarget::StaticMemberExpression(m) = &a.left {
            if let Some((store, root, mut props)) = self.store_chain(frame, &m.object) {
                props.push(m.property.name.to_string());
                let chain = (store, root, props);
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, right.data());
            } else {
                let target = self.eval(frame, &m.object).data();
                self.mutate(frame, target, &right.data());
            }
        } else if let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left {
            let name = id.name.as_str();
            if a.operator == AssignmentOperator::Assign {
                for d in right.data() {
                    self.bind(d, Bind::Var, &frame.box_id.clone(), name);
                }
                frame.locals.insert(name.to_owned(), right.clone());
            } else if let Some(cur) = frame.locals.get(name).map(Val::data) {
                // An accumulator stays one creation (Rule 4.3). An effect: a reused walk adds
                // to this call's accumulator so too.
                for d in cur {
                    if self.data.at(d).created_in.as_deref() == Some(frame.box_id.as_str()) {
                        let add: Box<[D]> = right.data().into_iter().filter(|x| *x != d).collect();
                        self.effect(Effect::Deps(d, add));
                    }
                }
            }
        }
        right
    }

    fn eval_args(&mut self, frame: &mut Frame, args: &'a [Argument<'a>]) -> Vec<Val> {
        args.iter()
            .map(|a| match a {
                Argument::SpreadElement(s) => self.eval(frame, &s.argument),
                other => other.as_expression().map_or(Val::Unknown, |x| self.eval(frame, x)),
            })
            .collect()
    }

    // ----- JSX (Rules 6.4, 7.4) -----

    fn eval_children(&mut self, frame: &mut Frame, children: &'a [JSXChild<'a>]) -> BTreeSet<D> {
        let mut deps = BTreeSet::new();
        for c in children {
            let v = match c {
                JSXChild::Element(el) => self.eval_jsx(frame, el),
                JSXChild::Fragment(fr) => Val::Data(self.eval_children(frame, &fr.children)),
                JSXChild::ExpressionContainer(x) => x.expression.as_expression().map_or(Val::Unknown, |e| self.eval(frame, e)),
                JSXChild::Spread(s) => self.eval(frame, &s.expression),
                JSXChild::Text(_) => Val::Unknown,
            };
            deps.extend(v.data());
        }
        deps
    }

    fn eval_jsx(&mut self, frame: &mut Frame, el: &'a JSXElement<'a>) -> Val {
        let open = &el.opening_element;
        let (tag, component) = match &open.name {
            JSXElementName::Identifier(id) => (id.name.to_string(), None),
            JSXElementName::IdentifierReference(r) => {
                let name = r.name.as_str();
                let target = match frame.locals.get(name) {
                    Some(Val::Func(f, n)) => Some(Val::Func(*f, n.clone())),
                    Some(Val::Closure(c)) => Some(Val::Closure(*c)),
                    _ => self.ws.resolve(frame.file, name).map(|(f, n)| Val::Func(f, n)),
                };
                (name.to_owned(), target)
            }
            _ => ("?".to_owned(), None),
        };
        let mut items: Vec<(String, Val)> = Vec::new();
        for attr in &open.attributes {
            match attr {
                JSXAttributeItem::Attribute(a) => {
                    let JSXAttributeName::Identifier(n) = &a.name else {
                        continue;
                    };
                    let name = n.name.to_string();
                    let v = match &a.value {
                        Some(JSXAttributeValue::StringLiteral(s)) => self.literal(frame, s.span),
                        Some(JSXAttributeValue::ExpressionContainer(x)) => {
                            x.expression.as_expression().map_or(Val::Unknown, |e| self.eval(frame, e))
                        }
                        Some(JSXAttributeValue::Element(inner)) => self.eval_jsx(frame, inner),
                        Some(JSXAttributeValue::Fragment(fr)) => Val::Data(self.eval_children(frame, &fr.children)),
                        None => Val::Unknown,
                    };
                    // A DOM event prop on an element is a User entry (Rule 6.1, 6.2). Its handler may be
                    // a function made at the module's top level (`onClick={save}`), with a site or without.
                    let wants_site = self.site.is_some() || !self.wanted.is_empty();
                    if self.is_entry_prop(&name) && matches!(v, Val::Closure(_) | Val::Func(..)) {
                        let site = self.line_of(frame.file, a.span.start);
                        // `onClick={openFolder}` can be named `App.tsx:openFolder`, which does
                        // not move when lines above it change (Rule 6.2).
                        let by_name = handler_name(a).map(|h| format!("{}:{h}", self.ws.files.at(frame.file).rel));
                        // An entry with a site runs only that handler, on any element, for its
                        // own event; otherwise DOM events on elements are User entries.
                        let its_event = self.entry_event.as_deref().is_none_or(|e| name.strip_prefix("on").unwrap_or(&name) == e);
                        let (wanted, named) = if !its_event {
                            (false, None)
                        } else if wants_site {
                            // A line site is an inline function's (`onClick={() => …}`); a named
                            // handler is matched by its name only, as discovery offers it.
                            if by_name.is_none() && self.site_match(&site).is_some() {
                                (true, None)
                            } else {
                                let n = by_name.as_deref().and_then(|n| self.site_match(n));
                                (n.is_some(), n)
                            }
                        } else {
                            (component.is_none(), None)
                        };
                        // A site already collected (a component rendered again) makes no new closure;
                        // another event on the same line is another handler. An inline function a site
                        // entry already collected as it was made (`closure`, by its bare site) is not.
                        // A named site is one handler however many elements hand it (`App.tsx:save`). Without
                        // one, a named handler is told apart on its line by its name (`onClick={save}`, `onClick={remove}`).
                        let key = match (&named, &by_name) {
                            (Some(n), _) => n.clone(),
                            (None, Some(n)) => format!("{site} {n}"),
                            (None, None) => site.clone(),
                        };
                        let collected = format!("{key} {name}");
                        if wanted && !self.handler_sites.contains(&collected) && !self.handler_sites.contains(&site) {
                            let closure = match &v {
                                Val::Closure(c) => Some(*c),
                                _ => self.target(v.clone()).map(|t| {
                                    self.closures.push(Closure { def: t.def, file: t.file, box_id: t.box_id, env: t.env, inv: t.inv });
                                    self.closures.len() - 1
                                }),
                            };
                            if let Some(c) = closure {
                                self.handler_sites.insert(collected);
                                self.handlers.push(Handler { closure: c, prop: name.clone(), site, named });
                            }
                        }
                    }
                    items.push((name, v));
                }
                JSXAttributeItem::SpreadAttribute(s) => match self.eval(frame, &s.argument) {
                    Val::Group(inner, ..) => items.extend(inner),
                    v => items.push(("...".into(), v)),
                },
            }
        }
        let kids = self.eval_children(frame, &el.children);
        if let Some(t) = component.and_then(|c| self.target(c)) {
            if !kids.is_empty() {
                items.push(("children".into(), Val::Data(kids)));
            }
            let props = Val::Group(items, frame.file, el.span.start);
            self.call_at = Some((frame.file, el.span.start));
            self.invoke(frame, t, &[props])
        } else {
            let mut deps: BTreeSet<D> = items.iter().flat_map(|(_, v)| v.data()).collect();
            deps.extend(kids);
            let d = self.fresh(frame, el.span.start, deps);
            self.data.at_mut(d).name.get_or_insert_with(|| format!("<{tag}>"));
            Val::one(d)
        }
    }

    // ----- calls -----

    /// The name of a React hook or wrapper when `callee` is one imported from `react`.
    fn hook_name(&self, frame: &Frame, callee: &Expression<'_>) -> Option<String> {
        crate::workspace::react_hook(&self.ws.files.at(frame.file).imports, &|n| frame.locals.contains_key(n), callee)
    }

    /// How the catalog would name `callee`: `(module, function)` for an imported function,
    /// or `("globalThis", "navigator.clipboard.write")` for a global the code does not
    /// define (Rule 6.6).
    fn boundary_name(&self, frame: &Frame, callee: &Expression<'_>) -> Option<(String, String)> {
        let file = self.ws.files.at(frame.file);
        let mut path: Vec<&str> = Vec::new();
        let mut e = callee;
        while let Expression::StaticMemberExpression(m) = e {
            path.push(m.property.name.as_str());
            e = &m.object;
        }
        // `this.end(…)` in a method of `res = Object.create(http.ServerResponse.prototype)`
        // that res does not define: the class's method (Rule 1.13).
        if let Expression::ThisExpression(_) = e
            && let [m] = path.as_slice()
            && let Some(obj) = &frame.class
            && file.box_name(&format!("{obj}.{m}")).is_none()
            && let Some((module, class)) = file.prototypes.get(obj)
        {
            return Some((module.clone(), format!("{class}.{m}")));
        }
        // `this.prismaClient.selectedSlots.findFirst(…)`, `this.#client.responses.create(…)`:
        // the field's written type.
        let private = match e {
            Expression::PrivateFieldExpression(p) if matches!(p.object, Expression::ThisExpression(_)) => {
                Some(format!("#{}", p.field.name))
            }
            _ => None,
        };
        let this_field: Option<(String, &[&str])> = match (&private, e) {
            (Some(f), _) => Some((f.clone(), path.as_slice())),
            (None, Expression::ThisExpression(_)) => path.split_last().map(|(f, rest)| ((*f).to_owned(), rest)),
            _ => None,
        };
        if let Some((field, rest)) = this_field
            && let Some(class) = &frame.class
            && let Some(t) = file.classes.get(class).and_then(|c| c.field_types.get(&field))
        {
            let (module, t) = self.ws.type_name(file, t);
            let mut names: Vec<&str> = rest.to_vec();
            names.reverse();
            names.insert(0, &t);
            return Some((module, names.join(".")));
        }
        let Expression::Identifier(id) = e else {
            return None;
        };
        let root = id.name.as_str();
        // `prisma.eventType.findUnique(…)`, prisma a `PrismaClient`: the value's written type.
        if let Some(Val::Data(ds)) = frame.locals.get(root)
            && let Some((module, t)) = ds.iter().find_map(|d| self.data.at(*d).ty.named.clone())
        {
            let mut names: Vec<&str> = path.clone();
            names.reverse();
            return Some((module, format!("{t}.{}", names.join("."))));
        }
        if frame.locals.contains_key(root) || file.fns.contains_key(root) || file.stores.contains(root) {
            return None;
        }
        path.push(root);
        path.reverse();
        match file.imports.get(root) {
            // An imported function, called directly; a workspace module by its specifier.
            Some(imp) if path.len() == 1 => Some((imp.module.clone(), imp.name.clone())),
            // `mime.contentType(v)`, mime from `require('mime-types')`, `import * as mime` or a
            // default import (`fs.writeFile(…)`, Rule 6.8): the module object, so the path after it.
            Some(imp) if (imp.name == "*" || imp.name == "default") && imp.file.is_none() => {
                path.split_first().map(|(_, rest)| (imp.module.clone(), rest.join(".")))
            }
            // `http.fetch(v)`, `import { client as http } from "sdk"`: the export's own name. A
            // relative import that does not resolve is not a package.
            Some(imp) if imp.file.is_none() && !imp.module.starts_with(['.', '/']) => {
                path.split_first().map(|(_, rest)| (imp.module.clone(), format!("{}.{}", imp.name, rest.join("."))))
            }
            Some(_) => None,
            None => Some(("globalThis".to_owned(), path.join("."))),
        }
    }

    /// The boundary-catalog sink `callee` names, and the function name it is called by (Rule 6.3).
    fn sink(&self, frame: &Frame, callee: &Expression<'_>) -> Option<(Sink, String)> {
        if let Some((module, function)) = self.boundary_name(frame, callee)
            && let Some(s) = self.ws.catalog.sink(&module, &function)
        {
            return Some((s.clone(), function));
        }
        // `context.dispatch(…)`, context a value the code was handed and cannot see into:
        // a sink the catalog names by its method alone, `module = "*"` (Rule 6.14).
        let Expression::StaticMemberExpression(m) = callee else {
            return None;
        };
        let mut e = &m.object;
        while let Expression::StaticMemberExpression(inner) = e {
            e = &inner.object;
        }
        let Expression::Identifier(id) = e.without_parentheses() else {
            return None;
        };
        if !matches!(frame.locals.get(id.name.as_str()), Some(Val::Data(_) | Val::Unknown)) {
            return None;
        }
        let function = m.property.name.to_string();
        let s = self.ws.catalog.sink("*", &function)?;
        // A client whose class implements a catalog interface takes that interface's sink first,
        // as finding use cases does (`q.add` on a `new Mem()` of `Mem implements QueueClient`).
        if let Expression::Identifier(own) = m.object.without_parentheses()
            && let Some(Val::Data(ds)) = frame.locals.get(own.name.as_str())
            && let Some(typed) = self.receiver_sink(ds, &function)
        {
            return Some(typed);
        }
        Some((s.clone(), function))
    }

    /// The function a datum's `name` field held, when it was an object literal of one.
    /// The function an argument names, read without running anything: a local or imported
    /// function, or one held by an object (`handlers.filterCompleted`, Rule 1.21).
    fn peek_fn(&self, frame: &Frame, e: &Expression<'_>) -> Option<Val> {
        match e.without_parentheses() {
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(f @ (Val::Func(..) | Val::Closure(_))) => Some(f.clone()),
                Some(_) => None,
                None => self.ws.resolve(frame.file, id.name.as_str()).map(|(f, n)| Val::Func(f, n)),
            },
            Expression::StaticMemberExpression(m) => {
                let Expression::Identifier(id) = &m.object else {
                    return None;
                };
                match frame.locals.get(id.name.as_str())? {
                    Val::Data(ds) => self.fn_field(ds, &m.property.name),
                    Val::Group(items, ..) => items
                        .iter()
                        .find(|(k, _)| k == m.property.name.as_str())
                        .map(|(_, v)| v.clone())
                        .filter(|v| matches!(v, Val::Func(..) | Val::Closure(_))),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The argument a call entry point says `callee` registers as its handler (Rule 6.15), read
    /// first as discovery reads it (`suggest::entry_point_of`), so a `module = "*"` entry on a
    /// parameter's method names the same argument here; then by the catalog's name for the
    /// call (`boundary_name`), for a receiver known by its type (`this.jobs`, a typed local).
    /// The arguments it may be, in the order the entry lists them (`handler = [1, 2]`).
    fn entry_point_handler(&self, frame: &Frame, callee: &Expression<'_>) -> Option<&[usize]> {
        fn handler(p: &EntryPoint) -> Option<&[usize]> {
            match p {
                EntryPoint::Call { handler, .. } => Some(handler.indexes()),
                _ => None,
            }
        }
        let file = self.ws.files.at(frame.file);
        let is_local = |root: &str| frame.locals.contains_key(root);
        let read = crate::suggest::entry_point_of(self.ws, file, frame.class.as_deref(), is_local, |_| None, callee).map(|(p, _)| p);
        // Discovery reads a typed receiver by its type: a `module = "*"` entry is the one only
        // when it comes before every entry that type matches, in the catalog's order.
        if let Some(p) = read
            && !matches!(p, EntryPoint::Call { module, .. } if module == "*")
        {
            return handler(p);
        }
        let typed = self.boundary_name(frame, callee).and_then(|(module, function)| {
            let path: Vec<&str> = function.split('.').collect();
            self.ws.catalog.entry_point.iter().find(|p| p.calls(Some(&module), &path))
        });
        let at = |p: &&EntryPoint| self.ws.catalog.entry_point.iter().position(|q| std::ptr::eq(q, *p));
        // On a tie (the same entry) the first, discovery's.
        handler([read, typed].into_iter().flatten().min_by_key(at)?)
    }

    /// Whether argument `i` of a call is a function: made there, or one it names (`peek_fn`), unless an earlier
    /// argument assigns that name what is no function (`(cb = null, 'x'), cb`), as discovery reads it.
    fn hands_fn(&self, frame: &Frame, args: &[Argument<'_>], i: usize) -> bool {
        let rebound = |e: &Expression<'_>| matches!(e.without_parentheses(), Expression::Identifier(id) if crate::suggest::rebound_before(self.ws, frame.file, args, i, &id.name));
        crate::suggest::handler_arg(args, i)
            .is_some_and(|e| crate::suggest::function_start(e).is_some() || (self.peek_fn(frame, e).is_some() && !rebound(e)))
    }

    /// A DOM event prop (Rule 6.1), or a prop a catalog entry point names (`props = "action"`,
    /// Rule 6.15), as discovery reads it.
    fn is_entry_prop(&self, name: &str) -> bool {
        is_entry_prop(self.ws.catalog, name)
    }

    /// `candidate` when it is the entry's site, or one of the sites a shared setup collects.
    fn site_match(&self, candidate: &str) -> Option<String> {
        (self.site.as_deref() == Some(candidate) || self.wanted.contains(candidate)).then(|| candidate.to_owned())
    }

    fn fn_field(&self, ds: &BTreeSet<D>, name: &str) -> Option<Val> {
        let [d] = ds.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        self.fn_fields.get(d)?.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    /// What an argument names, for a sink's target: a string as written, or the name it was
    /// read by (`QueueName.SocialIngestionFilter`, or a parameter given it) (Rule 6.14).
    fn arg_name(&self, frame: &Frame, args: &[Argument<'_>], i: Option<usize>) -> Option<String> {
        self.expr_name(frame, args.get(i?).and_then(Argument::as_expression))
    }

    /// What an expression names, for a sink's target: a string whole, in kebab case (`"billing.digest"` is
    /// `billing-digest`), or the name it was read by.
    fn expr_name(&self, frame: &Frame, e: Option<&Expression<'_>>) -> Option<String> {
        match e?.without_parentheses() {
            Expression::StringLiteral(s) => s.value.as_str().map(kebab_name),
            other => self.path_of(frame, other),
        }
    }

    /// A `[[callback]]` call at `start`: each function among `args` runs, given a value of the
    /// function's type, and the call is what they return; `None` when it was given no function (Rule 6.11).
    fn run_callbacks(&mut self, frame: &mut Frame, module: &str, function: &str, args: &[Val], start: u32) -> Option<Val> {
        let ty = function.split('.').next().unwrap_or(function).to_owned();
        let mut out = BTreeSet::new();
        let mut ran = false;
        for a in args {
            if let Some(t) = self.target(a.clone()) {
                let given = self.fresh(frame, start, BTreeSet::new());
                self.data.at_mut(given).ty.named = Some((module.to_owned(), ty.clone()));
                self.call_at = Some((frame.file, start));
                out.extend(self.invoke(frame, t, &[Val::one(given)]).data());
                ran = true;
            }
        }
        ran.then_some(Val::Data(out))
    }

    /// The entry a method of `receiver` falls under by the receiver's type: `(module, "Type.method")`
    /// when a fluent, sink, handler, exchange or callback entry names it (Rule 6.12).
    fn typed_entry(&self, receiver: &BTreeSet<D>, method: &str) -> Option<(String, String)> {
        let (module, ty) = receiver.iter().find_map(|d| self.data.at(*d).ty.named.clone())?;
        let function = format!("{ty}.{method}");
        let cat = &self.ws.catalog;
        let covered = cat.fluent(&module, &function)
            || cat.sink(&module, &function).is_some()
            || cat.handler(&module, &function).is_some()
            || cat.actor(&module, &function).is_some()
            || cat.callback(&module, &function);
        covered.then_some((module, function))
    }

    /// The target a typed sink names by its argument (Rule 6.14), read without running anything: a typed
    /// method reads it before its arguments run, a mutator-named one after (they ran to find the store).
    #[expect(clippy::option_option, reason = "as `sink_target`: None, no sink call; Some(None), one naming no target")]
    fn typed_sink_target(&self, frame: &Frame, c: &CallExpression<'_>, module: &str, function: &str) -> Option<Option<String>> {
        let target_arg = self.ws.catalog.sink(module, function)?.target_arg;
        target_arg.map(|_| self.arg_name(frame, &c.arguments, target_arg))
    }

    /// A call `typed_entry` covers, its receiver and arguments already evaluated.
    #[expect(clippy::option_option, reason = "`named` becomes `sink_target`, which tells no sink call from one naming no target")]
    fn typed_call(
        &mut self,
        frame: &mut Frame,
        c: &'a CallExpression<'a>,
        (module, function): (&str, &str),
        receiver: BTreeSet<D>,
        args: &[Val],
        named: Option<Option<String>>,
    ) -> Val {
        if let Some(entry) = self.ws.catalog.fluent_entry(module, function).cloned() {
            self.hit(frame, "fluent", &entry.module, &entry.function, c.span.start);
            return Val::Data(receiver);
        }
        if let Some(sk) = self.ws.catalog.sink(module, function).cloned() {
            self.hit(frame, "sink", &sk.module, &sk.function, c.span.start);
            self.sink_target = named;
            return self.sink_call(frame, &sk, function, args, c.span.start, &receiver);
        }
        if let Some(h) = self.ws.catalog.handler(module, function).cloned() {
            self.hit(frame, "handler", &h.module, &h.function, c.span.start);
            // The handler is called later, by the framework: here it only learns its
            // parameters' types, and does not run as part of the setup.
            let mut fns = Vec::new();
            for a in args {
                match (a, &h.option) {
                    (Val::Closure(cl), None) => fns.push(*cl),
                    (Val::Group(items, ..), Some(key)) => {
                        for (k, v) in items {
                            if k == key
                                && let Val::Closure(cl) = v
                            {
                                fns.push(*cl);
                            }
                        }
                    }
                    _ => {}
                }
            }
            for cl in fns {
                self.param_types.insert(cl, (h.module.clone(), h.params.clone()));
            }
            return Val::Unknown;
        }
        // `new Store().get(p)`: an exchange or callback entry covers the call by type too.
        if let Some(entry) = self.ws.catalog.exchange_entry(module, function).cloned() {
            self.hit(frame, "exchange", &entry.module, &entry.function, c.span.start);
            return self.ask_actor(frame, &entry.actor, function, args, c.span.start);
        }
        if let Some(entry) = self.ws.catalog.callback_entry(module, function).cloned() {
            self.hit(frame, "callback", &entry.module, &entry.function, c.span.start);
        }
        if let Some(out) = self.run_callbacks(frame, module, function, args, c.span.start) {
            return out;
        }
        // Only a callback entry is left (`typed_entry` found one), and the call was handed no function
        // to run: it is still covered, and the asker makes the result from what it handed over.
        let mut deps = receiver;
        deps.extend(args.iter().flat_map(Val::data));
        let result = self.fresh(frame, c.span.start, deps);
        let method = function.rsplit('.').next().unwrap_or(function);
        self.data.at_mut(result).hint.get_or_insert_with(|| format!("{method}()"));
        Val::one(result)
    }

    /// Lists a call that no catalog entry covers and nothing in the code runs, unless the
    /// catalog dismisses it: a call to an outside package, or a method of a value typed by a
    /// workspace interface that nothing implements (`providers.hubspot.createDeal`, named by
    /// package and type as the catalog names it). Globals, workspace functions and methods of
    /// the code's own values are not listed (design: Teaching Flowmap).
    /// `args` are the spans of what the call is given as written: its arguments, or a tagged template's values.
    /// `named` is the callee's `call_name`, read before the arguments run, as the receiver is
    /// (`client.request((client = other))` is the first client's call). `call` is the call and the
    /// values its arguments gave when it ran, for the functions a use case could start from and the
    /// one an entry point registers; a tagged template has none.
    /// Returns the index of the argument an entry point registers, which the caller does not run (Rule 6.15).
    fn note_unknown(
        &mut self,
        frame: &Frame,
        callee: &Expression<'_>,
        named: Option<(String, String, bool)>,
        args: &[Span],
        start: u32,
        call: Option<(&CallExpression<'_>, &[Val])>,
    ) -> Option<usize> {
        let (module, function, by_type) = named?;
        let package = !module.is_empty() && module != "globalThis" && !module.starts_with('.') && !module.starts_with('/');
        // A workspace type's method reaches here only when the walk found nothing to run; a
        // workspace package whose entry does not resolve is not an outside one, though a type
        // it declares is named by the package (one exporting only subpaths, Rule 1.20).
        let seam = || by_type && self.ws.declares_method(&module, &function);
        let listed = package
            && match self.ws.resolve_module(frame.file, &module) {
                None => !self.ws.is_workspace_specifier(&module) || (self.ws.is_package(&module) && seam()),
                Some(_) => seam(),
            };
        if !listed {
            return None;
        }
        if let Some(entry) = self.ws.catalog.ignore_entry(&module, &function).cloned() {
            self.hit(frame, "ignore", &entry.module, &entry.function, start);
            return None;
        }
        // A call that registers a use case's start is known: Find use cases lists what it
        // registers (Rule 6.15). Only when it is handed a function where the entry point says:
        // `db.query(sql)` matches tRPC's `*.query` but registers nothing. Read as the value the
        // call was handed, after its arguments ran: `schedule("x", cb, (cb = null))` hands `cb`.
        let path: Vec<&str> = function.split('.').collect();
        // The first entry that matches, as discovery takes it (`suggest::entry_point_of`).
        // The function it registers runs later, not in this call: the caller does not run it here.
        if let Some(EntryPoint::Call { handler, .. }) = self.ws.catalog.entry_point.iter().find(|p| p.calls(Some(&module), &path))
            && let Some((c, vals)) = call
            && let Some(registered) = first_handed_fn(handler.indexes(), &c.arguments, vals)
        {
            return Some(registered);
        }
        let keys = crate::unknown::widen(crate::unknown::package_root(&module), &function);
        let exact = keys.first().cloned()?;
        let site = self.line_of(frame.file, start);
        // As written, on one line, so a person can point at an argument (design: Teaching Flowmap).
        let file = self.ws.files.at(frame.file);
        let text = |span: Span| crate::unknown::one_line(file.source(span));
        let args = args.iter().map(|a| text(*a)).collect();
        let callee = text(callee.span());
        let starts = call.map_or_else(Vec::new, |(c, handed)| self.starts(frame, c, handed));
        // Reached again, the call may be handed a function where it had none: one start per
        // argument, the first function found keeps it. Another call on the line to the same
        // callee is written otherwise: the row shows the first, so the other's starts stay out.
        let u = match self.unknown.entry((site.clone(), exact)) {
            btree_map::Entry::Vacant(e) => {
                e.insert(crate::unknown::UnknownCall { site, box_id: frame.box_id.clone(), keys, callee, args, starts: Vec::new() })
            }
            btree_map::Entry::Occupied(e) if e.get().callee == callee && e.get().args == args => e.into_mut(),
            btree_map::Entry::Occupied(_) => return None,
        };
        for s in starts {
            if !u.starts.iter().any(|t| t.arg == s.arg) {
                u.starts.push(s);
            }
        }
        u.starts.sort_by_key(|s| s.arg);
        None
    }

    /// The package and name a call is looked up by: an import's, or a value's type's; and
    /// whether a type named it (the receiver's, or a name whose root is no imported one).
    fn call_name(&self, frame: &Frame, callee: &Expression<'_>, receiver: &BTreeSet<D>) -> Option<(String, String, bool)> {
        let typed = || {
            let Expression::StaticMemberExpression(m) = callee else {
                return None;
            };
            let (module, ty) = receiver.iter().find_map(|d| self.data.at(*d).ty.named.clone())?;
            Some((module, format!("{ty}.{}", m.property.name)))
        };
        let Some((module, function)) = self.boundary_name(frame, callee) else {
            // Named by the receiver's type, whatever the chain starts at: `wrap(provider).createQueue(…)`.
            let (module, function) = typed()?;
            return Some((module, function, true));
        };
        let mut root = callee.without_parentheses();
        loop {
            root = match root {
                Expression::StaticMemberExpression(m) => m.object.without_parentheses(),
                Expression::PrivateFieldExpression(p) => p.object.without_parentheses(),
                Expression::ComputedMemberExpression(m) => m.object.without_parentheses(),
                Expression::CallExpression(c) => c.callee.without_parentheses(),
                _ => break,
            };
        }
        // A parameter or local of the import's name hides it: `main(provider: QueueProvider)` was named by its type.
        let by_type = !matches!(root, Expression::Identifier(id)
            if !frame.locals.contains_key(id.name.as_str()) && self.ws.files.at(frame.file).imports.contains_key(id.name.as_str()));
        Some((module, function, by_type))
    }

    /// The package and name of a call to a method a workspace interface declares and nothing
    /// runs (Rule 1.20).
    fn seam_call(&self, frame: &Frame, callee: &Expression<'_>, receiver: &BTreeSet<D>) -> Option<(String, String)> {
        let (module, function, by_type) = self.call_name(frame, callee, receiver)?;
        // A package that exports only subpaths has no root entry, and is a workspace package all the same.
        (by_type
            && (self.ws.resolve_module(frame.file, &module).is_some() || self.ws.is_package(&module))
            && self.ws.declares_method(&module, &function))
        .then_some((module, function))
    }

    /// How a use case would start from each function `c` is handed (design: Teaching Flowmap):
    /// a workspace function is its own entry; any other is the box that made it, at the site
    /// the walk would find it by (Rule 6.10): the call's key when the call is handed that one
    /// function and makes it, else the function's line. A site finds the first function the
    /// walk meets there, in any call, known or not: a key finds the first function its call is
    /// handed (`start_keys`), a line the first function made on it (`made`). A line or key is
    /// offered only to the function that owns it (Rule 6.16). An object argument holding one
    /// function (`route({ url, handler })`), written in the call or kept in a variable first, is
    /// that function at that argument; one holding more offers none.
    fn starts(&mut self, frame: &Frame, c: &CallExpression<'_>, handed: &[Val]) -> Vec<crate::unknown::Start> {
        self.read_jsx_handlers(frame.file);
        let is_fn = |v: &&Val| matches!(v, Val::Func(..) | Val::Closure(_));
        let handed: Vec<Option<Val>> = handed
            .iter()
            .map(|v| match v {
                Val::Group(items, ..) => match items.iter().map(|(_, v)| v).filter(is_fn).collect::<Vec<_>>()[..] {
                    [f] => Some(f),
                    _ => None,
                },
                // An object kept in a variable first: its functions are the datum's `fn_fields`.
                Val::Data(ds) => match (ds.len(), ds.first().and_then(|d| self.fn_fields.get(d)).map(Vec::as_slice)) {
                    (1, Some([(_, f)])) => Some(f).filter(is_fn),
                    _ => None,
                },
                v => Some(v).filter(is_fn),
            })
            .map(Option::<&Val>::cloned)
            .zip(&c.arguments)
            // A spread of an array written with one function (`...[job => save(job)]`) hands that function, which the
            // array's datum does not carry: the closure made there, the latest.
            .map(|(v, a)| v.or_else(|| self.spread_fn(frame.file, a)))
            .collect();
        let Some(first) = handed.iter().position(Option::is_some) else {
            return Vec::new();
        };
        let alone = handed.iter().flatten().count() == 1;
        let place = |i: usize| {
            let cl = self.closures.at(i);
            (cl.file, cl.def.span_start())
        };
        let keyed = self.call_key(frame, c).map(|k| format!("{}:{k}", self.ws.files.at(frame.file).rel)).filter(|k| {
            alone
                && matches!(handed.get(first), Some(Some(Val::Closure(i)))
                    if self.start_keys.get(k) == Some(&Some(place(*i)))
                        && !self.decided.contains(&self.closures.at(*i).box_id)
                        && !self.cycled.contains(&self.closures.at(*i).box_id)
                        && !self.depth_cut.contains(&self.closures.at(*i).box_id)
                        && !self.jsx_handler_named(frame.file, k))
        });
        for v in handed.iter().flatten() {
            if let Val::Closure(i) = v {
                self.read_jsx_handlers(self.closures.at(*i).file);
            }
        }
        let mut out = Vec::new();
        for (arg, v) in handed.iter().enumerate() {
            match v {
                Some(Val::Func(file, name)) => out.push(crate::unknown::Start { arg, entry: self.ws.box_id(*file, name), site: None }),
                Some(Val::Closure(i)) if self.deferred_closures.contains(i) => {}
                Some(Val::Closure(i)) => {
                    let cl = self.closures.at(*i);
                    let (at, cl_end) = ((cl.file, cl.def.span_start()), cl.def.span_end());
                    // A decided box runs another branch as an entry, which may call a function written on
                    // this line: any other function on it may come first (Rule 6.16).
                    let cut = self.cycled.contains(&cl.box_id) || self.depth_cut.contains(&cl.box_id) || self.decided.contains(&cl.box_id);
                    let site = if arg == first && keyed.is_some() {
                        keyed.clone()
                    } else {
                        // Another function the line may find first: one a pruned branch makes, a prop's handler, or one a cut skipped.
                        let shared =
                            self.shares_pruned_line(*i) || self.jsx_claims_line(at.0, at.1) || (cut && self.line_has_other_fn(at, cl_end));
                        (self.first_on_line(at) && !shared).then(|| self.line_of(at.0, at.1))
                    };
                    if let Some(site) = site {
                        out.push(crate::unknown::Start { arg, entry: self.closures.at(*i).box_id.clone(), site: Some(site) });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The function a spread argument's written array holds, when it holds one and nothing else could be one
    /// (`...[job => save(job)]`): the latest closure the walk made there.
    fn spread_fn(&self, file: usize, a: &Argument<'_>) -> Option<Val> {
        let Argument::SpreadElement(s) = a else { return None };
        let Expression::ArrayExpression(arr) = s.argument.without_parentheses() else { return None };
        let [ArrayExpressionElement::ArrowFunctionExpression(_) | ArrayExpressionElement::FunctionExpression(_)] = arr.elements.as_slice()
        else {
            return None;
        };
        let start = arr.elements.first().map(GetSpan::span)?.start;
        let i = self.closures.iter().rposition(|cl| cl.file == file && cl.def.span_start() == start)?;
        Some(Val::Closure(i))
    }

    /// Whether a DOM event or entry-point prop anywhere in `file` hands a function by the name a
    /// key site (`app.tsx:save`) gives: a site walk would collect that handler too, so the key is
    /// not one function's (Rule 6.16). Read from the text (`read_jsx_handlers`, which `starts`
    /// runs first), so the walk's order does not matter.
    fn jsx_handler_named(&self, file: usize, key: &str) -> bool {
        let rel = self.ws.files.at(file).rel.as_str();
        key.strip_prefix(rel)
            .and_then(|k| k.strip_prefix(':'))
            .is_some_and(|name| self.jsx_handlers.get(&file).is_some_and(|names| names.contains(name)))
    }

    /// Reads `file`'s entry-prop handler names (`jsx_handlers`), once a run: the catalog is fixed.
    fn read_jsx_handlers(&mut self, file: usize) {
        if self.jsx_handlers.contains_key(&file) {
            return;
        }
        let mut v = JsxHandlers::default();
        v.visit_program(self.ws.files.at(file).program);
        let names = v.named.into_iter().filter(|(prop, _)| self.is_entry_prop(prop)).map(|(_, h)| h).collect();
        let lines = v.by_line.into_iter().filter(|(prop, _)| self.is_entry_prop(prop)).map(|(_, at)| at).collect();
        self.jsx_handlers.insert(file, names);
        self.jsx_lines.insert(file, lines);
    }

    /// Whether a prop on the line of byte `start` of `file` hands a handler a line site finds by that line
    /// (`jsx_lines`): a site walk would collect it too, so the line is not one function's (Rule 6.16).
    fn jsx_claims_line(&self, file: usize, start: u32) -> bool {
        self.line_bounds(file, start)
            .is_some_and(|(from, to)| self.jsx_lines.get(&file).is_some_and(|at| at.iter().any(|a| (from..to).contains(a))))
    }

    /// Whether the function made at `at` is the first the walk made on its line, so the line
    /// finds it (Rule 6.16).
    fn first_on_line(&self, at: (usize, u32)) -> bool {
        let (file, start) = at;
        let Some((from, to)) = self.line_bounds(file, start) else {
            return false;
        };
        self.made.range((file, from)..(file, to)).min_by_key(|(_, order)| **order).map(|(made, _)| *made) == Some(at)
    }

    /// Whether a function other than the one made at `at` (ending at byte `end`) starts on its line
    /// in the text: walked as an entry, a box above a recursion or depth cut runs what the cut
    /// skipped, and a decided box another branch, so a function there may be the first made on the
    /// line (Rule 6.16). Functions inside it do not count: they are made only once it runs.
    fn line_has_other_fn(&mut self, at: (usize, u32), end: usize) -> bool {
        let (file, start) = at;
        let Some((from, to)) = self.line_bounds(file, start) else {
            return true;
        };
        let starts = self.fn_starts.entry(file).or_insert_with(|| {
            let mut v = FnStarts(Vec::new());
            v.visit_program(self.ws.files.at(file).program);
            v.0.sort_unstable();
            v.0
        });
        let first = starts.partition_point(|s| *s < from);
        starts
            .get(first..)
            .unwrap_or_default()
            .iter()
            .take_while(|s| **s < to)
            .any(|s| *s < start || usize::try_from(*s).is_ok_and(|s| s >= end))
    }

    /// Whether closure `i`'s box was decided and a function a branch it skipped starts on the
    /// closure's line: walked as an entry, that branch runs and its function may be the first there
    /// (Rule 6.16).
    fn shares_pruned_line(&self, i: usize) -> bool {
        let cl = self.closures.at(i);
        self.decided.contains(&cl.box_id)
            && self
                .line_bounds(cl.file, cl.def.span_start())
                .is_some_and(|(from, to)| self.pruned.range((cl.file, from)..(cl.file, to)).next().is_some())
    }

    /// The start and end of the line holding byte `start` of `file`.
    fn line_bounds(&self, file: usize, start: u32) -> Option<(u32, u32)> {
        let text = self.ws.files.at(file).text;
        let (before, after) = text.split_at_checked(start as usize)?;
        let from = before.rfind('\n').map_or(0, |i| i + 1);
        let to = after.find('\n').map_or(text.len(), |i| before.len() + i);
        Some((u32::try_from(from).ok()?, u32::try_from(to).ok()?))
    }

    /// The actor the catalog says answers `callee` (Rule 6.7).
    fn answering_actor(&self, frame: &Frame, callee: &Expression<'_>) -> Option<(crate::catalog::ActorCall, String)> {
        let (module, function) = self.boundary_name(frame, callee)?;
        let entry = self.ws.catalog.exchange_entry(&module, &function)?.clone();
        Some((entry, function))
    }

    /// Notes that the catalog entry `kind` `module` `function` was applied at `start`.
    fn hit(&mut self, frame: &Frame, kind: &'static str, module: &str, function: &str, start: u32) {
        self.hits.insert(HitAt {
            file: frame.file,
            start,
            kind,
            module: module.to_owned(),
            function: function.to_owned(),
            box_id: frame.box_id.clone(),
        });
    }

    /// The module an expression names without running anything: `import("./x")`,
    /// awaited or in parentheses, or a local holding one.
    fn module_of(&self, frame: &Frame, e: &Expression<'_>) -> Option<usize> {
        match e {
            Expression::ImportExpression(i) => match &i.source {
                Expression::StringLiteral(spec) => self.ws.resolve_module(frame.file, spec.value.as_str().unwrap_or("")),
                _ => None,
            },
            Expression::AwaitExpression(a) => self.module_of(frame, &a.argument),
            Expression::ParenthesizedExpression(p) => self.module_of(frame, &p.expression),
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(Val::Module(f)) => Some(*f),
                _ => None,
            },
            _ => None,
        }
    }

    /// A function a module exports, by name; anything else is not followed.
    fn export(&self, file: usize, name: &str) -> Val {
        match self.ws.resolve(file, name) {
            Some((f, n)) => Val::Func(f, n),
            None => Val::Unknown,
        }
    }

    /// A written type, with the interfaces and aliases its file declares expanded, and
    /// the module of a name it imports (Rule 1.15).
    fn ann_ty_in(&self, file: usize, a: Option<&TSTypeAnnotation<'_>>) -> Ty {
        a.as_ref().map_or_else(Ty::default, |a| self.ty_in(file, &a.type_annotation, 0))
    }

    /// The members an interface or type literal declares, each with its type.
    fn members_ty(&self, file: usize, sigs: &[TSSignature<'_>], depth: u8) -> Ty {
        let mut out = Ty::default();
        for m in sigs {
            if let TSSignature::TSPropertySignature(p) = m
                && let Some(k) = key_name(&p.key)
            {
                let mut mt = p.type_annotation.as_ref().map_or_else(Ty::default, |a| self.ty_in(file, &a.type_annotation, depth + 1));
                mt.optional |= p.optional;
                out.members.insert(k, mt);
            }
        }
        out
    }

    /// The type a name in `file` stands for: an interface or alias it declares, or a type
    /// it imports, by module and name (Rule 1.15).
    fn ty_named(&self, file: usize, name: &str) -> Ty {
        use crate::workspace::TypeDef;
        let f = self.ws.files.at(file);
        match f.types.get(name) {
            Some(TypeDef::Alias(t)) => self.ty_in(file, t, 1),
            Some(TypeDef::Interface(i)) => self.members_ty(file, &i.body.body, 1),
            None => Ty { named: Some(self.ws.type_name(f, name)), class: self.ws.resolve_class(file, name), ..Ty::default() },
        }
    }

    fn ty_in(&self, file: usize, t: &TSType<'_>, depth: u8) -> Ty {
        use crate::workspace::{MAX_ALIAS_DEPTH, TypeDef};
        let f = self.ws.files.at(file);
        let members_of = |sigs: &[TSSignature<'_>], depth: u8| self.members_ty(file, sigs, depth);
        match t {
            TSType::TSTypeReference(r) => {
                let TSTypeName::IdentifierReference(id) = &r.type_name else {
                    return Ty::default();
                };
                let name = id.name.as_str();
                match f.types.get(name) {
                    Some(TypeDef::Alias(t)) if depth < MAX_ALIAS_DEPTH => self.ty_in(file, t, depth + 1),
                    Some(TypeDef::Interface(i)) if depth < MAX_ALIAS_DEPTH => members_of(&i.body.body, depth),
                    Some(_) => Ty::default(),
                    None => Ty { named: Some(self.ws.type_name(f, name)), class: self.ws.resolve_class(file, name), ..Ty::default() },
                }
            }
            TSType::TSUnionType(u) => {
                let mut out = Ty::default();
                let mut named = Vec::new();
                let mut classes = Vec::new();
                for m in &u.types {
                    match m {
                        TSType::TSUndefinedKeyword(_) | TSType::TSNullKeyword(_) => out.optional = true,
                        other => {
                            let inner = self.ty_in(file, other, depth);
                            out.members.extend(inner.members);
                            named.extend(inner.named);
                            classes.extend(inner.class);
                        }
                    }
                }
                if named.len() == 1 {
                    out.named = named.pop();
                }
                if classes.len() == 1 {
                    out.class = classes.pop();
                }
                out
            }
            TSType::TSParenthesizedType(p) => self.ty_in(file, &p.type_annotation, depth),
            TSType::TSTypeLiteral(lit) => members_of(&lit.members, depth),
            _ => Ty::default(),
        }
    }

    /// The class of the object `e` names: `this` in a method, or a local that holds an
    /// object made by `new C()` (Rule 1.11).
    fn class_of(&self, frame: &Frame, e: &Expression<'_>) -> Option<(usize, String)> {
        match e.without_parentheses() {
            Expression::ThisExpression(_) => {
                let class = frame.class.clone()?;
                self.ws.files.at(frame.file).classes.contains_key(&class).then_some((frame.file, class))
            }
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(Val::Data(ds)) => ds
                    .iter()
                    .find_map(|d| self.data.at(*d).class.clone())
                    .or_else(|| ds.iter().find_map(|d| self.data.at(*d).ty.class.clone())),
                _ => None,
            },
            // `this.#llmClient`, `providers.openai`: the class the field holds.
            Expression::StaticMemberExpression(_) | Expression::PrivateFieldExpression(_) => {
                let (obj, field) = member_of(e)?;
                let (cf, class) = self.class_of(frame, obj)?;
                self.field_class(cf, &class, &field)
            }
            _ => None,
        }
    }

    /// Whether the object `e` names came from outside the box: a local whose data the box did not make, or a
    /// member of one (`w`, `w.jobs` for a parameter `w`). `this` and its fields have the class's own. Walked as an entry,
    /// the box may know neither its class nor its functions (`fn_fields`).
    fn received_class(&self, frame: &Frame, e: &Expression<'_>) -> bool {
        match e.without_parentheses() {
            Expression::Identifier(id) => matches!(frame.locals.get(id.name.as_str()), Some(Val::Data(ds))
                if ds.iter().all(|d| self.data.at(*d).created_in.as_deref() != Some(frame.box_id.as_str()))),
            Expression::StaticMemberExpression(_) | Expression::PrivateFieldExpression(_) => {
                member_of(e).is_some_and(|(obj, _)| self.received_class(frame, obj))
            }
            _ => false,
        }
    }

    /// The workspace class a field holds: the one class the code puts in it with `new`, or
    /// the class its written type names.
    /// A field given `new` and something else (`router ?? new Simple()`) holds no one class:
    /// the call goes through every value, with a gap (Rule 1.11).
    fn field_class(&self, cf: usize, class: &str, field: &str) -> Option<(usize, String)> {
        let values = self.ws.field_values(cf, class, field);
        let news: Vec<_> = values
            .iter()
            .filter_map(|(vf, v)| match v {
                FieldValue::New(n) => self.ws.resolve_class(*vf, n),
                _ => None,
            })
            .collect();
        if let Some(first) = news.first() {
            let one = news.iter().all(|k| k == first) && news.len() == values.len();
            return one.then(|| first.clone());
        }
        let t = self.ws.files.at(cf).classes.get(class)?.field_types.get(field)?;
        self.ws.resolve_class(cf, t)
    }

    /// A field read holds an object of the field's class, when it has one: the tag goes
    /// with the data into the calls it is given.
    fn tag_field_class(&mut self, frame: &Frame, e: &Expression<'_>, v: &Val) {
        if let Some(k) = self.class_of(frame, e) {
            for d in v.data() {
                if self.data.at(d).class.is_none() {
                    self.data.at_mut(d).class = Some(k.clone());
                }
            }
        }
        // `const { crmClient } = this.#config`: the field's written type gives the value
        // its members, so what is destructured from it is typed too (Rule 1.15).
        let Some((obj, field)) = member_of(e) else {
            return;
        };
        let Some((cf, class)) = self.class_of(frame, obj) else {
            return;
        };
        let Some(t) = self.ws.files.at(cf).classes.get(&class).and_then(|c| c.field_types.get(&field)) else {
            return;
        };
        let ty = self.ty_named(cf, &t.clone());
        for d in v.data() {
            self.give_ty(d, &ty);
        }
    }

    /// The getter box a member read runs, when its object's class has one.
    fn getter_of(&self, frame: &Frame, e: &Expression<'_>) -> Option<(usize, String)> {
        let (obj, name) = member_of(e)?;
        let (cf, class) = self.class_of(frame, obj)?;
        let (f, m) = self.ws.method(cf, &class, &name)?;
        self.ws.files.at(f).getters.contains(&m).then_some((f, m))
    }

    /// Whether `this.field` is a field the code gives a workspace function.
    fn function_field(&self, frame: &Frame, e: &Expression<'_>) -> bool {
        let Some((obj, name)) = member_of(e) else {
            return false;
        };
        if !matches!(obj.without_parentheses(), Expression::ThisExpression(_)) {
            return false;
        }
        let Some((cf, class)) = self.class_of(frame, obj) else {
            return false;
        };
        self.ws.method(cf, &class, &name).is_none()
            && self
                .ws
                .field_values(cf, &class, &name)
                .iter()
                .any(|(vf, v)| matches!(v, FieldValue::Name(n) if self.ws.resolve(*vf, n).is_some()))
    }

    /// The functions `this.field` may hold, as a value to pass on.
    fn field_functions(&self, frame: &Frame, e: &Expression<'_>) -> Val {
        let Some((obj, name)) = member_of(e) else {
            return Val::Unknown;
        };
        let Some((cf, class)) = self.class_of(frame, obj) else {
            return Val::Unknown;
        };
        let mut fns = Vec::new();
        let mut unknown = false;
        for (vf, v) in self.ws.field_values(cf, &class, &name) {
            match &v {
                FieldValue::Name(n) => match self.ws.resolve(vf, n) {
                    Some(f) if !fns.contains(&f) => fns.push(f),
                    Some(_) => {}
                    None => unknown = true,
                },
                _ => unknown = true,
            }
        }
        Val::OneOf(fns, unknown)
    }

    /// An exchange with the actor that answers a call (Rule 6.7). The actor makes its
    /// answer from what it was given: the slice keeps the request.
    fn ask_actor(&mut self, frame: &mut Frame, actor: &str, function: &str, args: &[Val], at: u32) -> Val {
        let given = self.shown_args(frame, args);
        let d = self.datum(self.site(frame.file, at));
        let request: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
        self.data.at_mut(d).deps.extend(request.into_iter().filter(|x| *x != d));
        self.idents.forget(d);
        self.data.at_mut(d).hint.get_or_insert_with(|| format!("{}()", function.rsplit('.').next().unwrap_or(function)));
        let line = format!("actor {actor} : answers {function}");
        if !self.actors.contains(&line) {
            self.actors.push(line);
        }
        let conds = frame.conds.clone();
        self.exchange_when(&frame.box_id, &format!("actor:{actor}"), given, BTreeSet::from([d]), &conds);
        if let Some(x) = self.exchanges.last_mut() {
            x.function = Some(function.to_owned());
        }
        frame.inset.insert(d);
        Val::one(d)
    }

    /// Calls each function a field may hold; a gap when it may hold others.
    fn call_one_of(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>, fns: Vec<(usize, String)>, unknown: bool, args: &[Val]) -> Val {
        let mut out = BTreeSet::new();
        let mut called = false;
        for (f, n) in fns {
            if let Some(t) = self.target(Val::Func(f, n)) {
                self.call_at = Some((frame.file, c.span.start));
                out.extend(self.invoke(frame, t, args).data());
                called = true;
            }
        }
        let gap = (unknown || !called).then(|| self.dispatch_gap(frame, c));
        if !called {
            // `this.#limit(() => this.#createResponse(…))`: a function handed to a callee the
            // walk cannot see still runs, and its result is the call's (Rule 1.12).
            let mut ran = BTreeSet::new();
            for a in args {
                if let Some(t) = self.target(a.clone()) {
                    self.call_at = Some((frame.file, c.span.start));
                    ran.extend(self.invoke(frame, t, &[]).data());
                }
            }
            if ran.is_empty() {
                return Val::one(self.opaque_after(frame, c.span.start, gap));
            }
            self.keep_gap(&ran, gap);
            return Val::Data(ran);
        }
        self.keep_gap(&out, gap);
        Val::Data(out)
    }

    /// The opaque result of a call, its gap kept by it when there is one (`gap_data`).
    fn opaque_after(&mut self, frame: &Frame, start: u32, gap: Option<(String, String)>) -> D {
        match gap {
            Some(gap) => self.opaque_of_gap(frame, start, gap),
            None => self.opaque(frame, start),
        }
    }

    /// A partly followed call's gap, kept by each datum it returns that has none of its own
    /// (`gap_data`): an inner call's gap explains that datum better.
    fn keep_gap(&mut self, data: &BTreeSet<D>, gap: Option<(String, String)>) {
        if let Some(gap) = gap {
            for d in data {
                self.gap_data.entry(*d).or_insert_with(|| gap.clone());
            }
        }
    }

    /// The setter box an assignment runs: `c.res = r`.
    fn setter_of(&self, frame: &Frame, t: &AssignmentTarget<'_>) -> Option<(usize, String)> {
        let (obj, name) = match t {
            AssignmentTarget::StaticMemberExpression(m) => (&m.object, m.property.name.to_string()),
            AssignmentTarget::PrivateFieldExpression(m) => (&m.object, format!("#{}", m.field.name)),
            _ => return None,
        };
        let (cf, class) = self.class_of(frame, obj)?;
        self.ws.method(cf, &class, &format!("{name}="))
    }

    /// Writes a dynamic-dispatch gap for call `c` in the asker's box (Rule 9.4).
    fn dispatch_gap(&mut self, frame: &Frame, c: &CallExpression<'_>) -> (String, String) {
        let text = self.ws.files.at(frame.file).source(c.span);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let site = self.line_of(frame.file, c.span.start);
        let gap = (frame.box_id.clone(), format!("dynamic-dispatch {site} {text}"));
        self.gaps.insert(gap.clone());
        gap
    }

    /// The opaque result of a call the walk could not follow, its gap kept by it (`gap_data`).
    fn opaque_of_gap(&mut self, frame: &Frame, start: u32, gap: (String, String)) -> D {
        let d = self.opaque(frame, start);
        self.gap_data.insert(d, gap);
        d
    }

    /// The arguments of a call into the workspace's own code. When an entry point names the call (a team's own
    /// `registerJob`, a class's method or an object's function of that name), the function runs, but not the one
    /// it registers: that runs later, as its own use case, so it is handed as unknown (Rule 6.15).
    fn registering_args(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Vec<Val> {
        let listed: Option<Vec<usize>> = self.entry_point_handler(frame, &c.callee).map(<[usize]>::to_vec);
        let mut args = self.eval_args(frame, &c.arguments);
        if let Some(i) = listed.as_deref().and_then(|l| first_handed_fn(l, &c.arguments, &args))
            && let Some(a) = args.get_mut(i)
        {
            *a = Val::Unknown;
        }
        args
    }

    /// A method call on an object whose class the walk knows (Rule 1.11): a method, a getter
    /// that returns the function called, a function held in a field, or a method of an
    /// object held in a field. `None` when none of these applies.
    fn member_call(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Option<Val> {
        let at = Some((frame.file, c.span.start));
        let (obj, name) = member_of(&c.callee)?;
        if let Some((cf, class)) = self.class_of(frame, obj) {
            if let Some((sk, function)) = self.interface_sink(cf, &class, &name) {
                let receiver = self.receiver_data(frame, &c.callee);
                return Some(self.catalog_sink(frame, c, &sk, &function, &receiver));
            }
            if let Some((f, m)) = self.ws.method(cf, &class, &name) {
                // A caller's object: walked as an entry, the box may not know its class, and the call is then an unknown
                // one that runs what it is handed, so a key there may find another function (Rule 6.16).
                if self.received_class(frame, obj) {
                    self.decide_callers(&frame.box_id);
                }
                let args = self.registering_args(frame, c);
                if self.ws.files.at(f).getters.contains(&m) {
                    // `c.text(body)`: run the getter for its function, then call that.
                    self.quiet = true;
                    self.call_at = at;
                    let t = self.target(Val::Func(f, m))?;
                    let made = self.invoke(frame, t, &[]);
                    self.quiet = false;
                    let Some(t) = self.target(made) else {
                        let gap = self.dispatch_gap(frame, c);
                        return Some(Val::one(self.opaque_of_gap(frame, c.span.start, gap)));
                    };
                    self.call_at = at;
                    return Some(self.invoke(frame, t, &args));
                }
                let t = self.target(Val::Func(f, m))?;
                self.call_at = at;
                return Some(self.invoke(frame, t, &args));
            }
            // `this.#notFound(path)`: every function the code puts in the field.
            if matches!(obj.without_parentheses(), Expression::ThisExpression(_)) && !self.ws.field_values(cf, &class, &name).is_empty() {
                let Val::OneOf(fns, unknown) = self.field_functions(frame, &c.callee) else {
                    return None;
                };
                let args = self.registering_args(frame, c);
                return Some(self.call_one_of(frame, c, fns, unknown, &args));
            }
        }
        // `this.router.match(path)`: the method on every class the field is given.
        let (fobj, field) = member_of(obj)?;
        if !matches!(fobj.without_parentheses(), Expression::ThisExpression(_)) {
            return None;
        }
        let (cf, class) = self.class_of(frame, fobj)?;
        if self.ws.method(cf, &class, &field).is_some() {
            return None;
        }
        // Only a field given a workspace object: `this.routes.find(…)` on an array is a
        // call outside the workspace (Rule 1.6).
        // A `new Map()` is not a workspace object either: only classes the workspace defines.
        let values = self.ws.field_values(cf, &class, &field);
        if !values.iter().any(|(vf, v)| matches!(v, FieldValue::New(n) if self.ws.resolve_class(*vf, n).is_some())) {
            return None;
        }
        let args = self.registering_args(frame, c);
        let mut out = BTreeSet::new();
        let mut called = false;
        let mut unknown = false;
        let mut seen = HashSet::new();
        for (vf, v) in values {
            let method = match &v {
                FieldValue::New(n) => self.ws.resolve_class(vf, n).and_then(|(kf, k)| self.ws.method(kf, &k, &name)),
                _ => None,
            };
            match method {
                Some(m) if !seen.insert(m.clone()) => {}
                Some((f, m)) => {
                    let Some(t) = self.target(Val::Func(f, m)) else {
                        unknown = true;
                        continue;
                    };
                    self.call_at = at;
                    out.extend(self.invoke(frame, t, &args.clone()).data());
                    called = true;
                }
                None => unknown = true,
            }
        }
        let gap = unknown.then(|| self.dispatch_gap(frame, c));
        if !called {
            return Some(Val::one(self.opaque_after(frame, c.span.start, gap)));
        }
        self.keep_gap(&out, gap);
        Some(Val::Data(out))
    }

    fn target(&self, v: Val) -> Option<Target<'a>> {
        match v {
            Val::Func(file, name) => {
                let def = *self.ws.files.at(file).fns.get(&name)?;
                Some(Target { def, file, box_id: self.ws.box_id(file, &name), env: HashMap::new(), closure: false, inv: 0 })
            }
            Val::Closure(c) => {
                let cl = self.closures.at(c);
                Some(Target { def: cl.def, file: cl.file, box_id: cl.box_id.clone(), env: cl.env.clone(), closure: true, inv: cl.inv })
            }
            _ => None,
        }
    }

    /// A call the catalog names a sink: it delivers its payload argument (Rule 6.3), to its
    /// own actor when it names one (Rule 6.8).
    fn sink_call(&mut self, frame: &mut Frame, sink: &Sink, function: &str, args: &[Val], start: u32, receiver: &BTreeSet<D>) -> Val {
        let payload = sink.payload;
        let delivered = args.get(payload).map(Val::data).unwrap_or_default();
        // A sink whose argument names its target goes there, or nowhere known (Rule 6.14).
        let (target, by_receiver) = match self.sink_target.take() {
            Some(Some(t)) => (Some(self.queue_name(&t)), false),
            Some(None) => (None, false),
            None => (self.queue_key(receiver), true),
        };
        // An add whose options repeat is a schedule: wanted by its site, `file:<queue>:schedule`
        // in the file that adds it (Rule 6.18).
        let schedule = sink
            .repeat_arg
            .and_then(|i| args.get(i))
            .filter(|v| self.repeats(v))
            .and(target.as_ref())
            .map(|q| format!("{}:{q}:schedule", self.ws.files.at(frame.file).rel));
        self.repeating_adds += usize::from(schedule.is_some());
        let schedule = schedule.and_then(|site| self.site_match(&site));
        // A queue named by a store the receiver is: the walk depends on what the store holds now,
        // whether its field was written from a key or from a value (Rule 6.14), and on how the
        // store dispatches, since the sink was found by it and the store was not read through
        // `store_read`.
        if by_receiver && self.recording > 0 {
            let stores: Vec<D> = receiver.iter().copied().filter(|d| self.data.at(*d).store.is_some()).collect();
            for d in stores {
                let state = self.store_state(d);
                let named = self.store_queue(d);
                self.read_stores.push((d, state));
                self.read_queues.push((d, named));
            }
        }
        // A sink with its own actor: an exchange with that actor, which receives the
        // payload; the use case's actor gets nothing back from it (Rule 6.8).
        if let Some(actor) = &sink.actor {
            let given = self.shown_args(frame, args);
            let line = format!("actor {actor} : receives {function}");
            if !self.actors.contains(&line) {
                self.actors.push(line.clone());
            }
            let conds = frame.conds.clone();
            self.exchange_when(&frame.box_id, &format!("actor:{actor}"), given, BTreeSet::new(), &conds);
            if let Some(x) = self.exchanges.last_mut() {
                x.function = Some(function.to_owned());
                x.target = target;
            }
            if by_receiver && !receiver.is_empty() {
                self.receivers.insert(self.exchanges.len() - 1, receiver.iter().copied().collect());
            }
            if let (Some(site), Some(x)) = (schedule, self.exchanges.last()) {
                self.schedules.push(Scheduled {
                    site,
                    exchange: x.clone(),
                    box_id: frame.box_id.clone(),
                    delivered: delivered.clone(),
                    actor: line,
                });
            }
            if !delivered.is_empty() {
                self.effect(Effect::Deliver(frame.box_id.clone(), delivered));
            }
            return Val::Unknown;
        }
        let inputs: BTreeSet<D> = args.iter().enumerate().filter(|(i, _)| *i != payload).flat_map(|(_, a)| a.data()).collect();
        if !inputs.is_empty() {
            self.effect(Effect::SinkInputs(inputs));
        }
        frame.delivered.extend(&delivered);
        if !delivered.is_empty() {
            self.effect(Effect::Deliver(frame.box_id.clone(), delivered));
        }
        // What the sink call itself returns (a file handle, the reply again) is not
        // what it delivers: the actor does not get it back (Rule 6.12).
        let r = self.fresh(frame, start, BTreeSet::new());
        self.effect(Effect::SinkResult(r));
        Val::one(r)
    }

    /// The sink the catalog names for a method of a value: by the value's type, or by an
    /// interface its workspace class implements, the class being the seam's adapter
    /// (`BullMQQueueClient implements QueueClient`, Rule 6.18).
    fn receiver_sink(&self, receiver: &BTreeSet<D>, method: &str) -> Option<(Sink, String)> {
        let by_type = receiver.iter().find_map(|d| self.data.at(*d).ty.named.as_ref()).and_then(|(module, ty)| {
            let function = format!("{ty}.{method}");
            self.ws.catalog.sink(module, &function).map(|s| (s.clone(), function))
        });
        by_type.or_else(|| {
            let (f, class) = receiver.iter().find_map(|d| self.data.at(*d).class.clone().or_else(|| self.data.at(*d).ty.class.clone()))?;
            self.interface_sink(f, &class, method)
        })
    }

    /// A sink the catalog names on an interface workspace class `class` implements: the first
    /// in catalog order among them, as finding use cases takes it.
    fn interface_sink(&self, file: usize, class: &str, method: &str) -> Option<(Sink, String)> {
        let calls: Vec<(String, String)> =
            self.ws.implemented(file, class).into_iter().map(|(module, ty)| (module, format!("{ty}.{method}"))).collect();
        self.ws.catalog.first_sink(&calls).map(|(s, function)| (s.clone(), function.to_owned()))
    }

    /// A call to a catalog sink: what it delivers, to its actor when it names one (Rule 6.3).
    fn catalog_sink(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>, sk: &Sink, function: &str, receiver: &BTreeSet<D>) -> Val {
        self.hit(frame, "sink", &sk.module, &sk.function, c.span.start);
        let named = sk.target_arg.map(|_| self.arg_name(frame, &c.arguments, sk.target_arg));
        let args = self.eval_args(frame, &c.arguments);
        self.sink_target = named;
        self.sink_call(frame, sk, function, &args, c.span.start, receiver)
    }

    /// Whether an options value says the job repeats: an object with a `repeat` key, as
    /// written or as a function returned it, or spreading one that does (`{ ...opts }`, Rule 6.18).
    fn repeats(&self, v: &Val) -> bool {
        match v {
            Val::Group(items, ..) => items.iter().any(|(k, v)| k == "repeat" || (k == "..." && self.repeats(v))),
            // An object a function returned keeps its keys, only those it was written with:
            // reading `repeat` from one that lacks it is no repeat.
            Val::Data(ds) => {
                let mut seen = BTreeSet::new();
                ds.iter().any(|d| self.datum_repeats(*d, &mut seen))
            }
            _ => false,
        }
    }

    /// Whether datum `d` has a `repeat` key, or spreads one that does (`{ ...opts }` stored), each
    /// datum read once.
    fn datum_repeats(&self, d: D, seen: &mut BTreeSet<D>) -> bool {
        seen.insert(d)
            && self
                .data
                .at(d)
                .fields
                .iter()
                .any(|(k, inner)| k == "repeat" || (k == "..." && inner.iter().any(|i| self.datum_repeats(*i, seen))))
    }

    /// The name a value is read by, for naming queues: the last key of a member path, or what
    /// a parameter's value was read by.
    fn path_of(&self, frame: &Frame, e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            // `QueueName.SocialIngestionFilter` whole, so the enum's value can name it.
            Expression::StaticMemberExpression(m) => Some(match &m.object {
                Expression::Identifier(o) if !frame.locals.contains_key(o.name.as_str()) => {
                    format!("{}.{}", o.name, m.property.name)
                }
                _ => m.property.name.to_string(),
            }),
            Expression::Identifier(id) => self.param_paths.get(&(frame.box_id.clone(), id.name.to_string())).cloned(),
            // `target: "social-ingestion-engagement-score"`: the name as written, whole and in kebab case, so
            // `"billing.digest"` is `billing-digest`, not a member path's last name.
            Expression::StringLiteral(sl) => {
                sl.value.as_str().filter(|v| !v.is_empty() && !v.contains(char::is_whitespace)).map(kebab_name)
            }
            _ => None,
        }
    }

    fn note_arg_paths(&mut self, frame: &Frame, at: u32, args: &[Argument<'_>]) {
        let paths: Vec<Option<String>> = args.iter().map(|a| a.as_expression().and_then(|e| self.path_of(frame, e))).collect();
        if paths.iter().any(Option::is_some) {
            self.arg_paths.insert((frame.file, at), paths);
        }
        // `dispatchIfComplete({ ctx, target: QueueName.X })`: each property's name, for a
        // parameter that takes the object apart.
        for (i, a) in args.iter().enumerate() {
            if let Some(Expression::ObjectExpression(o)) = a.as_expression().map(Expression::without_parentheses) {
                let fields: Vec<(String, String)> = o
                    .properties
                    .iter()
                    .filter_map(|p| match p {
                        ObjectPropertyKind::ObjectProperty(p) => Some((key_name(&p.key)?, self.path_of(frame, &p.value)?)),
                        ObjectPropertyKind::SpreadProperty(_) => None,
                    })
                    .collect();
                if !fields.is_empty() {
                    self.arg_field_paths.insert((frame.file, at, i), fields);
                }
            }
        }
    }

    /// The module and name of a class from an outside package that `new` is given, as the catalog
    /// names it: `Queue` imported by name, a default or namespace import by its local name, and
    /// `bull.Queue` through a `*` or default import (Rules 1.15, 6.18).
    fn outside_class(&self, frame: &Frame, callee: &Expression<'_>) -> Option<(String, String)> {
        let callee = callee.without_parentheses();
        if let Expression::StaticMemberExpression(_) = callee {
            // `new stores.Store()`, `new sdk.Store()`: a member of an import, named as its member calls are.
            let mut root = callee;
            while let Expression::StaticMemberExpression(m) = root {
                root = &m.object;
            }
            let Expression::Identifier(id) = root else {
                return None;
            };
            if frame.locals.contains_key(id.name.as_str()) {
                return None;
            }
            return self.boundary_name(frame, callee).filter(|(module, _)| module != "globalThis" && !module.starts_with(['.', '/']));
        }
        let Expression::Identifier(id) = callee else {
            return None;
        };
        let local = id.name.as_str();
        if frame.locals.contains_key(local) {
            return None;
        }
        let imp = self.ws.files.at(frame.file).imports.get(local)?;
        if imp.file.is_some() || imp.module.starts_with(['.', '/']) {
            return None;
        }
        let name = if imp.name == "default" || imp.name == "*" { local } else { imp.name.as_str() };
        Some((imp.module.clone(), name.to_owned()))
    }

    /// A queue's name from what it was read by: an enum member's value
    /// (`QueueName.SocialIngestionFilter` is `social-ingestion-filter`), else the last name,
    /// in kebab case.
    fn queue_name(&self, path: &str) -> String {
        queue_name(self.ws, path)
    }

    /// The data a method call is made on, read without running anything: a local, or a
    /// field of `this`.
    fn receiver_data(&self, frame: &Frame, callee: &Expression<'_>) -> BTreeSet<D> {
        let Some((obj, _)) = member_of(callee) else {
            return BTreeSet::new();
        };
        match obj.without_parentheses() {
            Expression::Identifier(id) => frame.locals.get(id.name.as_str()).map(Val::data).unwrap_or_default(),
            o => match self.store_chain(frame, o) {
                Some((store, _, props)) if props.is_empty() => {
                    self.intern.get(&Origin::Store(store)).map(|d| BTreeSet::from([*d])).unwrap_or_default()
                }
                _ => BTreeSet::new(),
            },
        }
    }

    /// The name of the queue a job is added to, from what the queue client was: the key it
    /// was read from, through fields and the values written to them, in kebab case without
    /// a trailing `queue`: `fastify.queues.enrichmentHubspotDelivery`, then the field
    /// `#deliveryQueue`, is `enrichment-hubspot-delivery` (design: System view).
    fn queue_key(&self, receiver: &BTreeSet<D>) -> Option<String> {
        // A client a seam made from a name: `createQueue(QueueName.Digest)` (Rule 6.18).
        if let Some(p) = receiver.iter().find_map(|d| self.made_by.get(d)) {
            return Some(self.queue_name(p));
        }
        // A field written from a value read by name: `this.#deliveryQueue = deliveryQueue`,
        // given `fastify.queues.enrichmentHubspotDelivery`.
        if let Some(p) = receiver.iter().find_map(|d| self.data.at(*d).store.as_ref().and_then(|s| self.field_paths.get(s))) {
            return Some(self.queue_name(p));
        }
        let mut todo: Vec<(D, u8)> = receiver.iter().map(|d| (*d, 0)).collect();
        let mut seen = BTreeSet::new();
        while let Some((d, depth)) = todo.pop() {
            if !seen.insert(d) || depth > 6 {
                continue;
            }
            // A client made from a name and written to the field: `this.queue = new Queue("digest")`.
            if let Some(p) = self.made_by.get(&d) {
                return Some(self.queue_name(p));
            }
            if let Some(k) = &self.data.at(d).part_key
                && k != "[]"
            {
                return Some(kebab_name(k));
            }
            for ((_, sd), written) in &self.store_updates {
                if *sd == d {
                    todo.extend(written.iter().map(|w| (*w, depth + 1)));
                }
            }
        }
        // A local or parameter's own name, `dmReplyStopQueue`, or a field's, `#retryQueue`,
        // when nothing in the use case says what it was given.
        receiver.iter().find_map(|d| {
            let x = self.data.at(*d);
            x.locals.first().map(|(_, l)| l.as_str()).or_else(|| x.store.as_ref().and(x.name.as_deref())).map(kebab_name)
        })
    }

    /// The value of a choice between `vals` (Rule 2.14): each one's data, without `null` and
    /// `undefined`, which carry none. `None` when a value is not plain data (an object
    /// literal, a function) or all are constants, so the caller makes one datum as before.
    fn choice(&self, vals: &[Val]) -> Option<Val> {
        let mut out = BTreeSet::new();
        for v in vals {
            match v {
                Val::Data(ds) => {
                    out.extend(ds.iter().copied().filter(|d| !matches!(self.data.at(*d).literal.as_deref(), Some("null" | "undefined"))));
                }
                Val::Unknown => {}
                _ => return None,
            }
        }
        // Only constants (`theme === "dark" ? "light" : "dark"`): a value worked out from
        // the test, one datum as before.
        if out.iter().all(|d| self.data.at(*d).literal.is_some()) {
            return None;
        }
        Some(Val::Data(out))
    }

    /// A call's key for naming the handlers it is handed, read from the code: its first
    /// argument when that is a name or a string (`app.get("/x", h)`), or the `url` or `path`
    /// of an object argument (`f.route({ url: SUBMIT_ROUTE, handler })`) (Rule 6.10).
    fn call_key(&self, frame: &Frame, c: &CallExpression<'_>) -> Option<String> {
        call_key_in(self.ws.files.at(frame.file).text, c)
    }

    /// Whether `c` could hand a function: some argument is not a literal, nor a name or field
    /// that holds no function. A spread may always hand one (`...middlewares`).
    fn may_hand_fn(&self, frame: &Frame, c: &CallExpression<'_>) -> bool {
        c.arguments.iter().any(|a| {
            a.as_expression().is_none_or(|e| match e.without_parentheses() {
                Expression::StringLiteral(_)
                | Expression::NumericLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_)
                | Expression::TemplateLiteral(_) => false,
                n @ (Expression::Identifier(_) | Expression::StaticMemberExpression(_)) => self.peek_fn(frame, n).is_some(),
                _ => true,
            })
        })
    }

    fn call(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Val {
        // Every exchange made while this call runs was made in it, unless a call inside it
        // says otherwise.
        let was = self.cur.replace((frame.file, c.span.start));
        let v = self.call_here(frame, c);
        self.cur = was;
        v
    }

    fn call_here(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Val {
        // A key is claimed by the first function a call with it is handed (`start_keys`), so a
        // walk with no site reads keys only until they are claimed. Every walk reads them only
        // for calls that could hand a function, so a site walk finds a key where the walk that
        // offered it did, not in a call that hands nothing but makes a function deeper.
        let may_hand = self.may_hand_fn(frame, c);
        let key = self
            .call_key(frame, c)
            .filter(|_| may_hand)
            .map(|k| format!("{}:{k}", self.ws.files.at(frame.file).rel))
            .filter(|k| self.site_handler || !self.start_keys.contains_key(k));
        // A call entry point names the argument that is its handler (Rule 6.15): only that one,
        // the first it lists that is a function, whether a site names the call by its key or the
        // handler by its line. Read in every walk that could meet a function here, so a start is
        // offered only by a line that finds it. Handed no function there, the call registers nothing
        // (`db.query(sql, cb)` matches `*.query`), and any function it is handed may be the site's, as
        // for any call.
        let listed = if may_hand { self.entry_point_handler(frame, &c.callee) } else { None };
        let handler_arg = listed.and_then(|all| all.iter().copied().find(|&i| self.hands_fn(frame, &c.arguments, i)));
        let handler_expr = handler_arg.and_then(|i| crate::suggest::handler_arg(&c.arguments, i));
        // Pushed first, so a registration's own handler is held to it, not to one around it.
        let handler_span = handler_expr.map(|e| e.without_parentheses().span());
        // A local's value, or a member of one (`jobs.run`), which `peek_fn` reads through the object.
        let by_value = handler_expr.and_then(member_root).is_some_and(|root| frame.locals.contains_key(root));
        self.call_keys.push(CallAt { key: key.clone(), handler: handler_span, by_value, span: c.span, file: frame.file });
        // `.on("x:completed", handlers.filterCompleted)`, a site naming this call by its key:
        // the functions it is handed, made here or elsewhere, are the use case (Rule 6.10).
        // Not a call inside another argument of a registration around it (`wrap("x", before)`).
        if let Some(k) = &key
            && self.outside_other_args(frame.file, handler_span.map_or(c.span.start, |h| h.start))
        {
            let site = self.site_match(k).filter(|s| self.site_handler && !self.handler_sites.contains(s));
            let unclaimed = !self.start_keys.contains_key(k);
            // Read without running anything, so the setup is the same whichever sites it
            // collects; a function made in the call is found as it is made.
            let handed = if site.is_some() || unclaimed {
                match (handler_arg, handler_expr) {
                    (Some(_), e) => e.and_then(|e| self.peek_fn(frame, e)),
                    (None, _) => c.arguments.iter().filter_map(|a| a.as_expression()).find_map(|e| self.peek_fn(frame, e)),
                }
            } else {
                None
            };
            if let Some(f) = handed
                && let Some(t) = self.target(f)
            {
                // Made elsewhere: the key finds it, and no start offers it by the key.
                if unclaimed {
                    self.start_keys.insert(k.clone(), None);
                }
                if let Some(site) = site {
                    self.closures.push(Closure { def: t.def, file: t.file, box_id: t.box_id, env: t.env, inv: t.inv });
                    self.handler_sites.insert(site.clone());
                    self.handlers.push(Handler { closure: self.closures.len() - 1, prop: String::new(), site, named: None });
                }
            }
        }
        self.note_arg_paths(frame, c.span.start, &c.arguments);
        let v = self.call_inner(frame, c);
        self.call_keys.pop();
        v
    }

    #[expect(clippy::too_many_lines, reason = "one branch per kind of call (Rules 1, 6 and 7), tried in order")]
    fn call_inner(&mut self, frame: &mut Frame, c: &'a CallExpression<'a>) -> Val {
        let at = Some((frame.file, c.span.start));
        if let Some(hook) = self.hook_name(frame, &c.callee) {
            let args = self.eval_args(frame, &c.arguments);
            let first = args.into_iter().next().unwrap_or(Val::Unknown);
            return match hook.as_str() {
                // `useMemo(f)` is the value `f` returns, made in the component (Rule 7.2).
                "useMemo" => self.target(first).map_or(Val::Unknown, |t| self.invoke(frame, t, &[])),
                "useCallback" => first,
                h if WRAPPERS.contains(&h) => first,
                _ => Val::Unknown,
            };
        }
        if let Some((sk, function)) = self.sink(frame, &c.callee) {
            let receiver = self.receiver_data(frame, &c.callee);
            return self.catalog_sink(frame, c, &sk, &function, &receiver);
        }
        // `prisma.$transaction(async (tx) => …)`: the function runs, given a value of the
        // receiver's type, and the call gives back what it returns (Rule 6.11).
        if let Some((module, function)) = self.boundary_name(frame, &c.callee)
            && let Some(entry) = self.ws.catalog.callback_entry(&module, &function).cloned()
        {
            self.hit(frame, "callback", &entry.module, &entry.function, c.span.start);
            let receiver = self.receiver_data(frame, &c.callee);
            let args = self.eval_args(frame, &c.arguments);
            if let Some(out) = self.run_callbacks(frame, &module, &function, &args, c.span.start) {
                return out;
            }
            // Given no function (`$transaction([a, b])`): the catalog still covers the call, and
            // the asker creates its result from what it was given (Rule 1.6).
            let mut deps = receiver;
            deps.extend(args.iter().flat_map(Val::data));
            let result = self.fresh(frame, c.span.start, deps);
            let name = function.rsplit('.').next().unwrap_or(&function);
            self.data.at_mut(result).hint.get_or_insert_with(|| format!("{name}()"));
            return Val::one(result);
        }
        // `handlers.bioLinkCompleted(context, result)`, handlers an object a function returned
        // with its functions in it (Rule 1.21).
        if let Expression::StaticMemberExpression(m) = &c.callee
            && let Expression::Identifier(id) = &m.object
            && let Some(Val::Data(ds)) = frame.locals.get(id.name.as_str())
            && let Some(f) = self.fn_field(&ds.clone(), &m.property.name)
            && let Some(t) = self.target(f)
        {
            // A caller's object, as for a class's method (`member_call`): walked as an entry, the call is an unknown one.
            if self.received_class(frame, &m.object) {
                self.decide_callers(&frame.box_id);
            }
            let args = self.registering_args(frame, c);
            self.call_at = at;
            return self.invoke(frame, t, &args);
        }
        // A call an actor answers is an exchange with that actor (Rule 6.7).
        if let Some((entry, function)) = self.answering_actor(frame, &c.callee) {
            self.hit(frame, "exchange", &entry.module, &entry.function, c.span.start);
            let args = self.eval_args(frame, &c.arguments);
            return self.ask_actor(frame, &entry.actor, &function, &args, c.span.start);
        }
        // A parameter given a field's functions: `onError(error, context)` (Rule 1.11).
        if let Expression::Identifier(id) = &c.callee
            && let Some(Val::OneOf(fns, unknown)) = frame.locals.get(id.name.as_str()).cloned()
        {
            let args = self.registering_args(frame, c);
            return self.call_one_of(frame, c, fns, unknown, &args);
        }
        // A local that holds no function the walk knows: Tier 2 asks the checker for the
        // declaration behind its type (Rule 7.5); otherwise a gap (Rule 9).
        if let Expression::Identifier(id) = &c.callee
            && let Some(v) = frame.locals.get(id.name.as_str()).cloned()
            && !matches!(v, Val::Setter(_) | Val::Func(..) | Val::Closure(_) | Val::Resolver(_) | Val::OneOf(..))
        {
            // A function an actor or a store gave is not data (Rule 1.2). A value a box
            // made and then calls an element of (`middleware[i][0][0]`) stays data: it is
            // more than the function in it.
            let given: BTreeSet<D> = v.data().into_iter().filter(|d| self.data.at(*d).created_in.is_none()).collect();
            if !given.is_empty() {
                self.effect(Effect::Called(given));
            }
            let args = self.eval_args(frame, &c.arguments);
            if let Some(t) = self.resolve_tier2(frame, id.span.start).and_then(|f| self.target(f)) {
                self.call_at = at;
                return self.invoke(frame, t, &args);
            }
            let site = self.line_of(frame.file, id.span.start);
            let gap = (frame.box_id.clone(), format!("unresolved-call {} {site}", id.name));
            self.gaps.insert(gap.clone());
            // Its result is unknown, not made by anyone (Rule 9.3).
            return Val::one(self.opaque_of_gap(frame, c.span.start, gap));
        }
        // `(async () => { … })()`: the function runs here, in this box.
        if let callee @ (Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)) = c.callee.without_parentheses() {
            let f = self.eval(frame, callee);
            let args = self.eval_args(frame, &c.arguments);
            if let Some(t) = self.target(f) {
                self.call_at = at;
                return self.invoke(frame, t, &args);
            }
        }
        // A callee chosen at run time (Rule 9.4): a computed key, or an element of data
        // (`matchResult[0][0](c)`).
        let element_of_data = matches!(
            &c.callee,
            Expression::ComputedMemberExpression(m)
                if matches!(m.expression, Expression::NumericLiteral(_))
        );
        if let Expression::ComputedMemberExpression(m) = &c.callee
            && (element_of_data || !matches!(m.expression, Expression::StringLiteral(_) | Expression::NumericLiteral(_)))
        {
            self.eval(frame, &m.object);
            self.eval(frame, &m.expression);
            self.eval_args(frame, &c.arguments);
            let text = self.ws.files.at(frame.file).source(c.span);
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let site = self.line_of(frame.file, c.span.start);
            let gap = (frame.box_id.clone(), format!("dynamic-dispatch {site} {text}"));
            self.gaps.insert(gap.clone());
            return Val::one(self.opaque_of_gap(frame, c.span.start, gap));
        }
        // `super(…)`: the superclass's constructor.
        if let Expression::Super(_) = &c.callee {
            let args = self.eval_args(frame, &c.arguments);
            if let Some(class) = frame.class.clone()
                && let Some((sf, sc)) = self.ws.superclass(frame.file, &class)
                && let Some((f, ctor)) = self.ws.method(sf, &sc, "constructor")
                && let Some(t) = self.target(Val::Func(f, ctor))
            {
                self.call_at = at;
                self.invoke(frame, t, &args);
            }
            return Val::Unknown;
        }
        // `Promise.all([a(), b()])`: each element keeps its own value, for `const [x, y] = …`.
        if let Expression::StaticMemberExpression(m) = &c.callee
            && matches!(&m.object, Expression::Identifier(o) if o.name == "Promise")
            && matches!(m.property.name.as_str(), "all" | "allSettled")
            && let Some(Expression::ArrayExpression(arr)) = c.arguments.first().and_then(|a| a.as_expression())
        {
            let mut items = Vec::new();
            for (i, el) in arr.elements.iter().enumerate() {
                if let Some(x) = el.as_expression() {
                    let v = self.eval(frame, x);
                    items.push((i.to_string(), v));
                }
            }
            return Val::Group(items, frame.file, c.span.start);
        }
        if let Some(v) = self.member_call(frame, c) {
            return v;
        }
        let callee: Option<Val> = match &c.callee {
            Expression::Identifier(id) => match frame.locals.get(id.name.as_str()) {
                Some(v) => Some(v.clone()),
                None => self.ws.resolve(frame.file, id.name.as_str()).map(|(f, n)| Val::Func(f, n)),
            },
            Expression::StaticMemberExpression(m) if matches!(m.object, Expression::ThisExpression(_)) => {
                frame.class.as_ref().and_then(|class| {
                    let n = format!("{class}.{}", m.property.name);
                    self.ws.files.at(frame.file).box_name(&n).map(|n| Val::Func(frame.file, n))
                })
            }
            // `(await import("./image")).decodePngMetadata(blob)` (Rule 1.9), and a function
            // property of an object the file defines or imports: `backend.openProject()`
            // (Rule 1.10).
            Expression::StaticMemberExpression(m) => self
                .module_of(frame, &m.object)
                .map(|f| self.export(f, &m.property.name))
                .or_else(|| match &m.object {
                    Expression::Identifier(id) if !frame.locals.contains_key(id.name.as_str()) => {
                        self.ws.resolve(frame.file, &format!("{}.{}", id.name, m.property.name)).map(|(f, n)| Val::Func(f, n))
                    }
                    _ => None,
                })
                .filter(|v| matches!(v, Val::Func(..))),
            _ => None,
        };
        if let Some(Val::Resolver(r)) = &callee {
            let args = self.eval_args(frame, &c.arguments);
            let value: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
            self.resolved.at_mut(*r).extend(value);
            return Val::Unknown;
        }
        if let Some(Val::Setter(chain)) = &callee {
            let args = self.eval_args(frame, &c.arguments);
            let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
            let d = self.store_datum(chain);
            self.store_write(frame, &chain.0, d, written);
            return Val::Unknown;
        }
        if let Some(t) = callee.and_then(|v| self.target(v)) {
            let args = self.registering_args(frame, c);
            self.call_at = at;
            return self.invoke(frame, t, &args);
        }
        let method = match &c.callee {
            Expression::StaticMemberExpression(m) => Some(m),
            _ => None,
        };
        // `this.setState(patch)` in a class component writes the `this.state` store (Rule 3).
        if let Some(m) = method
            && m.property.name == "setState"
            && matches!(m.object, Expression::ThisExpression(_))
            && let Some(class) = frame.class.clone()
        {
            let file = self.ws.files.at(frame.file);
            if !file.fns.contains_key(&format!("{class}.setState")) {
                let chain = (format!("store:{}#{class}.state", file.rel), "state".to_owned(), Vec::new());
                let args = self.eval_args(frame, &c.arguments);
                let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, written);
                return Val::Unknown;
            }
        }
        // A method that changes its receiver (`items.push(x)`), unless the receiver's type
        // names a sink for it: `queue.add(name, job)` on a queue client (Rule 6.18).
        let typed_receiver = if let Some(m) = method
            && self.ws.catalog.mutates(m.property.name.as_str())
        {
            if let Some(chain) = self.store_chain(frame, &m.object) {
                let args = self.eval_args(frame, &c.arguments);
                let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
                let d = self.store_datum(&chain);
                self.store_write(frame, &chain.0, d, written);
                return Val::Unknown;
            }
            let target = self.eval(frame, &m.object).data();
            // `new Store().set(k, v)`: an entry by the receiver's type comes before the mutator name.
            if self.typed_entry(&target, m.property.name.as_str()).is_none() && self.receiver_sink(&target, &m.property.name).is_none() {
                let args = self.eval_args(frame, &c.arguments);
                let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
                self.mutate(frame, target.clone(), &written);
                return Val::Data(target);
            }
            Some(target)
        } else {
            None
        };
        // `p.then(f)`, `p.catch(f)`, `p.finally(f)` pass the promise's value on; only
        // `then` hands it to its callback.
        if let Some(m) = method
            && matches!(m.property.name.as_str(), "then" | "catch" | "finally")
        {
            let receiver = self.eval(frame, &m.object);
            let args = self.eval_args(frame, &c.arguments);
            if m.property.name == "then"
                && let Some(t) = args.first().and_then(|a| self.target(a.clone()))
            {
                let out = self.invoke(frame, t, std::slice::from_ref(&receiver));
                if !out.data().is_empty() {
                    return out;
                }
            }
            // `p.catch((err) => …)` runs when the promise fails: the error is made there,
            // and the handler's result joins the promise's value.
            if m.property.name == "catch"
                && let Some(t) = args.first().and_then(|a| self.target(a.clone()))
            {
                frame.conds.push("rejected".into());
                let err = self.fresh(frame, c.span.start, BTreeSet::new());
                let out = self.invoke(frame, t, &[Val::one(err)]);
                frame.conds.pop();
                let mut ds = receiver.data();
                ds.extend(out.data());
                return Val::Data(ds);
            }
            if m.property.name == "finally"
                && let Some(t) = args.first().and_then(|a| self.target(a.clone()))
            {
                self.invoke(frame, t, &[]);
            }
            return receiver;
        }
        let receiver = match (typed_receiver, method) {
            (Some(r), _) => r,
            (None, Some(m)) => self.eval(frame, &m.object).data(),
            (None, None) => BTreeSet::new(),
        };
        // A method of a value whose type the catalog knows, whatever expression gave the
        // value: `reply.code(201).send(result)` (Rule 6.12).
        if let Some(m) = method
            && let Some((module, function)) = self.typed_entry(&receiver, m.property.name.as_str())
        {
            let named = self.typed_sink_target(frame, c, &module, &function);
            let args = self.eval_args(frame, &c.arguments);
            return self.typed_call(frame, c, (&module, &function), receiver, &args, named);
        }
        // A method of a workspace class that implements an interface the catalog names a
        // sink on: the catalog's, not the class's code (Rule 6.18), when the named type's own
        // entries above have nothing for it (`createQueue` returning an `Adapter`).
        if let Some(m) = method
            && let Some((sk, function)) = self.receiver_sink(&receiver, &m.property.name)
        {
            return self.catalog_sink(frame, c, &sk, &function, &receiver);
        }
        if let Some(m) = method {
            // `canvas.getContext("2d")` is a part of the canvas.
            if m.property.name == "getContext" {
                self.eval_args(frame, &c.arguments);
                let parts: BTreeSet<D> = receiver
                    .iter()
                    .map(|r| {
                        let p = self.part(*r, "context", false, &Ty::default());
                        self.data.at_mut(p).context = true;
                        p
                    })
                    .collect();
                return Val::Data(parts);
            }
            // Any method called on a context draws on its canvas.
            if receiver.iter().any(|r| self.data.at(*r).context) {
                let args = self.eval_args(frame, &c.arguments);
                let written: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
                self.mutate(frame, receiver, &written);
                return Val::Unknown;
            }
        }
        // `api.get(…)`, api a default or namespace import the catalog says returns itself: the
        // arguments run and the call gives back its receiver, which may be nothing known (Rule 6.12).
        if let Some((module, function)) = self.boundary_name(frame, &c.callee)
            && let Some(entry) = self.ws.catalog.fluent_entry(&module, &function).cloned()
        {
            self.hit(frame, "fluent", &entry.module, &entry.function, c.span.start);
            self.eval_args(frame, &c.arguments);
            return if receiver.is_empty() { Val::Unknown } else { Val::Data(receiver) };
        }
        // Named before the arguments run, which may rebind the receiver's name; so is the
        // argument an entry point registers, and the seam the call is made through.
        let named = self.call_name(frame, &c.callee, &receiver);
        let seam = self.seam_call(frame, &c.callee, &receiver);
        let listed: Option<Vec<usize>> = self.entry_point_handler(frame, &c.callee).map(<[usize]>::to_vec);
        let args = self.eval_args(frame, &c.arguments);
        let given: Vec<Span> = c.arguments.iter().map(GetSpan::span).collect();
        let noted = self.note_unknown(frame, &c.callee, named, &given, c.span.start, Some((c, &args)));
        // The function an entry point registers, as discovery reads the call (a `module = "*"`
        // entry on a receiver with no catalog name too), else by the catalog's name for it.
        let registered = listed.as_deref().and_then(|l| first_handed_fn(l, &c.arguments, &args)).or(noted);
        // Outside the workspace and in no catalog: the asker creates the result (Rule 1.6).
        let mut deps = receiver.clone();
        deps.extend(args.iter().flat_map(Val::data));
        let result = self.fresh(frame, c.span.start, deps);
        // A seam method nothing runs gives what its interface says it returns, typed for the
        // catalog by its package; made from a name (`createQueue(QueueName.Digest)`), it is
        // named by it (Rule 6.18).
        if let Some((module, function)) = seam
            && let Some((tf, t)) = self.ws.seam_returns(&module, &function)
        {
            let package = self.ws.package_of(tf).unwrap_or(module);
            let class = self.ws.files.at(tf).classes.contains_key(&t).then(|| (tf, t.clone()));
            // Named as the package exports it; the class stays where it is declared.
            let public = self.ws.public_type_name(tf, &t);
            let x = self.data.at_mut(result);
            x.ty.named = Some((package, public));
            x.ty.class = class;
            if let Some(p) = self.expr_name(frame, c.arguments.first().and_then(|a| a.as_expression())) {
                self.made_by.insert(result, p);
            }
        }
        let callee_name = match &c.callee {
            Expression::Identifier(id) => Some(id.name.to_string()),
            Expression::StaticMemberExpression(m) => Some(m.property.name.to_string()),
            _ => None,
        };
        if let Some(n) = callee_name {
            self.data.at_mut(result).hint.get_or_insert_with(|| format!("{n}()"));
        }
        // A callback passed to it runs here: an array method hands it the elements, anything
        // else the call's own result (`canvas.toBlob((blob) => …)`). Not the function an entry point
        // registers: it runs later, as its own use case (Rule 6.15).
        let elementwise = method.is_some_and(|m| ELEMENT_CALLBACKS.contains(&m.property.name.as_str()));
        for (i, a) in args.iter().enumerate() {
            if registered == Some(i) {
                continue;
            }
            let Some(t) = self.target(a.clone()) else {
                continue;
            };
            let arg = if elementwise {
                Val::Data(receiver.iter().map(|r| self.part(*r, "[]", true, &Ty::default())).collect())
            } else {
                Val::one(result)
            };
            let out = self.invoke(frame, t, &[arg]).data();
            let out: Vec<D> = out.into_iter().filter(|d| *d != result).collect();
            self.data.at_mut(result).deps.extend(out);
            self.idents.forget(result);
        }
        Val::one(result)
    }

    /// Tier 2: the workspace function behind the type of the value at `start`, when the
    /// checker names exactly one.
    fn resolve_tier2(&mut self, frame: &Frame, start: u32) -> Option<Val> {
        let tsgo = self.tsgo.0.as_mut()?;
        let file = self.ws.files.at(frame.file);
        let pos = utf16_offset(file.text, start as usize);
        let decls = tsgo.callee_declarations(&self.root.join(&file.rel), pos).ok()?;
        let mut found = None;
        for d in decls {
            let rels = self.ws.files.iter().map(|f| f.rel.as_str());
            let idx = tsgo::workspace_file(self.root, &d.path, rels, tsgo::CASE_INSENSITIVE)?;
            let f = self.ws.files.at(idx);
            // Match the declaration's end first (it names anonymous functions too), then its name.
            let by_end = d.end.and_then(|end| {
                let mut hits = f.fns.iter().filter(|(_, def)| utf16_offset(f.text, def.span_end()) == end);
                let hit = hits.next().map(|(k, _)| k.clone());
                if hits.next().is_some() { None } else { hit }
            });
            let suffix = format!(".{}", d.name);
            let by_name = || {
                let mut names = f.fns.keys().filter(|k| **k == d.name || k.ends_with(&suffix));
                let name = names.next()?.clone();
                names.next().is_none().then_some(name)
            };
            let name = by_end.or_else(by_name)?;
            if found.replace(Val::Func(idx, name)).is_some() {
                return None;
            }
        }
        found
    }

    /// Enters a function. A function of another box is an exchange (Rule 1); a closure of
    /// this box runs inline and its effects stay in this box.
    fn invoke(&mut self, frame: &mut Frame, t: Target<'a>, args: &[Val]) -> Val {
        let at = self.call_at.take().unwrap_or((frame.file, u32::MAX));
        // A closure an earlier run made, called in a later one: handed in, since only the run that
        // made it and the ones before it know it (Rule 6.16).
        let supplied = t.closure && t.inv < frame.inv;
        if supplied {
            self.supplied.push((t.inv, self.last_inv));
        }
        self.sites.push(at);
        let out = self.enter(frame, t, args);
        self.sites.pop();
        if supplied {
            self.supplied.pop();
        }
        out
    }

    /// Marks the boxes above the entry as cut by a depth or inline cut-off (`depth_cut`).
    fn depth_cut_here(&mut self) {
        // Most cut-offs repeat a stack already cut: only boxes not yet held are copied.
        let new: Vec<_> = self.stack.iter().skip(1).filter(|b| !self.depth_cut.contains(*b)).cloned().collect();
        self.depth_cut.extend(new);
    }

    #[expect(clippy::too_many_lines, reason = "entering a function binds, runs and returns in one place, in order")]
    fn enter(&mut self, frame: &mut Frame, t: Target<'a>, args: &[Val]) -> Val {
        let quiet = std::mem::take(&mut self.quiet);
        // A function calling itself is a recursive exchange, not entered again: the line
        // shows what it passes, its result is not known (Rule 5.1).
        if !t.closure && t.box_id == frame.box_id {
            let shown = self.shown_args(frame, args);
            let conds = frame.conds.clone();
            self.exchange_when(&frame.box_id, &t.box_id, shown, BTreeSet::new(), &conds);
            return Val::Unknown;
        }
        let inline = t.box_id == frame.box_id;
        if inline {
            self.deepest_inline = Some(self.deepest_inline.map_or(self.inline_depth, |d| d.max(self.inline_depth)));
        }
        if inline && self.inline_depth >= MAX_INLINE {
            self.limited = true;
            self.depth_cut_here();
            return Val::Unknown;
        }
        // A box reached again while it runs is not entered again (Rule 1.12).
        if !inline && let Some(at) = self.stack.iter().position(|b| *b == t.box_id) {
            self.cut(at, &t.box_id);
            let shown = self.shown_args(frame, args);
            let conds = frame.conds.clone();
            self.exchange_when(&frame.box_id, &t.box_id, shown, BTreeSet::new(), &conds);
            return Val::Unknown;
        }
        if !inline {
            self.deepest = self.deepest.max(self.stack.len());
        }
        if !inline && self.stack.len() >= MAX_DEPTH {
            self.limited = true;
            self.depth_cut_here();
            return Val::Unknown;
        }
        // A call like an earlier one reuses its walk (Rule 5.1).
        let (key, idents) = if inline { None } else { self.summary_key(&t, args) }.unzip();
        let env = if key.is_some() { t.env.clone() } else { HashMap::new() };
        // Paired by how the data were made as each call began; a datum with no partner means
        // the call is walked.
        let reuse = key
            .as_ref()
            .and_then(|k| self.summaries.get(k))
            .filter(|s| s.needs.iter().all(|b| self.stack.contains(b)))
            // A box its walk entered that runs now would be cut off there (Rule 1.12).
            .filter(|s| !self.stack.iter().any(|b| s.entered.binary_search(&summary::box_hash(b)).is_ok()))
            // A store it read dispatches as it did then and holds the same queue (Rules 6.12, 6.14).
            .filter(|s| s.reads.iter().all(|(d, h)| self.store_state(*d) == *h))
            // A store a sink named a queue by names the same one now (Rule 6.14).
            .filter(|s| s.queues.iter().all(|(d, q)| self.store_queue(*d) == *q))
            // What it made and gives back dispatches as when it was done: a datum learned of
            // since is the earlier call's, and a walk from here makes one anew (Rule 6.12).
            .filter(|s| s.made.iter().all(|(d, h)| self.made_state(*d) == *h))
            // A walk from here would not meet a limit the reused walk did not.
            .filter(|s| s.reach.fits(self.stack.len(), self.inline_depth, MAX_DEPTH, MAX_INLINE))
            .cloned()
            .and_then(|s| Some((self.pairing(&s, args, &env, idents.as_deref()?)?, s)))
            // The parts it reached of what it was given dispatch as they did then (Rule 6.12).
            .filter(|(pairs, s)| self.parts_alike(s, pairs))
            // A union it returns picks its class in the order its data were made (Rule 2.14).
            .filter(|(pairs, s)| self.made_after_given(s, pairs));
        let mut fresh: Option<(summary::Digest, summary::Summary)> = None;
        // Data made during this call are new to the caller (Rule 5.6).
        let born = self.data.len();
        let given: BTreeSet<D> = args.iter().flat_map(Val::data).collect();
        let shown = if inline { BTreeSet::new() } else { self.shown_args(frame, args) };
        let mut callee = Frame::new(t.file, t.box_id.clone());
        callee.inv = t.inv;
        callee.locals = t.env;
        // The parts a summarized call's parameters destructure are reached by its walk too.
        let parts_from = self.read_parts.len();
        self.binding += usize::from(key.is_some());
        let paths = self.sites.last().and_then(|s| self.arg_paths.get(s)).cloned();
        let site = self.sites.last().copied();
        for (i, p) in t.def.params().items.iter().enumerate() {
            // Each call says what its own arguments were read by: one from an earlier call
            // never stands in.
            if let BindingPattern::BindingIdentifier(id) = &p.pattern {
                let key = (t.box_id.clone(), id.name.to_string());
                match paths.as_ref().and_then(|ps| ps.get(i).cloned().flatten()) {
                    Some(path) => self.param_paths.insert(key, path),
                    None => self.param_paths.remove(&key),
                };
            }
            if let BindingPattern::ObjectPattern(op) = &p.pattern {
                for prop in &op.properties {
                    if let BindingPattern::BindingIdentifier(id) = &prop.value {
                        self.param_paths.remove(&(t.box_id.clone(), id.name.to_string()));
                    }
                }
            }
            if let BindingPattern::ObjectPattern(op) = &p.pattern
                && let Some((f, at)) = site
                && let Some(fields) = self.arg_field_paths.get(&(f, at, i)).cloned()
            {
                for prop in &op.properties {
                    if let (Some(k), BindingPattern::BindingIdentifier(id)) = (key_name(&prop.key), &prop.value)
                        && let Some((_, path)) = fields.iter().find(|(fk, _)| *fk == k)
                    {
                        self.param_paths.insert((t.box_id.clone(), id.name.to_string()), path.clone());
                    }
                }
            }
            let v = args.get(i).cloned().unwrap_or(Val::Unknown);
            self.bind_pattern(&mut callee, &p.pattern, v, &self.ann_ty_in(t.file, p.type_annotation.as_deref()), Bind::Param);
        }
        // `constructor(private prismaClient: PrismaClient)`: the argument is written to the
        // field (Rule 1.15).
        if let Some(class) = t.box_id.split_once('#').and_then(|(_, n)| n.strip_suffix(".constructor")) {
            for (i, p) in t.def.params().items.iter().enumerate() {
                if (p.accessibility.is_some() || p.readonly)
                    && let BindingPattern::BindingIdentifier(id) = &p.pattern
                {
                    let written = args.get(i).map(Val::data).unwrap_or_default();
                    let rel = self.ws.files.at(t.file).rel.clone();
                    let chain = (format!("store:{rel}#{class}.{}", id.name), id.name.to_string(), Vec::new());
                    let d = self.store_datum(&chain);
                    self.store_write(&callee, &chain.0, d, written);
                }
            }
        }
        // `(...args)`: the rest parameter holds the remaining arguments.
        if let Some(rest) = &t.def.params().rest {
            let n = t.def.params().items.len();
            let ds: BTreeSet<D> = args.iter().skip(n).flat_map(Val::data).collect();
            let v = if ds.is_empty() { Val::Unknown } else { Val::Data(ds) };
            self.bind_pattern(&mut callee, &rest.rest.argument, v, &Ty::default(), Bind::Param);
        }
        self.binding -= usize::from(key.is_some());
        callee.inset.extend(&given);
        callee.inset.extend(&shown);
        if let Some((map, s)) = &reuse {
            if self.recording == 0 {
                self.read_parts.truncate(parts_from);
            }
            let result = self.replay(s, map, &mut callee);
            if s.decides {
                self.decide_callers(&t.box_id);
            }
            callee.ret = vec![result];
            callee.made_below = s.made_below.clone();
            callee.made_below.insert(s.born);
            // As deep as the reused walk went, for a walk running above that may be reused.
            self.deepest = self.deepest.max(self.stack.len().saturating_add(s.reach.calls));
            if let Some(n) = s.reach.inlined {
                let at = self.inline_depth.saturating_add(n);
                self.deepest_inline = Some(self.deepest_inline.map_or(at, |d| d.max(at)));
            }
        } else if inline {
            callee.inset.extend(&frame.inset);
            callee.conds = frame.conds.clone();
            self.inline_depth += 1;
            self.walk_body(&mut callee, t.def, t.closure);
            self.inline_depth -= 1;
        } else {
            let entry_len = self.stack.len();
            let outer_cuts = std::mem::take(&mut self.cuts);
            let outer_limited = std::mem::take(&mut self.limited);
            let (handlers, repeating) = (self.handlers.len(), self.repeating_adds);
            let (exchanges, journal, entered, read, parts, queues) =
                (self.exchanges.len(), self.journal.len(), self.entered.len(), self.read_stores.len(), parts_from, self.read_queues.len());
            self.recording += usize::from(key.is_some());
            if key.is_some() {
                self.recording_born.push(born);
            }
            if self.recording > 0 {
                self.entered.push(summary::box_hash(&t.box_id));
            }
            let decisions = self.decisions;
            let outer_deepest = std::mem::replace(&mut self.deepest, entry_len);
            let outer_inline = self.deepest_inline.take();
            self.stack.push(t.box_id.clone());
            self.walk_body(&mut callee, t.def, t.closure);
            self.stack.pop();
            let reach = summary::Reach {
                calls: self.deepest.saturating_sub(entry_len),
                inlined: self.deepest_inline.map(|d| d.saturating_sub(self.inline_depth)),
            };
            self.deepest = self.deepest.max(outer_deepest);
            self.deepest_inline = self.deepest_inline.max(outer_inline);
            self.recording -= usize::from(key.is_some());
            if key.is_some() {
                self.recording_born.pop();
            }
            // Cut-offs at boxes this walk pushed are its own; the rest it needs running.
            let mut cuts = std::mem::replace(&mut self.cuts, outer_cuts);
            cuts.retain(|(at, _)| *at < entry_len);
            let limited = self.limited;
            self.limited |= outer_limited;
            // A walk that handed out handlers runs them once (Rule 6.10), and a repeating add it met is
            // a schedule no reuse gives again (Rule 6.18): neither is reused.
            if let Some(key) = key.filter(|_| !limited && self.handlers.len() == handlers && self.repeating_adds == repeating) {
                let summary = summary::Summary {
                    args: args.to_vec(),
                    env,
                    result: Val::Unknown,
                    updated: callee.updated.clone(),
                    delivered: callee.delivered.clone(),
                    born: (born, self.data.len()),
                    made_below: callee.made_below.clone(),
                    needs: cuts.iter().map(|(_, b)| b.clone()).collect(),
                    entered: summary::sorted(self.entered.get(entered..).unwrap_or_default()),
                    reads: summary::first_seen(self.read_stores.get(read..).unwrap_or_default()),
                    effects: self.kept_effects(journal, born),
                    exchanges: self.kept_exchanges(exchanges, journal, born),
                    idents: idents.unwrap_or_default(),
                    inputs: self.inputs(born),
                    parts: HashMap::new(),
                    parts_read: self.parts_read(parts, born),
                    queues: summary::first_seen(self.read_queues.get(queues..).unwrap_or_default()),
                    reach,
                    made: Box::default(),
                    decides: self.decisions != decisions,
                };
                fresh = Some((key, summary));
            }
            if self.recording == 0 {
                self.journal.clear();
                self.entered.clear();
                self.read_stores.clear();
                self.read_parts.clear();
                self.read_queues.clear();
            }
            self.cuts.extend(cuts);
        }
        let result = match callee.ret.as_slice() {
            [single @ (Val::Closure(_) | Val::Func(..) | Val::Group(..))] => single.clone(),
            rets => {
                // A function that sometimes returns `null` or `undefined` gives what else it
                // returns: those carry no data (Rule 2.14).
                let all: BTreeSet<D> = rets.iter().flat_map(Val::data).collect();
                let empty = |d: &D| matches!(self.data.at(*d).literal.as_deref(), Some("null" | "undefined"));
                if all.iter().any(|d| !empty(d)) { Val::Data(all.into_iter().filter(|d| !empty(d)).collect()) } else { Val::Data(all) }
            }
        };
        // A walk is not kept when what it gives holds functions over the data it was given
        // that a reuse cannot remap: ones nested too deep, and ones on data it made (Rule 1.21).
        if let Some((key, mut s)) = fresh
            && !summary::too_deep(&|c| &self.closures.at(c).env, &result, 0)
            && self.fn_fields.range(born..).next().is_none()
        {
            s.result = result.clone();
            s.parts = self.part_states(&s);
            s.made = self.made_carried(&s, &result).into_iter().map(|d| (d, self.made_state(d))).collect();
            self.summaries.insert(key, std::sync::Arc::new(s));
        }
        if inline {
            for (d, from) in callee.updated {
                frame.updated.entry(d).or_default().extend(from);
            }
            frame.inset.extend(callee.inset);
            frame.delivered.extend(callee.delivered);
            frame.made_below.absorb(callee.made_below);
            return result;
        }
        let fn_name = t.box_id.rsplit_once(['#', '.']).map_or(t.box_id.as_str(), |(_, n)| n);
        for d in result.data() {
            if self.data.at(d).name.is_none() {
                self.data.at_mut(d).hint.get_or_insert_with(|| format!("{fn_name}()"));
            }
        }
        let mut got = result.data();
        // An update is part of the result for every caller that passed the datum in (Rule 5.4).
        for (d, from) in std::mem::take(&mut callee.updated) {
            self.effect(Effect::Update(t.box_id.clone(), d, from.clone()));
            if given.contains(&d) {
                got.insert(d);
            }
            // The caller updates only what it had before the call: a datum made and changed
            // below it is part of what the call made (Rule 5.6), also when a reused walk made it
            // earlier, unless the caller passed it in.
            let made_below = d >= born || (callee.made_below.contains(d) && !given.contains(&d));
            if !made_below && self.data.at(d).created_in.as_deref() != Some(frame.box_id.as_str()) {
                let r = self.resolve_in(frame, &from);
                frame.updated.entry(d).or_default().extend(r);
            }
        }
        // Delivered data are got back all the way up to the use case's actor (Rule 6.3).
        got.extend(&callee.delivered);
        frame.delivered.extend(&callee.delivered);
        frame.made_below.absorb(std::mem::take(&mut callee.made_below));
        if !quiet || !shown.is_empty() || !got.is_empty() {
            let conds = frame.conds.clone();
            self.exchange_when(&frame.box_id, &t.box_id, shown, got.clone(), &conds);
            if let Some(x) = self.exchanges.last_mut() {
                x.site = self.sites.last().copied().filter(|s| s.1 != u32::MAX);
            }
        }
        frame.inset.extend(&got);
        result
    }

    /// What makes this call of `t` like an earlier one, and the idents of its data as it
    /// begins; `None` when it cannot reuse a walk: given data that hold functions, which
    /// close over data a key does not see (Rule 1.21).
    fn summary_key(&mut self, t: &Target<'a>, args: &[Val]) -> Option<(summary::Digest, summary::Idents)> {
        let site = self.sites.last().copied();
        let mut names: Vec<&String> = t.env.keys().collect();
        names.sort();
        let given = summary::data_of(&self.data, &self.closures, args.iter().chain(names.into_iter().filter_map(|n| t.env.get(n))));
        if given.iter().any(|d| self.fn_fields.contains_key(d)) {
            return None;
        }
        let memo = &mut self.idents;
        let shapes = args.iter().map(|a| summary::shape(&self.data, &self.closures, a, 0, memo)).collect::<Option<Vec<_>>>()?;
        let env = summary::env_shape(&self.data, &self.closures, &t.env, 0, memo)?;
        let paths = site.and_then(|s| self.arg_paths.get(&s)).cloned();
        let field_paths =
            site.map(|(f, at)| (0..args.len()).map(|i| self.arg_field_paths.get(&(f, at, i)).cloned()).collect()).unwrap_or_default();
        let mut sites: Vec<(usize, u32)> = self.sites.iter().rev().take(summary::CONTEXT).copied().collect();
        sites.reverse();
        let aliases = summary::aliases(&given);
        let idents = summary::idents(&self.data, &given, &mut self.idents);
        let def = (t.file, t.def.span_start());
        let key = summary::Key { box_id: t.box_id.clone(), def, sites, case: self.case, args: shapes, env, paths, field_paths, aliases };
        Some((key.digest(), idents))
    }

    /// The earlier call's data that this call's stand for, paired by how each call's data
    /// were made as it began (`idents`); `None` when one finds no partner.
    fn pairing(
        &self,
        s: &summary::Summary,
        args: &[Val],
        env: &HashMap<String, Val>,
        idents: &[(D, summary::Ident)],
    ) -> Option<HashMap<D, D>> {
        let mut map = HashMap::new();
        let ids = summary::Began { old: &s.idents, new: idents };
        let args_pair = s.args.iter().zip(args).all(|(old, new)| summary::pair(&self.data, &self.closures, (old, new), ids, &mut map, 0));
        (args_pair && summary::pair_env(&self.data, &self.closures, (&s.env, env), ids, &mut map, 0)).then_some(map)
    }

    /// The data made from `born` on that were made from older data, and those older data.
    fn inputs(&mut self, born: D) -> Box<[u32]> {
        let older = |ds: &BTreeSet<D>| -> Box<[D]> { ds.iter().copied().filter(|x| self.older(*x, born)).collect() };
        let inputs: Vec<Effect> = (born..self.data.len())
            .filter_map(|d| {
                let x = self.data.at(d);
                let (deps, members) = (older(&x.deps), older(&x.members));
                (!deps.is_empty() || !members.is_empty()).then_some(Effect::Inputs(d, deps, members))
            })
            .collect();
        inputs.iter().map(|e| self.effects.id(e)).collect()
    }

    /// Gives a call what an earlier walk like it gave, its data mapped from the earlier
    /// call's arguments onto this one's (Rule 5.1). Returns the result.
    fn replay(&mut self, s: &summary::Summary, pairs: &HashMap<D, D>, callee: &mut Frame) -> Val {
        let map = &Remap { pairs, parts: &s.parts };
        // Where what this replay notes of the parts it reaches begins: see the end.
        let noted = self.read_parts.len();
        // What the walk made is one datum for both calls, made from this call's data too.
        // Only a datum drawn apart from the one it stands for is added: a twin of the same
        // name, made at the same place, shares its label (Rule 2.12), and would only be
        // numbered apart from it.
        for id in &s.inputs {
            if let Effect::Inputs(made, deps, members) = self.effects.get(*id).clone() {
                self.add_inputs(map, made, &deps, &members);
            }
        }
        for (d, from) in &s.updated {
            let d = self.remap(map, *d);
            let from: BTreeSet<D> = self.remap_all(map, from);
            callee.updated.entry(d).or_default().extend(from);
        }
        callee.delivered = self.remap_all(map, &s.delivered);
        // What the walk recorded below the call, for this call's data: one more line where
        // the data differ, merged with the earlier one when they are drawn alike. A walk
        // running above keeps all of it, changed or not, for calls like its own.
        for &id in s.effects.iter().chain(s.exchanges.iter()) {
            let e = self.effects.get(id).clone();
            if let Effect::Inputs(made, deps, members) = &e {
                self.add_inputs(map, *made, deps, members);
                continue;
            }
            // A field path is the run's state, which later walks may have changed since.
            if matches!(e, Effect::FieldPath(..)) {
                self.effect(e);
                continue;
            }
            let r = self.remap_effect(map, &e);
            if r != e {
                self.effect(r);
            } else if self.recording > 0 {
                self.journal.push(id);
            }
        }
        // The walk running this call enters what the reused walk entered.
        if self.recording > 0 {
            self.entered.extend(s.entered.iter());
            self.read_stores.extend(s.reads.iter());
            self.read_queues.extend(s.queues.iter().cloned());
            // This call's parts as the reused walk found them, before it ran: the reuse was
            // given them so. Ahead of what the replay noted, since the replay leaves them as
            // the walk did (typed, made), and the walk running this call keeps what it found first.
            let found: Vec<(D, summary::Found)> =
                s.parts_read.iter().filter_map(|(part, found)| Some((self.counterpart(pairs, *part)?, *found))).collect();
            let at = noted.min(self.read_parts.len());
            self.read_parts.splice(at..at, found);
        }
        // The walk it reuses needed these boxes running: so does the walk running this call.
        for b in &s.needs {
            if let Some(at) = self.stack.iter().position(|x| x == b) {
                self.cut(at, b);
            }
        }
        self.remap_val(map, &s.result, 0)
    }

    /// `made`, made by an earlier walk from `deps` and `members`, is made from what this call's
    /// data stand for too, where they are drawn apart. A walk running above that `made` is
    /// older than keeps that, for calls like its own; a younger one sees it in what it made.
    fn add_inputs(&mut self, map: &Remap<'_>, made: D, deps: &[D], members: &[D]) {
        if self.recording_born.last().is_some_and(|b| made < *b) {
            let (all_deps, all_members) =
                (deps.iter().map(|d| self.remap(map, *d)).collect(), members.iter().map(|d| self.remap(map, *d)).collect());
            self.journal(&Effect::Inputs(made, all_deps, all_members));
        }
        let deps = self.apart(map, deps);
        let members = self.apart(map, members);
        if !deps.is_empty() || !members.is_empty() {
            let x = self.data.at_mut(made);
            x.deps.extend(deps);
            x.members.extend(members);
            self.idents.forget(made);
        }
    }

    /// The data of this call that `ds` of an earlier call stand for and that are drawn apart
    /// from them: another name, literal or call, or made elsewhere.
    fn apart(&mut self, map: &Remap<'_>, ds: &[D]) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        for d in ds {
            let x = self.remap(map, *d);
            if x != *d && !self.drawn_alike(x, *d) {
                out.insert(x);
            }
        }
        out
    }

    /// Whether `a` and `b` share a label: the same name, literal and call, made at the same
    /// place (Rule 2.12).
    fn drawn_alike(&self, a: D, b: D) -> bool {
        let (a, b) = (self.data.at(a), self.data.at(b));
        a.name == b.name && a.literal == b.literal && a.hint == b.hint && a.site == b.site
    }

    /// The parts of data older than `born` the walk reached from `from` on, each as first
    /// found.
    fn parts_read(&self, from: usize, born: D) -> Box<[(D, summary::Found)]> {
        summary::first_seen(self.read_parts.get(from..).unwrap_or_default()).into_iter().filter(|(d, _)| self.older(*d, born)).collect()
    }

    /// Whether each part `s`'s walk reached of what it was given is, for this call, as the walk
    /// found it: a part the walk made may be missing still. One it found otherwise, or learned
    /// of later, would be walked otherwise (Rule 6.12).
    fn parts_alike(&self, s: &summary::Summary, pairs: &HashMap<D, D>) -> bool {
        s.parts_read.iter().all(|(part, found)| {
            let now = self.counterpart(pairs, *part);
            let state = now.map_or_else(summary::unlearned, |x| summary::dispatch(self.data.at(x)));
            state == found.state || (found.made && now.is_none())
        })
    }

    /// Whether what `s`'s walk gives back and did not get, with a class, still comes after the
    /// given data its result holds, closures' captures included. A walk made it after them, or a
    /// reuse inside it gave it then; a reuse gives the same datum, which a datum given now, made
    /// since, would come after, and a union picks the first datum with a class (Rule 2.14).
    fn made_after_given(&self, s: &summary::Summary, pairs: &HashMap<D, D>) -> bool {
        let made = |d: &D| s.made.iter().any(|(m, _)| m == d);
        let classed = |d: &D| {
            let datum = self.data.at(*d);
            datum.class.is_some() || datum.ty.class.is_some()
        };
        let Some(first) = s.made.iter().map(|(d, _)| d).filter(|d| classed(d)).min() else { return true };
        self.carried([&s.result]).iter().filter(|d| !made(d)).all(|d| pairs.get(d).is_none_or(|now| now < first))
    }

    /// The datum of this call that `d` of an earlier call stands for, without making one: an
    /// argument, a part of one that exists, or `d` itself (a datum no argument holds).
    fn counterpart(&self, pairs: &HashMap<D, D>, d: D) -> Option<D> {
        if let Some(x) = pairs.get(&d) {
            return Some(*x);
        }
        let datum = self.data.at(d);
        let Some((p, _)) = datum.part_of else { return Some(d) };
        let np = self.counterpart(pairs, p)?;
        if np == p {
            return Some(d);
        }
        self.intern.get(&Origin::Part(np, datum.part_key.clone().unwrap_or_default())).copied()
    }

    /// How each part a reuse of `s` may make again for its call dispatched once the walk was
    /// done: the parts of data it was given that its effects, lines and result carry. Only
    /// parts that dispatch otherwise than a new one are kept.
    fn part_states(&self, s: &summary::Summary) -> HashMap<D, summary::Dispatch> {
        let mut carried: BTreeSet<D> = BTreeSet::new();
        for id in s.effects.iter().chain(s.exchanges.iter()).chain(s.inputs.iter()) {
            self.effects.get(*id).any(|d| {
                carried.insert(d);
                false
            });
        }
        carried.extend(s.updated.iter().flat_map(|(d, from)| std::iter::once(d).chain(from)));
        carried.extend(&s.delivered);
        carried.extend(self.carried([&s.result]));
        let mut out = HashMap::new();
        for d in carried {
            let mut cur = Some(d);
            while let Some(x) = cur {
                let datum = self.data.at(x);
                let Some((parent, _)) = datum.part_of else { break };
                if !out.contains_key(&x) && (datum.ty != Ty::default() || datum.context || datum.class.is_some()) {
                    out.insert(x, summary::Dispatch { ty: datum.ty.clone(), context: datum.context, class: datum.class.clone() });
                }
                cur = Some(parent);
            }
        }
        out
    }

    /// The data a reuse of `s` would give back as they are: what its result carries, closures'
    /// captures included, that is not of what the walk was given (those are remapped). The
    /// walk made them, or a reuse inside it gave them.
    fn made_carried(&self, s: &summary::Summary, result: &Val) -> BTreeSet<D> {
        let given = self.carried(s.args.iter().chain(s.env.values()));
        let of_given = |d: D| {
            let mut cur = Some(d);
            while let Some(x) = cur {
                if given.contains(&x) {
                    return true;
                }
                cur = self.data.at(x).part_of.map(|(p, _)| p);
            }
            false
        };
        self.carried([result]).into_iter().filter(|d| !of_given(*d)).collect()
    }

    /// The data `vals` carry, through groups and as deep as `remap_val` remakes functions.
    fn carried<'v>(&'v self, vals: impl IntoIterator<Item = &'v Val>) -> BTreeSet<D> {
        let mut out = BTreeSet::new();
        let mut todo: Vec<(&Val, usize)> = vals.into_iter().map(|v| (v, 0)).collect();
        while let Some((v, depth)) = todo.pop() {
            match v {
                Val::Data(ds) => out.extend(ds),
                Val::Group(items, ..) => todo.extend(items.iter().map(|(_, v)| (v, depth))),
                Val::Closure(c) if depth < summary::MAX_SHAPE_DEPTH => {
                    todo.extend(self.closures.at(*c).env.values().map(|v| (v, depth + 1)));
                }
                _ => {}
            }
        }
        out
    }

    /// Whether `d` was there before data numbered from `born` were made, or is a part of
    /// such a datum: a later call's data stand in for it.
    fn older(&self, d: D, born: D) -> bool {
        d < born || self.data.at(d).part_of.is_some_and(|(p, _)| self.older(p, born))
    }

    /// The effects journalled from `from` on that touch older data, once each, in the order
    /// the walk made them: the first binding of a datum names it (Rule 2.2).
    fn kept_effects(&mut self, from: usize, born: D) -> Box<[u32]> {
        let journal = self.journal.get(from..).unwrap_or_default();
        let mut seen: HashSet<u32> = HashSet::new();
        let mut kept: Vec<u32> = journal
            .iter()
            .copied()
            .filter(|id| {
                let e = self.effects.get(*id);
                !matches!(e, Effect::Line(..)) && e.any(|d| self.older(d, born)) && seen.insert(*id)
            })
            .collect();
        // Each store's last field path is the one it holds once the walk is done.
        let mut paths: BTreeMap<&str, &str> = BTreeMap::new();
        for id in journal {
            if let Effect::FieldPath(store, path) = self.effects.get(*id) {
                paths.insert(store, path);
            }
        }
        let paths: Vec<Effect> = paths.into_iter().map(|(store, path)| Effect::FieldPath(store.to_owned(), path.to_owned())).collect();
        kept.extend(paths.iter().map(|e| self.effects.id(e)));
        kept.into()
    }

    /// The exchanges made from `from` on, and the lines journalled from `journal` on (those
    /// reused walks gave unchanged), that carry older data: one per line with what each
    /// carried together (Rule 1.19).
    fn kept_exchanges(&mut self, from: usize, journal: usize, born: D) -> Box<[u32]> {
        /// One line as it is gathered: the first exchange like it, and what all of them carried.
        struct Gathered {
            like: usize,
            written: Option<D>,
            given: BTreeSet<D>,
            got: BTreeSet<D>,
            receiver: Box<[D]>,
        }
        let mut lines: BTreeMap<LineKey<'_>, Gathered> = BTreeMap::new();
        let mut keep = |like: usize, given: &[D], got: &[D], written: Option<D>, receiver: &[D]| {
            if !given.iter().chain(got).chain(&written).chain(receiver).any(|d| self.older(*d, born)) {
                return;
            }
            let x = self.like(like);
            let key =
                (x.asker.as_str(), x.answerer.as_str(), x.case, &x.when, written, x.site, &x.function, &x.target, x.at, receiver.into());
            let line = lines.entry(key).or_insert_with(|| Gathered {
                like,
                written,
                given: BTreeSet::new(),
                got: BTreeSet::new(),
                receiver: receiver.into(),
            });
            line.given.extend(given);
            line.got.extend(got);
        };
        let none: &[D] = &[];
        for (i, x) in self.exchanges.iter().enumerate().skip(from) {
            let receiver = self.receivers.get(&i).map_or(none, |r| &**r);
            // Most lines below a walk carry only what it made: test before copying any.
            if x.given.iter().chain(&x.got).chain(&x.written).chain(receiver).any(|d| self.older(*d, born)) {
                let (given, got): (Vec<D>, Vec<D>) = (x.given.iter().copied().collect(), x.got.iter().copied().collect());
                keep(i, &given, &got, x.written, receiver);
            }
        }
        for id in self.journal.get(journal..).unwrap_or_default() {
            if let Effect::Line(like, given, got, written, receiver) = self.effects.get(*id) {
                keep(*like, given, got, *written, receiver);
            }
        }
        let lines: Vec<Effect> = lines
            .into_values()
            .map(|g| Effect::Line(g.like, g.given.into_iter().collect(), g.got.into_iter().collect(), g.written, g.receiver))
            .collect();
        lines.iter().map(|e| self.effects.id(e)).collect()
    }

    /// The run's exchange a line is like.
    #[expect(
        clippy::indexing_slicing,
        reason = "exchanges only grow while summaries are kept: `setup` drops the summaries when it trims them"
    )]
    fn like(&self, like: usize) -> &Exchange {
        &self.exchanges[like]
    }

    /// [`Self::remap`] for each of `ds`, in order and once each.
    fn remap_all<'d, T: FromIterator<D>>(&mut self, map: &Remap<'_>, ds: impl IntoIterator<Item = &'d D>) -> T {
        let set: BTreeSet<D> = ds.into_iter().map(|d| self.remap(map, *d)).collect();
        set.into_iter().collect()
    }

    fn remap_effect(&mut self, map: &Remap<'_>, e: &Effect) -> Effect {
        match e {
            Effect::Bind(d, kind, b, l) => Effect::Bind(self.remap(map, *d), *kind, *b, *l),
            Effect::Read(b, d) => Effect::Read(b.clone(), self.remap(map, *d)),
            Effect::StoreWrite(st, d, ds, own) => Effect::StoreWrite(st.clone(), self.remap(map, *d), self.remap_all(map, ds), *own),
            Effect::Deliver(b, ds) => Effect::Deliver(b.clone(), self.remap_all(map, ds)),
            Effect::SinkInputs(ds) => Effect::SinkInputs(self.remap_all(map, ds)),
            Effect::SinkResult(d) => Effect::SinkResult(self.remap(map, *d)),
            Effect::Called(ds) => Effect::Called(self.remap_all(map, ds)),
            Effect::Update(b, d, ds) => Effect::Update(b.clone(), self.remap(map, *d), self.remap_all(map, ds)),
            Effect::FieldPath(..) => e.clone(),
            Effect::Line(like, given, got, written, receiver) => Effect::Line(
                *like,
                self.remap_all(map, given.iter()),
                self.remap_all(map, got.iter()),
                written.map(|d| self.remap(map, d)),
                self.remap_all(map, receiver.iter()),
            ),
            Effect::Typed(d, ty) => Effect::Typed(self.remap(map, *d), ty.clone()),
            Effect::Inputs(d, deps, members) => {
                Effect::Inputs(self.remap(map, *d), self.remap_all(map, deps.iter()), self.remap_all(map, members.iter()))
            }
            Effect::Deps(d, deps) => Effect::Deps(self.remap(map, *d), self.remap_all(map, deps.iter())),
        }
    }

    /// The datum of this call that `d` of an earlier call stands for: an argument, a part of
    /// one, or `d` itself (made by the walk, or by no call).
    fn remap(&mut self, map: &Remap<'_>, d: D) -> D {
        if let Some(x) = map.pairs.get(&d) {
            return *x;
        }
        if let Some((p, elem)) = self.data.at(d).part_of {
            let np = self.remap(map, p);
            if np != p {
                let key = self.data.at(d).part_key.clone().unwrap_or_default();
                // The part dispatches as the earlier call's did when its walk was done: a
                // context draws, a class's methods resolve. Not as it does now: what was learned
                // of it since is not this call's.
                let (ty, context, class) = map.parts.get(&d).map_or_else(Default::default, |w| (w.ty.clone(), w.context, w.class.clone()));
                let np = self.part(np, &key, elem, &ty);
                let part = self.data.at_mut(np);
                part.context |= context;
                if part.class.is_none() {
                    part.class = class;
                }
                return np;
            }
        }
        d
    }

    /// [`Self::remap`] for a value. A function the walk returned closes over this call's data,
    /// not the earlier call's: it is made again with its environment remapped.
    fn remap_val(&mut self, map: &Remap<'_>, v: &Val, depth: usize) -> Val {
        match v {
            Val::Data(ds) => Val::Data(ds.iter().map(|d| self.remap(map, *d)).collect()),
            Val::Group(items, file, start) => {
                Val::Group(items.iter().map(|(k, v)| (k.clone(), self.remap_val(map, v, depth))).collect(), *file, *start)
            }
            Val::Closure(c) if depth < summary::MAX_SHAPE_DEPTH && !map.pairs.is_empty() => {
                let old = self.closures.at(*c);
                let (def, file, box_id, inv) = (old.def, old.file, old.box_id.clone(), old.inv);
                let was = old.env.clone();
                let env: HashMap<String, Val> = was.iter().map(|(k, v)| (k.clone(), self.remap_val(map, v, depth + 1))).collect();
                // Nothing it closes over moved: it is the same function.
                if env.iter().all(|(k, v)| was.get(k).is_some_and(|w| same_val(w, v))) {
                    return Val::Closure(*c);
                }
                self.closures.push(Closure { def, file, box_id, env, inv });
                let made = self.closures.len() - 1;
                // Made again, it still runs only after its maker returned (Rule 6.16).
                if self.deferred_closures.contains(c) {
                    self.deferred_closures.insert(made);
                }
                Val::Closure(made)
            }
            other => other.clone(),
        }
    }

    /// Runs one event handler as its own use case (Rule 6.2): the User's, unless the entry or a
    /// jsx entry point names another actor (Rule 6.15).
    fn run_handler(&mut self, h: &Handler) {
        self.case += 1;
        let Some(t) = self.target(Val::Closure(h.closure)) else {
            return;
        };
        if h.prop.is_empty() {
            return self.run_site_handler(h, t);
        }
        // An event prop: `on` and the event (`onClick`).
        let event = h.prop.strip_prefix("on").unwrap_or(&h.prop);
        // By site and prop: two handlers on one line are given two events (`onClick`, `onBlur`).
        let ev = self.event_datum(&format!("{} {}", h.site, h.prop), event);
        // An entry with a site names its actor; otherwise the jsx entry point that names the prop
        // does (Rule 6.15), or the User.
        let actor =
            if self.site.is_some() { self.entry_actor.clone() } else { self.ws.catalog.jsx_actor(&h.prop).unwrap_or("User").to_owned() };
        self.actors.push(format!("actor {actor} : dom-event {} {}", h.prop, h.site));
        let mut frame = Frame::new(t.file, t.box_id.clone());
        frame.inv = t.inv;
        frame.locals = t.env;
        if let Some(p) = t.def.params().items.first() {
            self.bind_pattern(&mut frame, &p.pattern, Val::one(ev), &Ty::default(), Bind::Param);
        }
        frame.inset.insert(ev);
        self.stack = vec![t.box_id.clone()];
        let was = self.deferred.replace(t.box_id.clone());
        self.exec_body(&mut frame, t.def);
        self.deferred = was;
        for (d, from) in std::mem::take(&mut frame.updated) {
            self.updates.entry((t.box_id.clone(), d)).or_default().extend(from);
        }
        let got = frame.delivered.clone();
        self.exchange(&format!("actor:{actor}"), &t.box_id, BTreeSet::from([ev]), got);
    }
}

impl<'a> Run<'_, 'a> {
    /// What a use case's actor gets back from its entry box: what it returns, without what
    /// sink calls returned. A returned object literal gives what it holds (Rule 2.10); a key
    /// that holds a different value in different returns is one datum, the output's field,
    /// made from all of them: `{ status: "failed" }` and `{ status: "skipped" }` give status
    /// (Rule 2.13).
    fn returned(&mut self, frame: &Frame, box_id: &str) -> BTreeSet<D> {
        let mut got = BTreeSet::new();
        let mut objects = false;
        for d in frame.ret.iter().flat_map(Val::data) {
            if self.sink_results.contains(&d) {
                continue;
            }
            let x = self.data.at(d);
            let unnamed = x.name.is_none() && x.literal.is_none() && x.hint.is_none();
            if unnamed && x.created_in.as_deref() == Some(box_id) && !x.deps.is_empty() {
                objects = true;
                got.extend(x.deps.clone());
            } else {
                got.insert(d);
            }
        }
        if !objects {
            return got;
        }
        let mut by_key: BTreeMap<String, BTreeSet<D>> = BTreeMap::new();
        for d in frame.ret.iter().flat_map(Val::data) {
            for (k, ds) in self.data.at(d).fields.clone() {
                by_key.entry(k).or_default().extend(ds);
            }
        }
        for (k, ds) in by_key.into_iter().filter(|(_, ds)| ds.len() > 1) {
            let field = self.datum(Origin::Event(format!("{box_id}=>{k}")));
            self.data.at_mut(field).name = Some(k.clone());
            self.data.at_mut(field).output = true;
            self.data.at_mut(field).created_in = Some(box_id.to_owned());
            self.data.at_mut(field).deps.extend(ds.iter().copied());
            self.idents.forget(field);
            for d in &ds {
                got.remove(d);
            }
            got.insert(field);
        }
        got
    }

    /// Runs a function handed to something outside as its own use case: the entry's actor
    /// gives its parameters and gets what it returns or delivers (Rule 6.10).
    fn run_site_handler(&mut self, h: &Handler, t: Target<'a>) {
        let actor = self.entry_actor.clone();
        self.actors.push(format!("actor {actor} : handler {}", h.site));
        let mut frame = Frame::new(t.file, t.box_id.clone());
        frame.inv = t.inv;
        frame.locals = t.env;
        let mut given = BTreeSet::new();
        let given_types = self.param_types.get(&h.closure).cloned();
        for (i, p) in t.def.params().items.iter().enumerate() {
            let mut ty = self.ann_ty_in(t.file, p.type_annotation.as_deref());
            if ty.named.is_none()
                && let Some((module, types)) = &given_types
                && let Some(name) = types.get(i)
            {
                ty.named = Some((module.clone(), name.clone()));
            }
            let d = self.datum(Origin::Event(format!("{}/{i}", h.site)));
            self.data.at_mut(d).optional = p.optional || ty.optional;
            // A reply is the way back to the actor, not something the actor gives.
            let channel = ty.named.as_ref().is_some_and(|(m, t)| self.ws.catalog.sink_type(m, t));
            if !channel {
                given.insert(d);
            }
            self.bind_pattern(&mut frame, &p.pattern, Val::one(d), &ty, Bind::Param);
        }
        frame.inset.extend(&given);
        self.stack = vec![t.box_id.clone()];
        let was = self.deferred.replace(t.box_id.clone());
        self.exec_body(&mut frame, t.def);
        self.deferred = was;
        for (d, from) in std::mem::take(&mut frame.updated) {
            self.updates.entry((t.box_id.clone(), d)).or_default().extend(from);
        }
        let mut got = self.returned(&frame, &t.box_id);
        got.extend(&frame.delivered);
        self.exchange(&format!("actor:{actor}"), &t.box_id, given, got);
    }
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
    setup_given: Option<(String, BTreeSet<D>)>,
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
    pub given: BTreeSet<String>,
    pub got: BTreeSet<String>,
}

impl Model {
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
        if let Some((b, given)) = &self.setup_given {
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
