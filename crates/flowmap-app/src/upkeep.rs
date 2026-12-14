//! Upkeep (design: Teaching Flowmap): use cases that no longer find their code, re-pointed
//! where the check says they may have gone, at a function the person picks, or at the key
//! site that survives edits above a line site. The webview names a candidate by its place in
//! the check, or a box id: never a path.

use flowmap_core::check::Health;
use flowmap_core::view::{BoxKind, Tree};
use serde::Deserialize;

/// Where a use case is re-pointed.
#[derive(Clone, Debug, Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Repoint {
    /// The check's `nth` candidate.
    Candidate { nth: usize },
    /// A function's box in the use case on screen, found through search.
    Box { id: String },
    /// The key site the check offered for its line site.
    Key,
}

/// The entry and site `to` stands for, for the use case whose entry is `entry` now. `shown` is
/// the tree on screen when it is of the same folder as the use case, since box ids are relative
/// to their folder.
pub(crate) fn target(h: &Health, entry: &str, to: &Repoint, shown: Option<&Tree>) -> Result<(String, Option<String>), String> {
    match to {
        Repoint::Candidate { nth } => {
            let c = h.candidates.get(*nth).ok_or("that place is no longer offered; check again")?;
            Ok((c.entry.clone(), c.site.clone()))
        }
        Repoint::Box { id } => {
            let tree = shown.ok_or("pick a function in a use case of the same folder")?;
            match tree.nodes.get(id) {
                Some(n) if n.kind == BoxKind::Function => Ok((id.clone(), None)),
                Some(_) => Err("a use case starts at a function".into()),
                None => Err("no such box".into()),
            }
        }
        Repoint::Key => {
            let site = h.key_site.clone().ok_or("no key site is offered for this use case")?;
            Ok((entry.to_owned(), Some(site)))
        }
    }
}

/// The settings key that says the person turned down a use case's key site, once and for all.
pub(crate) fn declined(root: &str, id: &str) -> String {
    format!("key-site-declined\u{1f}{root}\u{1f}{id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowmap_core::check::Candidate;

    fn health() -> Health {
        Health {
            id: "moved".into(),
            entry: "old.ts#handle".into(),
            site: None,
            problem: Some("old.ts is not in the folder".into()),
            candidates: vec![
                Candidate { entry: "now/a.ts#handle".into(), site: None, why: "handle is in now/a.ts".into() },
                Candidate { entry: "now/b.ts#main".into(), site: Some("now/b.ts:digest".into()), why: String::new() },
            ],
            key_site: None,
        }
    }

    fn tree() -> Tree {
        Tree::from_trace(
            &flowmap_core::trace::Trace::parse("actor Host : entry a.ts#main\nexchange actor:Host -> a.ts#main : ∅ -> ∅\n").unwrap(),
            "src",
        )
    }

    #[test]
    fn a_candidate_is_named_by_its_place_in_the_check() {
        assert_eq!(
            target(&health(), "old.ts#handle", &Repoint::Candidate { nth: 1 }, None).unwrap(),
            ("now/b.ts#main".into(), Some("now/b.ts:digest".into()))
        );
        target(&health(), "old.ts#handle", &Repoint::Candidate { nth: 2 }, None).unwrap_err();
    }

    #[test]
    fn a_box_must_be_a_function_on_screen_in_the_same_folder() {
        let t = tree();
        assert_eq!(
            target(&health(), "old.ts#handle", &Repoint::Box { id: "a.ts#main".into() }, Some(&t)).unwrap(),
            ("a.ts#main".into(), None)
        );
        target(&health(), "old.ts#handle", &Repoint::Box { id: "a.ts".into() }, Some(&t)).unwrap_err();
        target(&health(), "old.ts#handle", &Repoint::Box { id: "a.ts#main".into() }, None).unwrap_err();
    }

    #[test]
    fn the_key_site_keeps_the_entry_and_takes_the_key() {
        let mut h = health();
        target(&h, "jobs.ts#main", &Repoint::Key, None).unwrap_err();
        h.key_site = Some("jobs.ts:digest".into());
        h.problem = None;
        h.candidates.clear();
        assert_eq!(target(&h, "jobs.ts#main", &Repoint::Key, None).unwrap(), ("jobs.ts#main".into(), Some("jobs.ts:digest".into())));
    }
}
