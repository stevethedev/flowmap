//! The boundary and built-in catalogs (spec: Rule 5, Rule 6): what calls that leave the workspace mean.
//!
//! The built-in table ships in `catalog.toml`; a project adds its own in `.flowmap/catalog.toml`. Both are
//! data: nothing in them is run.

use serde::Deserialize;

const BUILTIN: &str = include_str!("catalog.toml");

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
        for x in &c.exchange {
            if x.actor.is_empty() || !x.actor.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
                return Err(format!("actor `{}` must be one word", x.actor));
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
        self.exchange.iter().find(|x| module_is(&x.module, module) && matches(&x.function, function)).map(|x| x.actor.as_str())
    }

    /// Whether `module`'s `function` runs the function it is given (Rule 6.11).
    #[must_use]
    pub fn callback(&self, module: &str, function: &str) -> bool {
        self.callback.iter().any(|c| module_is(&c.module, module) && matches(&c.function, function))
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
        self.fluent.iter().any(|f| module_is(&f.module, module) && matches(&f.function, function))
    }

    /// The handler entry for `module`'s `function`, if any.
    #[must_use]
    pub fn handler(&self, module: &str, function: &str) -> Option<&Handler> {
        self.handler.iter().find(|h| module_is(&h.module, module) && matches(&h.function, function))
    }

    /// Whether the catalog dismisses `module`'s `function`: an `[[ignore]]` entry matches it.
    #[must_use]
    pub fn ignored(&self, module: &str, function: &str) -> bool {
        self.ignore.iter().any(|i| module_is(&i.module, module) && matches(&i.function, function))
    }

    #[must_use]
    pub fn mutates(&self, method: &str) -> bool {
        self.mutator.iter().any(|m| m.methods.iter().any(|x| x == method))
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
    fn builtin_and_project_entries() {
        let c = Catalog::builtin();
        assert_eq!(c.sink("browser-fs-access", "fileSave").map(|s| s.payload), Some(0));
        assert!(c.mutates("push") && !c.mutates("map"));
        assert_eq!(c.actor("globalThis", "fetch"), Some("Server"));
        Catalog::parse("[[exchange]]\nmodule = \"x\"\nfunction = \"y\"\nactor = \"a b\"\n").unwrap_err();
        let more =
            Catalog::parse("[[sink]]\nmodule = \"./save\"\nfunction = \"download\"\npayload = 1\n\n[[mutator]]\nmethods = [\"draw\"]\n")
                .unwrap();
        let c = c.with(more);
        assert_eq!(c.sink("./save", "download").map(|s| s.payload), Some(1));
        assert!(c.mutates("draw"));
        Catalog::parse("[[sink]]\nmodule = \"x\"\nfunction = \"y\"\npayload = 0\nrun = \"rm -rf\"\n").unwrap_err();
    }
}
