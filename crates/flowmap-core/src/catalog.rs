//! The boundary and built-in catalogs (spec: Rule 5, Rule 6): what calls that leave the
//! workspace mean. The built-in table ships in `catalog.toml`; a project adds its own in
//! `.flowmap/catalog.toml`. Both are data: nothing in them is run.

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
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Mutators {
    pub methods: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(default)]
    pub sink: Vec<Sink>,
    #[serde(default)]
    pub mutator: Vec<Mutators>,
}

impl Catalog {
    /// The catalog that ships with the analyzer.
    pub fn builtin() -> Catalog {
        Catalog::parse(BUILTIN).expect("the built-in catalog parses")
    }

    pub fn parse(text: &str) -> Result<Catalog, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The built-in catalog with a project's entries added.
    pub fn with(mut self, more: Catalog) -> Catalog {
        self.sink.extend(more.sink);
        self.mutator.extend(more.mutator);
        self
    }

    pub fn sink(&self, module: &str, function: &str) -> Option<usize> {
        self.sink
            .iter()
            .find(|s| s.module == module && s.function == function)
            .map(|s| s.payload)
    }

    pub fn mutates(&self, method: &str) -> bool {
        self.mutator
            .iter()
            .any(|m| m.methods.iter().any(|x| x == method))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_and_project_entries() {
        let c = Catalog::builtin();
        assert_eq!(c.sink("browser-fs-access", "fileSave"), Some(0));
        assert!(c.mutates("push") && !c.mutates("map"));
        let more = Catalog::parse(
            "[[sink]]\nmodule = \"./save\"\nfunction = \"download\"\npayload = 1\n\n[[mutator]]\nmethods = [\"draw\"]\n",
        )
        .unwrap();
        let c = c.with(more);
        assert_eq!(c.sink("./save", "download"), Some(1));
        assert!(c.mutates("draw"));
        assert!(
            Catalog::parse(
                "[[sink]]\nmodule = \"x\"\nfunction = \"y\"\npayload = 0\nrun = \"rm -rf\"\n"
            )
            .is_err()
        );
    }
}
