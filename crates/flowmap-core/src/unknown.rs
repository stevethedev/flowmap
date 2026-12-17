//! Calls that leave the workspace and that no catalog entry covers (design: Teaching Flowmap).
//!
//! They are not gaps: most are pure helpers, and the walk already treats them as Rule 1.6
//! says (the asker makes the result). They are listed so a person can teach Flowmap what
//! the ones that matter do, with the keys a catalog entry could take, narrowest first.

use crate::flow::Model;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// How a catalog entry names a call: the package and the dotted function.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Key {
    pub module: String,
    pub function: String,
}

/// One call no catalog entry covers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnknownCall {
    /// `rel:line` of the call.
    pub site: String,
    /// The box that makes the call.
    pub box_id: String,
    /// The keys an entry could take, narrowest first; the first is the call's exact name.
    pub keys: Vec<Key>,
}

/// The calls of one exact key across use cases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnknownGroup {
    pub key: Key,
    /// Where it is called, sorted.
    pub sites: Vec<String>,
    /// How many of the given use cases make it.
    pub use_cases: usize,
    /// Each candidate key, narrowest first, with how many call sites an entry with it would match.
    pub keys: Vec<(Key, usize)>,
}

/// The keys an entry for `module`'s `function` could take, narrowest first.
///
/// The exact name, then its names after the first made `*` one at a time from the end:
/// `OpenAI.responses.create`, `OpenAI.responses.*`, `OpenAI.*.*`.
#[must_use]
pub fn widen(module: &str, function: &str) -> Vec<Key> {
    let names: Vec<&str> = function.split('.').collect();
    (1..=names.len())
        .rev()
        .map(|kept| {
            let parts: Vec<&str> = names.iter().enumerate().map(|(i, n)| if i < kept { *n } else { "*" }).collect();
            Key { module: module.to_owned(), function: parts.join(".") }
        })
        .collect()
}

/// The package an import specifier is from: `fastify/types/instance.js` is `fastify`,
/// `@scope/name/sub` is `@scope/name`.
#[must_use]
pub fn package_root(module: &str) -> &str {
    let take = if module.starts_with('@') { 2 } else { 1 };
    module.match_indices('/').nth(take - 1).map_or(module, |(i, _)| module.get(..i).unwrap_or(module))
}

/// The unknown calls of several use cases, one group per exact key, most use cases first.
#[must_use]
pub fn group(models: &[&Model]) -> Vec<UnknownGroup> {
    let mut by_key: BTreeMap<Key, (BTreeSet<String>, usize, Vec<Key>)> = BTreeMap::new();
    // Every call site under each key it would match.
    let mut matched: BTreeMap<Key, BTreeSet<String>> = BTreeMap::new();
    for m in models {
        let mut seen = BTreeSet::new();
        for u in m.unknown_calls() {
            let Some(exact) = u.keys.first() else {
                continue;
            };
            let g = by_key.entry(exact.clone()).or_insert_with(|| (BTreeSet::new(), 0, u.keys.clone()));
            g.0.insert(u.site.clone());
            if seen.insert(exact.clone()) {
                g.1 += 1;
            }
            for k in &u.keys {
                matched.entry(k.clone()).or_default().insert(u.site.clone());
            }
        }
    }
    let mut out: Vec<UnknownGroup> = by_key
        .into_iter()
        .map(|(key, (sites, use_cases, keys))| UnknownGroup {
            key,
            sites: sites.into_iter().collect(),
            use_cases,
            keys: keys.into_iter().map(|k| (k.clone(), matched.get(&k).map_or(0, BTreeSet::len))).collect(),
        })
        .collect();
    out.sort_by(|a, b| b.use_cases.cmp(&a.use_cases).then_with(|| b.sites.len().cmp(&a.sites.len())).then_with(|| a.key.cmp(&b.key)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fns(keys: &[Key]) -> Vec<&str> {
        keys.iter().map(|k| k.function.as_str()).collect()
    }

    #[test]
    fn keys_widen_from_the_end_and_keep_the_first_name() {
        assert_eq!(fns(&widen("openai", "OpenAI.responses.create")), ["OpenAI.responses.create", "OpenAI.responses.*", "OpenAI.*.*"]);
        assert_eq!(fns(&widen("lodash-es", "kebabCase")), ["kebabCase"]);
    }

    #[test]
    fn a_package_is_its_root() {
        assert_eq!(package_root("fastify/types/instance.js"), "fastify");
        assert_eq!(package_root("@scope/name/sub"), "@scope/name");
        assert_eq!(package_root("@scope/name"), "@scope/name");
        assert_eq!(package_root("openai"), "openai");
    }
}
