//! The boundary and built-in catalogs (spec: Rule 5, Rule 6): what calls that leave the workspace mean.
//!
//! The built-in table ships in `catalog.toml`; a project adds its own in `.flowmap/catalog.toml`. Both are
//! data: nothing in them is run.

use serde::Deserialize;

const BUILTIN: &str = include_str!("catalog.toml");

/// The highest argument index an entry may name: no call has more, and an index read from
/// the project's file must not size anything it likes.
pub const MAX_ARG: usize = 64;

/// The most `/`-separated parts a files pattern may have: matching one costs its parts times a
/// path's, and the pattern is read from the project's file.
pub const MAX_PATTERN: usize = 32;

/// A function from a package that delivers one of its arguments to the actor.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Sink {
    /// The package it is imported from, as written: `browser-fs-access`.
    pub module: String,
    /// The exported name: `fileSave`.
    pub function: String,
    /// Index of the delivered argument; the others shape the delivery (Rule 8.4).
    pub payload: usize,
    /// The actor it delivers to; without one, the use case's actor (Rule 6.3).
    #[serde(default)]
    pub actor: Option<String>,
    /// Index of the argument that names where on the actor it goes: the queue of
    /// `dispatch(QueueName.SocialIngestionFilter, job)` (Rule 6.14).
    #[serde(default)]
    pub target_arg: Option<usize>,
    /// Index of an options argument: when the object given there has a `repeat` key, the
    /// call is a schedule, the Scheduler's use case (`BullMQ`'s repeatable jobs, Rule 6.18).
    #[serde(default)]
    pub repeat_arg: Option<usize>,
}

/// A function an actor answers: `fetch` (Server), `fileOpen` (User).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActorCall {
    pub module: String,
    pub function: String,
    /// The answering actor: one word, such as `Server` or `User`.
    pub actor: String,
}

/// A method that runs the function it is given with a value like its receiver, and gives
/// back what that returns: `prisma.$transaction(async (tx) => …)` (Rule 6.11).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Callback {
    pub module: String,
    /// `Type.method`; the function's first parameter has the type `Type`.
    pub function: String,
}

/// A method that returns its receiver: `reply.code(201)` is `reply` (Rule 6.12).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fluent {
    pub module: String,
    pub function: String,
}

/// A method that is handed a function it will call with parameters of known types, such
/// as a route handler given `(request, reply)` (Rule 6.12).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Handler {
    pub module: String,
    pub function: String,
    /// The handler is this key of an object argument; without one, any function argument.
    #[serde(default)]
    pub option: Option<String>,
    /// The handler's parameter types, in order, from `module`.
    pub params: Vec<String>,
}

/// A catalog entry the walk applied at a call: which entry, by its kind and own key, and
/// where (design: Teaching Flowmap). An entry with none in any use case is stale.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "CatalogHit"))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct Hit {
    /// `rel:line` of the call.
    pub site: String,
    /// The entry's table: `sink`, `exchange`, `callback`, `fluent`, `handler` or `ignore`.
    pub kind: String,
    pub module: String,
    /// The entry's function as written, `*` and all.
    pub function: String,
    /// The box that makes the call.
    pub box_id: String,
}

/// A call the team says has no effect that matters, such as a pure helper: it is not
/// listed among the calls no entry covers (design: Teaching Flowmap).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ignore {
    pub module: String,
    pub function: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Mutators {
    pub methods: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    /// The file format; this analyzer reads 1, and refuses a newer one.
    #[serde(default)]
    pub version: Option<i64>,
    #[serde(default)]
    pub sink: Vec<Sink>,
    #[serde(default)]
    pub exchange: Vec<ActorCall>,
    #[serde(default)]
    pub mutator: Vec<Mutators>,
    #[serde(default)]
    pub callback: Vec<Callback>,
    #[serde(default)]
    pub fluent: Vec<Fluent>,
    #[serde(default)]
    pub handler: Vec<Handler>,
    #[serde(default)]
    pub ignore: Vec<Ignore>,
    #[serde(default)]
    pub entry_point: Vec<EntryPoint>,
}

impl Catalog {
    /// The built-in catalog as written, for the app to list.
    #[must_use]
    pub const fn builtin_text() -> &'static str {
        BUILTIN
    }

    /// The catalog that ships with the analyzer.
    ///
    /// # Panics
    ///
    /// If the catalog built into the analyzer does not parse, which its tests rule out.
    #[expect(clippy::expect_used, reason = "the built-in catalog is a constant, and its tests parse it")]
    #[must_use]
    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("the built-in catalog parses")
    }

    /// # Errors
    ///
    /// When `text` is not catalog TOML, or its `version` is not 1; the message says which.
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        match c.version {
            None | Some(1) => {}
            Some(v) if v > 1 => {
                return Err(format!("version {v} is newer than this Flowmap reads (1)"));
            }
            Some(v) => return Err(format!("version must be 1, not {v}")),
        }
        let sinks = c.sink.iter().flat_map(|s| {
            [("payload", Some(s.payload)), ("target_arg", s.target_arg), ("repeat_arg", s.repeat_arg)]
                .map(|(name, at)| (s.function.as_str(), name, at))
        });
        let points = c.entry_point.iter().flat_map(|p| match p {
            EntryPoint::Call { function, handler, title, .. } => {
                let handlers = handler.indexes().iter().map(|at| (function.as_str(), "handler", Some(*at)));
                handlers.chain([(function.as_str(), "title", *title)]).collect()
            }
            EntryPoint::File { .. } | EntryPoint::Jsx { .. } => Vec::new(),
        });
        for (function, name, at) in sinks.chain(points) {
            if at.is_some_and(|at| at > MAX_ARG) {
                return Err(format!("{name} of `{function}` must be at most {MAX_ARG}"));
            }
        }
        if let Some(function) = c.entry_point.iter().find_map(|p| match p {
            EntryPoint::Call { function, handler, .. } if handler.indexes().is_empty() => Some(function),
            _ => None,
        }) {
            return Err(format!("handler of `{function}` lists no argument"));
        }
        if let Some(files) = c.entry_point.iter().find_map(|p| match p {
            EntryPoint::File { files, .. } if files.split('/').count() > MAX_PATTERN => Some(files),
            _ => None,
        }) {
            return Err(format!("files of `{files}` must have at most {MAX_PATTERN} parts"));
        }
        // An actor is one word: the trace format reads it as one (`Trace::parse`).
        let actors = c
            .exchange
            .iter()
            .map(|x| x.actor.as_str())
            .chain(c.sink.iter().filter_map(|s| s.actor.as_deref()))
            .chain(c.entry_point.iter().map(EntryPoint::actor));
        for actor in actors {
            if actor.is_empty() || !actor.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
                return Err(format!("actor `{actor}` must be one word"));
            }
        }
        Ok(c)
    }

    /// The built-in catalog with a project's entries added.
    #[must_use]
    pub fn with(mut self, more: Self) -> Self {
        self.sink.extend(more.sink);
        self.exchange.extend(more.exchange);
        self.mutator.extend(more.mutator);
        self.callback.extend(more.callback);
        self.fluent.extend(more.fluent);
        self.handler.extend(more.handler);
        self.ignore.extend(more.ignore);
        self.entry_point.extend(more.entry_point);
        self
    }

    /// The actor of the jsx entry point that names a DOM element's prop (Rule 6.15). Built-ins are
    /// listed first: a project's own entry for the prop wins.
    #[must_use]
    pub fn jsx_actor(&self, prop: &str) -> Option<&str> {
        self.entry_point.iter().rev().find_map(|p| match p {
            EntryPoint::Jsx { props, actor } if prop_matches(props, prop) => Some(actor.as_str()),
            _ => None,
        })
    }

    #[must_use]
    pub fn sink(&self, module: &str, function: &str) -> Option<&Sink> {
        self.sink.iter().find(|s| module_is(&s.module, module) && matches(&s.function, function))
    }

    /// The first sink, in catalog order, that names any of `calls` (module and function), with the
    /// call it names: what a class implementing several interfaces is a client of (Rule 6.18).
    #[must_use]
    pub fn first_sink<'c>(&self, calls: &'c [(String, String)]) -> Option<(&Sink, &'c str)> {
        self.sink
            .iter()
            .find_map(|s| calls.iter().find(|(m, f)| module_is(&s.module, m) && matches(&s.function, f)).map(|(_, f)| (s, f.as_str())))
    }

    /// The actor that answers `module`'s `function`, if the catalog names one.
    #[must_use]
    pub fn actor(&self, module: &str, function: &str) -> Option<&str> {
        self.exchange_entry(module, function).map(|x| x.actor.as_str())
    }

    /// The exchange entry that names the actor answering `module`'s `function`.
    #[must_use]
    pub fn exchange_entry(&self, module: &str, function: &str) -> Option<&ActorCall> {
        self.exchange.iter().find(|x| module_is(&x.module, module) && matches(&x.function, function))
    }

    /// Whether `module`'s `function` runs the function it is given (Rule 6.11).
    #[must_use]
    pub fn callback(&self, module: &str, function: &str) -> bool {
        self.callback_entry(module, function).is_some()
    }

    /// The callback entry for `module`'s `function`, if any.
    #[must_use]
    pub fn callback_entry(&self, module: &str, function: &str) -> Option<&Callback> {
        self.callback.iter().find(|c| module_is(&c.module, module) && matches(&c.function, function))
    }

    /// Whether a type is a way back to an actor: some method of it is a sink, as
    /// `FastifyReply.send` is (Rule 6.12).
    #[must_use]
    pub fn sink_type(&self, module: &str, ty: &str) -> bool {
        let prefix = format!("{ty}.");
        self.sink.iter().any(|s| module_is(&s.module, module) && s.function.starts_with(&prefix))
    }

    /// Whether `module`'s `function` returns its receiver.
    #[must_use]
    pub fn fluent(&self, module: &str, function: &str) -> bool {
        self.fluent_entry(module, function).is_some()
    }

    /// The fluent entry for `module`'s `function`, if any.
    #[must_use]
    pub fn fluent_entry(&self, module: &str, function: &str) -> Option<&Fluent> {
        self.fluent.iter().find(|f| module_is(&f.module, module) && matches(&f.function, function))
    }

    /// The handler entry for `module`'s `function`, if any.
    #[must_use]
    pub fn handler(&self, module: &str, function: &str) -> Option<&Handler> {
        self.handler.iter().find(|h| module_is(&h.module, module) && matches(&h.function, function))
    }

    /// Whether the catalog dismisses `module`'s `function`: an `[[ignore]]` entry matches it.
    #[must_use]
    pub fn ignored(&self, module: &str, function: &str) -> bool {
        self.ignore_entry(module, function).is_some()
    }

    /// The ignore entry that dismisses `module`'s `function`, if any.
    #[must_use]
    pub fn ignore_entry(&self, module: &str, function: &str) -> Option<&Ignore> {
        self.ignore.iter().find(|i| module_is(&i.module, module) && matches(&i.function, function))
    }

    #[must_use]
    pub fn mutates(&self, method: &str) -> bool {
        self.mutator.iter().any(|m| m.methods.iter().any(|x| x == method))
    }
}

/// One entry a person teaches Flowmap from a call it could not follow (design: Teaching Flowmap).
///
/// The kinds a plain-language effect picks. It is written as one table and read back
/// through `Catalog::parse`, so the app and the file never disagree.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Teach {
    /// Sends one of its arguments out to an actor.
    Sink {
        module: String,
        function: String,
        payload: usize,
        actor: Option<String>,
        target_arg: Option<usize>,
        /// Kept when an entry is edited; the app does not offer it (Rule 6.18).
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(optional))]
        repeat_arg: Option<usize>,
    },
    /// An actor answers it.
    Exchange { module: String, function: String, actor: String },
    /// Runs the function it is given.
    Callback { module: String, function: String },
    /// Returns its receiver.
    Fluent { module: String, function: String },
    /// Has no effect that matters.
    Ignore { module: String, function: String },
    /// Registers a function something else runs later, which starts a use case (Rule 6.15).
    #[serde(rename = "entry_point")]
    EntryPoint { module: String, function: String, handler: usize, title: Option<usize>, actor: String },
}

impl Teach {
    /// The package and function the entry names.
    #[must_use]
    pub fn key(&self) -> (&str, &str) {
        match self {
            Self::Sink { module, function, .. }
            | Self::Exchange { module, function, .. }
            | Self::Callback { module, function }
            | Self::Fluent { module, function }
            | Self::Ignore { module, function }
            | Self::EntryPoint { module, function, .. } => (module, function),
        }
    }

    /// Whether the entry matches a call named `module`'s `function`, as the walk would look it up.
    #[must_use]
    pub fn covers(&self, module: &str, function: &str) -> bool {
        if let Self::EntryPoint { module: m, function: f, handler, title, actor } = self {
            let point = EntryPoint::Call {
                module: m.clone(),
                function: f.clone(),
                handler: HandlerArgs::One(*handler),
                title: *title,
                actor: actor.clone(),
            };
            return point.calls(Some(module), &function.split('.').collect::<Vec<_>>());
        }
        let (m, f) = self.key();
        module_is(m, module) && matches(f, function)
    }

    /// The entry as one catalog table, after a comment naming where it was taught. Every
    /// value is quoted by the TOML writer; the note loses its control characters, so it
    /// stays one comment line.
    ///
    /// # Errors
    ///
    /// When the text cannot be written, which a `String` never refuses.
    pub fn to_toml(&self, note: &str) -> Result<String, std::fmt::Error> {
        use std::fmt::Write as _;
        let q = |v: &str| toml::Value::String(v.to_owned()).to_string();
        let note: String = note.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let (table, (module, function)) = match self {
            Self::Sink { .. } => ("sink", self.key()),
            Self::Exchange { .. } => ("exchange", self.key()),
            Self::Callback { .. } => ("callback", self.key()),
            Self::Fluent { .. } => ("fluent", self.key()),
            Self::Ignore { .. } => ("ignore", self.key()),
            Self::EntryPoint { .. } => ("entry_point", self.key()),
        };
        let mut out = String::new();
        writeln!(out, "# Taught at {note}")?;
        writeln!(out, "[[{table}]]")?;
        if matches!(self, Self::EntryPoint { .. }) {
            writeln!(out, "form = \"call\"")?;
        }
        writeln!(out, "module = {}", q(module))?;
        writeln!(out, "function = {}", q(function))?;
        match self {
            Self::Sink { payload, actor, target_arg, repeat_arg, .. } => {
                writeln!(out, "payload = {payload}")?;
                if let Some(a) = actor {
                    writeln!(out, "actor = {}", q(a))?;
                }
                if let Some(t) = target_arg {
                    writeln!(out, "target_arg = {t}")?;
                }
                if let Some(r) = repeat_arg {
                    writeln!(out, "repeat_arg = {r}")?;
                }
            }
            Self::Exchange { actor, .. } => writeln!(out, "actor = {}", q(actor))?,
            Self::EntryPoint { handler, title, actor, .. } => {
                writeln!(out, "handler = {handler}")?;
                if let Some(t) = title {
                    writeln!(out, "title = {t}")?;
                }
                writeln!(out, "actor = {}", q(actor))?;
            }
            Self::Callback { .. } | Self::Fluent { .. } | Self::Ignore { .. } => {}
        }
        Ok(out)
    }

    /// The one entry `text` holds, as the TOML view in the app gives it.
    ///
    /// # Errors
    ///
    /// When `text` is not catalog TOML, or holds anything but exactly one entry of a kind
    /// a person can teach.
    pub fn parse(text: &str) -> Result<Self, String> {
        let c = Catalog::parse(text)?;
        if !c.mutator.is_empty() || !c.handler.is_empty() {
            return Err("only sink, exchange, callback, fluent, ignore and call entry_point entries are taught here".into());
        }
        if c.entry_point.iter().any(|p| !matches!(p, EntryPoint::Call { .. })) {
            return Err("only a call entry_point is taught from a call".into());
        }
        let mut all: Vec<Self> = Vec::new();
        all.extend(c.sink.into_iter().map(|s| Self::Sink {
            module: s.module,
            function: s.function,
            payload: s.payload,
            actor: s.actor,
            target_arg: s.target_arg,
            repeat_arg: s.repeat_arg,
        }));
        all.extend(c.exchange.into_iter().map(|x| Self::Exchange { module: x.module, function: x.function, actor: x.actor }));
        all.extend(c.callback.into_iter().map(|x| Self::Callback { module: x.module, function: x.function }));
        all.extend(c.fluent.into_iter().map(|x| Self::Fluent { module: x.module, function: x.function }));
        all.extend(c.ignore.into_iter().map(|x| Self::Ignore { module: x.module, function: x.function }));
        for p in c.entry_point {
            if let EntryPoint::Call { module, function, handler, title, actor } = p {
                // The app teaches one argument; a list is written in the catalog file.
                let [handler] = handler.indexes()[..] else {
                    return Err(format!("`{function}` lists more than one handler argument: edit it in the catalog file"));
                };
                all.push(Self::EntryPoint { module, function, handler, title, actor });
            }
        }
        match <[Self; 1]>::try_from(all) {
            Ok([one]) => Ok(one),
            Err(all) => Err(format!("write exactly one entry, not {}", all.len())),
        }
    }
}

/// Whether an import specifier is a catalog module: the package itself or a path inside
/// it (`fastify/types/instance.js` is `fastify`).
#[must_use]
pub fn module_is(entry: &str, module: &str) -> bool {
    module == entry || module.strip_prefix(entry).is_some_and(|rest| rest.starts_with('/'))
}

/// Where a use case starts, for Find use cases to suggest (design: Teaching Flowmap; spec:
/// Rule 6.15).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "form", rename_all = "lowercase", deny_unknown_fields)]
pub enum EntryPoint {
    /// A call that registers a function something else runs later: `cron.schedule(spec, fn)`.
    /// `function` matches the end of the callee's dotted path, calls in a chain skipped, so
    /// `*.mutation` matches `t.procedure.input(s).mutation`; `module = "*"` matches any
    /// receiver, imported or not.
    Call {
        module: String,
        function: String,
        /// The argument that is the function, or a list of them: the first listed that is one
        /// (`scheduleJob(spec, fn)` and `scheduleJob(name, spec, fn)` are `[1, 2]`).
        handler: HandlerArgs,
        /// The argument whose text titles it; else the key it is the value of, if any.
        #[serde(default)]
        title: Option<usize>,
        actor: String,
    },
    /// Files whose path matches `files` (`*` within a name, `**` any folders) and that make
    /// one of `exports`: `app/**/route.ts` exporting `GET`.
    File { files: String, exports: Vec<String>, actor: String },
    /// Event props on DOM elements whose name matches `props` (`on*` is `on` and a capital).
    Jsx { props: String, actor: String },
}

/// The argument an entry point registers: `handler = 1`, or `handler = [1, 2]` for the first
/// listed argument that is a function.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum HandlerArgs {
    One(usize),
    Any(Vec<usize>),
}

impl HandlerArgs {
    /// The arguments it may be, in the order they are tried.
    #[must_use]
    pub fn indexes(&self) -> &[usize] {
        match self {
            Self::One(i) => std::slice::from_ref(i),
            Self::Any(v) => v,
        }
    }
}

impl EntryPoint {
    /// The actor whose request starts what the entry point registers.
    #[must_use]
    pub fn actor(&self) -> &str {
        match self {
            Self::Call { actor, .. } | Self::File { actor, .. } | Self::Jsx { actor, .. } => actor,
        }
    }

    /// Whether a call matches: `module` is what the callee's root was imported from (None
    /// for a root that is not an import), `path` the dotted names after it.
    #[must_use]
    pub fn calls(&self, module: Option<&str>, path: &[&str]) -> bool {
        let Self::Call { module: m, function, .. } = self else {
            return false;
        };
        let module_ok = m == "*" || module.is_some_and(|got| module_is(m, got));
        let p: Vec<&str> = function.split('.').collect();
        module_ok && path.len() >= p.len() && p.iter().rev().zip(path.iter().rev()).all(|(a, b)| *a == "*" || a == b)
    }
}

/// Whether `name` matches a props pattern: `on*` is `on` and a capital letter, then anything.
#[must_use]
pub fn prop_matches(pattern: &str, name: &str) -> bool {
    pattern
        .strip_suffix('*')
        .map_or(pattern == name, |head| name.strip_prefix(head).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase())))
}

/// What a files pattern matched in `rel`: the folders the last `**` stood for, joined by `/`
/// (`""` for none); None when it does not match.
#[must_use]
pub fn glob(pattern: &str, rel: &str) -> Option<String> {
    // `*` within one name, matched in one pass: on a miss, the last `*` takes one more byte.
    // A literal starts on a character's first byte, so a match never splits a character.
    fn name(p: &str, n: &str) -> bool {
        let (p, n) = (p.as_bytes(), n.as_bytes());
        let (mut pi, mut ni) = (0, 0);
        let mut star: Option<(usize, usize)> = None;
        while ni < n.len() {
            match p.get(pi) {
                Some(b'*') => {
                    star = Some((pi, ni));
                    pi += 1;
                }
                Some(c) if n.get(ni) == Some(c) => {
                    pi += 1;
                    ni += 1;
                }
                _ => {
                    let Some((sp, sn)) = star else { return false };
                    star = Some((sp, sn + 1));
                    pi = sp + 1;
                    ni = sn + 1;
                }
            }
        }
        p.get(pi..).is_some_and(|rest| rest.iter().all(|c| *c == b'*'))
    }
    let p: Vec<&str> = pattern.split('/').collect();
    let r: Vec<&str> = rel.split('/').collect();
    // ok[pi][ri]: whether p[pi..] matches r[ri..], filled from the end.
    let mut ok = vec![vec![false; r.len() + 1]; p.len() + 1];
    if let Some(row) = ok.last_mut()
        && let Some(end) = row.last_mut()
    {
        *end = true;
    }
    for pi in (0..p.len()).rev() {
        let next = ok.get(pi + 1).cloned().unwrap_or_default();
        let Some(row) = ok.get_mut(pi) else { continue };
        for ri in (0..=r.len()).rev() {
            let hit = match (p.get(pi), r.get(ri)) {
                // Stands for no folders, or for this one and more.
                (Some(&"**"), _) => next.get(ri).copied().unwrap_or(false) || row.get(ri + 1).copied().unwrap_or(false),
                (Some(pp), Some(rr)) => name(pp, rr) && next.get(ri + 1).copied().unwrap_or(false),
                _ => false,
            };
            if let Some(cell) = row.get_mut(ri) {
                *cell = hit;
            }
        }
    }
    let at = |pi: usize, ri: usize| ok.get(pi).and_then(|row| row.get(ri)).copied().unwrap_or(false);
    if !at(0, 0) {
        return None;
    }
    // Walk the match, each `**` taking the most folders it can, as a search from the longest
    // would; what the last one stood for is the answer (`""` until one has).
    let (mut pi, mut ri, mut last) = (0, 0, String::new());
    while let Some(pp) = p.get(pi) {
        if *pp == "**" {
            let k = (ri..=r.len()).rev().find(|k| at(pi + 1, *k))?;
            last = r.get(ri..k).unwrap_or_default().join("/");
            ri = k;
        } else {
            ri += 1;
        }
        pi += 1;
    }
    Some(last)
}

/// Whether a catalog function matches a called one: the same dotted names, where `*`
/// matches any one name (`PrismaClient.*.*` matches `PrismaClient.booking.findFirst`).
fn matches(pattern: &str, function: &str) -> bool {
    let (p, f): (Vec<&str>, Vec<&str>) = (pattern.split('.').collect(), function.split('.').collect());
    p.len() == f.len() && p.iter().zip(&f).all(|(a, b)| *a == "*" || a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taught_entry_point_is_a_call_form_table_that_reads_back() {
        let job = Teach::EntryPoint {
            module: "@acme/jobs".into(),
            function: "registerJob".into(),
            handler: 1,
            title: Some(0),
            actor: "Queue".into(),
        };
        let text = job.to_toml("jobs.ts:10").unwrap();
        assert!(text.contains("[[entry_point]]\nform = \"call\"\n"), "{text}");
        assert_eq!(Teach::parse(&text).unwrap(), job);
        assert!(job.covers("@acme/jobs", "registerJob") && !job.covers("@acme/jobs", "register"));
        // The file and DOM forms are not taught from a call.
        Teach::parse("[[entry_point]]\nform = \"jsx\"\nprops = \"on*\"\nactor = \"User\"\n").unwrap_err();
        // Its actor is one word, as an exchange's is.
        Catalog::parse("[[entry_point]]\nform = \"jsx\"\nprops = \"on*\"\nactor = \"Two words\"\n").unwrap_err();
    }

    #[test]
    fn entry_points_read_and_match() {
        let c = Catalog::parse(
            "[[entry_point]]\nform = \"call\"\nmodule = \"*\"\nfunction = \"*.mutation\"\nhandler = 0\nactor = \"Client\"\n\n\
             [[entry_point]]\nform = \"file\"\nfiles = \"**/app/**/route.*\"\nexports = [\"GET\"]\nactor = \"Client\"\n",
        )
        .unwrap();
        let call = &c.entry_point[0];
        assert!(call.calls(None, &["t", "procedure", "input", "mutation"]));
        assert!(!call.calls(None, &["mutation"]));
        let cron = EntryPoint::Call {
            module: "node-cron".into(),
            function: "schedule".into(),
            handler: HandlerArgs::One(1),
            title: Some(0),
            actor: "S".into(),
        };
        assert!(cron.calls(Some("node-cron"), &["schedule"]));
        assert!(!cron.calls(None, &["schedule"]));
        assert!(!cron.calls(Some("cron"), &["schedule"]));
        Catalog::parse("[[entry_point]]\nform = \"call\"\nmodule = \"m\"\nfunction = \"f\"\nhandler = 0\nactor = \"A\"\nextra = 1\n")
            .unwrap_err();
        Catalog::parse("[[entry_point]]\nform = \"cron\"\nactor = \"A\"\n").unwrap_err();
    }

    #[test]
    fn an_entry_points_handler_is_one_argument_or_a_list_of_them() {
        let point = |handler: &str| {
            Catalog::parse(&format!(
                "[[entry_point]]\nform = \"call\"\nmodule = \"m\"\nfunction = \"f\"\nhandler = {handler}\nactor = \"A\"\n"
            ))
        };
        let indexes = |c: &Catalog| match &c.entry_point[..] {
            [EntryPoint::Call { handler, .. }] => handler.indexes().to_vec(),
            other => panic!("{other:?}"),
        };
        assert_eq!(indexes(&point("1").unwrap()), [1]);
        assert_eq!(indexes(&point("[1, 2]").unwrap()), [1, 2]);
        assert!(point("[]").unwrap_err().contains("handler"));
        assert!(point(&format!("[0, {}]", MAX_ARG + 1)).unwrap_err().contains("handler"));
        // The app teaches one argument: a list of one reads back as it, a longer one does not.
        let text = |handler: &str| {
            format!("[[entry_point]]\nform = \"call\"\nmodule = \"m\"\nfunction = \"f\"\nhandler = {handler}\nactor = \"A\"\n")
        };
        assert!(matches!(Teach::parse(&text("[2]")).unwrap(), Teach::EntryPoint { handler: 2, .. }));
        Teach::parse(&text("[1, 2]")).unwrap_err();
    }

    #[test]
    fn files_patterns_match_and_say_what_the_last_double_star_stood_for() {
        assert_eq!(glob("**/app/**/route.*", "app/users/[id]/route.ts").as_deref(), Some("users/[id]"));
        assert_eq!(glob("**/app/**/route.*", "src/app/route.js").as_deref(), Some(""));
        assert_eq!(glob("**/app/**/route.*", "app/users/page.tsx"), None);
        assert_eq!(glob("pages/api/*.ts", "pages/api/users.ts").as_deref(), Some(""));
        assert!(prop_matches("on*", "onClick") && !prop_matches("on*", "one") && !prop_matches("on*", "on"));
    }

    #[test]
    fn a_files_pattern_with_many_stars_matches_quickly() {
        assert_eq!(glob(&("*".repeat(24) + "z"), &("a".repeat(30) + ".ts")), None);
        assert_eq!(glob(&("*".repeat(24) + "s"), &("a".repeat(30) + ".ts")).as_deref(), Some(""));
        let pattern = "**/".repeat(20) + "x";
        assert_eq!(glob(&pattern, &("a/".repeat(20) + "y")), None);
        assert!(glob(&pattern, &("a/".repeat(20) + "x")).is_some());
        assert_eq!(glob("**/b/**/x", "a/b/c/b/d/x").as_deref(), Some("d"));
    }

    #[test]
    fn a_module_matches_its_own_paths_only() {
        assert!(module_is("fastify", "fastify"));
        assert!(module_is("fastify", "fastify/types/instance.js"));
        assert!(!module_is("fastify", "fastify-type-provider-zod"));
        assert!(!module_is("fastify", "fast"));
    }

    #[test]
    fn an_argument_index_past_the_limit_is_refused() {
        let sink = |fields: &str| Catalog::parse(&format!("[[sink]]\nmodule = \"m\"\nfunction = \"f\"\n{fields}"));
        sink(&format!("payload = {MAX_ARG}\ntarget_arg = {MAX_ARG}\n")).unwrap();
        assert!(sink(&format!("payload = {}\n", MAX_ARG + 1)).unwrap_err().contains("payload"));
        assert!(sink(&format!("payload = 0\ntarget_arg = {}\n", MAX_ARG + 1)).unwrap_err().contains("target_arg"));
        sink("payload = 4294967295\n").unwrap_err();
        sink(&format!("payload = 0\nrepeat_arg = {MAX_ARG}\n")).unwrap();
        assert!(sink(&format!("payload = 0\nrepeat_arg = {}\n", MAX_ARG + 1)).unwrap_err().contains("repeat_arg"));
    }

    #[test]
    fn an_entry_point_argument_index_past_the_limit_is_refused() {
        let point = |fields: &str| {
            Catalog::parse(&format!("[[entry_point]]\nform = \"call\"\nmodule = \"m\"\nfunction = \"f\"\nactor = \"Queue\"\n{fields}"))
        };
        point(&format!("handler = {MAX_ARG}\ntitle = {MAX_ARG}\n")).unwrap();
        assert!(point(&format!("handler = {}\n", MAX_ARG + 1)).unwrap_err().contains("handler"));
        assert!(point(&format!("handler = 0\ntitle = {}\n", MAX_ARG + 1)).unwrap_err().contains("title"));
    }

    #[test]
    fn a_files_pattern_past_the_limit_is_refused() {
        let point = |files: &str| {
            Catalog::parse(&format!("[[entry_point]]\nform = \"file\"\nfiles = \"{files}\"\nexports = [\"GET\"]\nactor = \"Client\"\n"))
        };
        point(&("a/".repeat(MAX_PATTERN - 1) + "x")).unwrap();
        assert!(point(&("a/".repeat(MAX_PATTERN) + "x")).unwrap_err().contains("parts"));
    }

    #[test]
    fn a_newer_version_is_refused() {
        Catalog::parse("version = 1\n").unwrap();
        assert!(Catalog::parse("version = 2\n").unwrap_err().contains("newer"));
    }

    #[test]
    fn a_star_matches_one_name() {
        assert!(matches("PrismaClient.*.*", "PrismaClient.booking.findFirst"));
        assert!(!matches("PrismaClient.*.*", "PrismaClient.$transaction"));
        assert!(matches("fetch", "fetch"));
    }

    #[test]
    fn a_taught_entry_is_one_table_that_reads_back() {
        let sink = Teach::Sink {
            module: "openai".into(),
            function: "OpenAI.responses.create".into(),
            payload: 0,
            actor: Some("OpenAI".into()),
            target_arg: None,
            repeat_arg: None,
        };
        let text = sink.to_toml("stage.ts:18").unwrap();
        assert_eq!(
            text,
            "# Taught at stage.ts:18\n[[sink]]\nmodule = \"openai\"\nfunction = \"OpenAI.responses.create\"\npayload = 0\nactor = \"OpenAI\"\n"
        );
        assert_eq!(Teach::parse(&text).unwrap(), sink);
        // A queue sink names where its job goes (Rule 6.14): the TOML view keeps it.
        let dispatch = Teach::Sink {
            module: "*".into(),
            function: "dispatch".into(),
            payload: 1,
            actor: Some("Queue".into()),
            target_arg: Some(0),
            repeat_arg: None,
        };
        assert_eq!(Teach::parse(&dispatch.to_toml("a.ts:1").unwrap()).unwrap(), dispatch);
        // A schedule's options argument is kept when an entry is edited (Rule 6.18).
        let schedule = Teach::Sink {
            module: "@acme/queue".into(),
            function: "QueueClient.add".into(),
            payload: 1,
            actor: Some("Queue".into()),
            target_arg: None,
            repeat_arg: Some(2),
        };
        assert_eq!(Teach::parse(&schedule.to_toml("a.ts:1").unwrap()).unwrap(), schedule);
        let ignore = Teach::Ignore { module: "clsx".into(), function: "default".into() };
        assert_eq!(Teach::parse(&ignore.to_toml("a.ts:1").unwrap()).unwrap(), ignore);
    }

    #[test]
    fn names_are_quoted_and_a_note_stays_one_comment_line() {
        let x = Teach::Exchange { module: "a\"b".into(), function: "f".into(), actor: "Api".into() };
        let text = x.to_toml("evil.ts:1\n[[sink]]").unwrap();
        assert_eq!(text.lines().filter(|l| l.starts_with("[[")).count(), 1, "{text}");
        assert_eq!(Teach::parse(&text).unwrap(), x);
    }

    #[test]
    fn the_toml_view_takes_exactly_one_entry_it_can_teach() {
        Teach::parse("").unwrap_err();
        Teach::parse("[[fluent]]\nmodule = \"m\"\nfunction = \"A.b\"\n[[fluent]]\nmodule = \"m\"\nfunction = \"A.c\"\n").unwrap_err();
        Teach::parse("[[mutator]]\nmethods = [\"draw\"]\n").unwrap_err();
        Teach::parse("[[exchange]]\nmodule = \"m\"\nfunction = \"f\"\nactor = \"two words\"\n").unwrap_err();
        Teach::parse("[[sink]]\nmodule=\"m\"\nfunction=\"f\"\npayload=0\nactor=\"two words\"\n").unwrap_err();
        let c = Teach::parse("[[callback]]\nmodule = \"m\"\nfunction = \"A.run\"\n").unwrap();
        assert_eq!(c, Teach::Callback { module: "m".into(), function: "A.run".into() });
    }

    #[test]
    fn an_entry_covers_the_calls_its_key_matches() {
        let wide = Teach::Exchange { module: "openai".into(), function: "OpenAI.*.*".into(), actor: "OpenAI".into() };
        assert!(wide.covers("openai", "OpenAI.responses.create"));
        assert!(wide.covers("openai/resources", "OpenAI.chat.create"));
        assert!(!wide.covers("openai", "OpenAI.files"));
        assert!(!wide.covers("openai-edge", "OpenAI.responses.create"));
    }

    #[test]
    fn builtin_and_project_entries() {
        let c = Catalog::builtin();
        assert_eq!(c.sink("browser-fs-access", "fileSave").map(|s| s.payload), Some(0));
        assert!(c.mutates("push") && !c.mutates("map"));
        assert_eq!(c.actor("globalThis", "fetch"), Some("Server"));
        Catalog::parse("[[exchange]]\nmodule = \"x\"\nfunction = \"y\"\nactor = \"a b\"\n").unwrap_err();
        Catalog::parse("[[sink]]\nmodule=\"m\"\nfunction=\"f\"\npayload=0\nactor=\"two words\"\n").unwrap_err();
        let more =
            Catalog::parse("[[sink]]\nmodule = \"./save\"\nfunction = \"download\"\npayload = 1\n\n[[mutator]]\nmethods = [\"draw\"]\n")
                .unwrap();
        let c = c.with(more);
        assert_eq!(c.sink("./save", "download").map(|s| s.payload), Some(1));
        assert!(c.mutates("draw"));
        Catalog::parse("[[sink]]\nmodule = \"x\"\nfunction = \"y\"\npayload = 0\nrun = \"rm -rf\"\n").unwrap_err();
        // A project's jsx entry point beats the built-in `on*` for its prop.
        assert_eq!(c.jsx_actor("onDoubleClick"), Some("User"));
        let c = c.with(Catalog::parse("[[entry_point]]\nform = \"jsx\"\nprops = \"onDoubleClick\"\nactor = \"Operator\"\n").unwrap());
        assert_eq!((c.jsx_actor("onDoubleClick"), c.jsx_actor("onClick"), c.jsx_actor("value")), (Some("Operator"), Some("User"), None));
    }
}
