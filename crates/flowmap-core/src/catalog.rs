//! The boundary and built-in catalogs (spec: Rule 5, Rule 6): what calls that leave the workspace mean.
//!
//! The built-in table ships in `catalog.toml`; a project adds its own in `.flowmap/catalog.toml`. Both are
//! data: nothing in them is run.

use serde::Deserialize;

const BUILTIN: &str = include_str!("catalog.toml");

/// The highest argument index an entry may name: no call has more, and an index read from
/// the project's file must not size anything it likes.
pub const MAX_ARG: usize = 64;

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
        for s in &c.sink {
            for (name, at) in [("payload", Some(s.payload)), ("target_arg", s.target_arg)] {
                if at.is_some_and(|at| at > MAX_ARG) {
                    return Err(format!("{name} of `{}` must be at most {MAX_ARG}", s.function));
                }
            }
        }
        // An actor is one word: the trace format reads it as one (`Trace::parse`).
        let actors = c.exchange.iter().map(|x| x.actor.as_str()).chain(c.sink.iter().filter_map(|s| s.actor.as_deref()));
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
        self
    }

    #[must_use]
    pub fn sink(&self, module: &str, function: &str) -> Option<&Sink> {
        self.sink.iter().find(|s| module_is(&s.module, module) && matches(&s.function, function))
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
    Sink { module: String, function: String, payload: usize, actor: Option<String>, target_arg: Option<usize> },
    /// An actor answers it.
    Exchange { module: String, function: String, actor: String },
    /// Runs the function it is given.
    Callback { module: String, function: String },
    /// Returns its receiver.
    Fluent { module: String, function: String },
    /// Has no effect that matters.
    Ignore { module: String, function: String },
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
            | Self::Ignore { module, function } => (module, function),
        }
    }

    /// Whether the entry matches a call named `module`'s `function`, as the walk would look it up.
    #[must_use]
    pub fn covers(&self, module: &str, function: &str) -> bool {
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
        };
        let mut out = String::new();
        writeln!(out, "# Taught at {note}")?;
        writeln!(out, "[[{table}]]")?;
        writeln!(out, "module = {}", q(module))?;
        writeln!(out, "function = {}", q(function))?;
        match self {
            Self::Sink { payload, actor, target_arg, .. } => {
                writeln!(out, "payload = {payload}")?;
                if let Some(a) = actor {
                    writeln!(out, "actor = {}", q(a))?;
                }
                if let Some(t) = target_arg {
                    writeln!(out, "target_arg = {t}")?;
                }
            }
            Self::Exchange { actor, .. } => writeln!(out, "actor = {}", q(actor))?,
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
            return Err("only sink, exchange, callback, fluent and ignore entries are taught here".into());
        }
        let mut all: Vec<Self> = Vec::new();
        all.extend(c.sink.into_iter().map(|s| Self::Sink {
            module: s.module,
            function: s.function,
            payload: s.payload,
            actor: s.actor,
            target_arg: s.target_arg,
        }));
        all.extend(c.exchange.into_iter().map(|x| Self::Exchange { module: x.module, function: x.function, actor: x.actor }));
        all.extend(c.callback.into_iter().map(|x| Self::Callback { module: x.module, function: x.function }));
        all.extend(c.fluent.into_iter().map(|x| Self::Fluent { module: x.module, function: x.function }));
        all.extend(c.ignore.into_iter().map(|x| Self::Ignore { module: x.module, function: x.function }));
        match <[Self; 1]>::try_from(all) {
            Ok([one]) => Ok(one),
            Err(all) => Err(format!("write exactly one entry, not {}", all.len())),
        }
    }
}

/// Whether an import specifier is a catalog module: the package itself or a path inside
/// it (`fastify/types/instance.js` is `fastify`).
fn module_is(entry: &str, module: &str) -> bool {
    module == entry || module.strip_prefix(entry).is_some_and(|rest| rest.starts_with('/'))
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
        };
        let text = sink.to_toml("stage.ts:18").unwrap();
        assert_eq!(
            text,
            "# Taught at stage.ts:18\n[[sink]]\nmodule = \"openai\"\nfunction = \"OpenAI.responses.create\"\npayload = 0\nactor = \"OpenAI\"\n"
        );
        assert_eq!(Teach::parse(&text).unwrap(), sink);
        // A queue sink names where its job goes (Rule 6.14): the TOML view keeps it.
        let dispatch =
            Teach::Sink { module: "*".into(), function: "dispatch".into(), payload: 1, actor: Some("Queue".into()), target_arg: Some(0) };
        assert_eq!(Teach::parse(&dispatch.to_toml("a.ts:1").unwrap()).unwrap(), dispatch);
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
    }
}
