//! Upkeep (design: Teaching Flowmap): use cases that no longer find their code, re-pointed
//! where the check says they may have gone, at a function the person picks, or at the key
//! site that survives edits above a line site. The webview names a candidate by the id Rust gave
//! its repair (`repair_id`), or a box id: never a path.

use flowmap_core::Entry;
use flowmap_core::check::{Candidate, Health};
use flowmap_core::view::{BoxKind, Tree};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where a use case is re-pointed.
#[derive(Clone, Debug, Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Repoint {
    /// The check's candidate whose repair is `id` (`repair_id`): found by where it points, so a
    /// newer check that reorders or replaces the candidates cannot swap it for another.
    Candidate { id: String },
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
        // The id names its use case: another's candidate is not found in `h`.
        Repoint::Candidate { id } => {
            let c = offered(h, id).ok_or(NOT_OFFERED)?;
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

/// The id a repair is tried by: the use case and the entry and site it would be pointed at, so a
/// check that reorders the candidates never shows one place and re-points to another.
pub(crate) fn repair_id(case: &str, entry: &str, site: Option<&str>) -> String {
    format!("repair:{case}:{entry}@{}", site.unwrap_or_default())
}

/// Said when a repair names a place the check no longer offers.
pub(crate) const NOT_OFFERED: &str = "that place is no longer offered; check again";

/// The candidate of `h` whose repair is `id`.
fn offered<'h>(h: &'h Health, id: &str) -> Option<&'h Candidate> {
    h.candidates.iter().find(|c| repair_id(&h.id, &c.entry, c.site.as_deref()) == id)
}

/// The use case of the repair tried as `id`, when the check `found` offers it.
fn find_repair(found: &[Health], id: &str) -> Option<String> {
    found.iter().find(|h| offered(h, id).is_some()).map(|h| h.id.clone())
}

/// Whether the repair tried as `id` is no longer one the check `found` offers: then it goes.
pub(crate) fn stale_repair(id: &str, found: &[Health]) -> bool {
    id.starts_with("repair:") && find_repair(found, id).is_none()
}

/// What the last upkeep check found, and for which project. Each check takes a number when it
/// begins; only the newest one begun, of the project open when it ends, is kept, so a repair
/// never names a candidate from a check that another one, or another project, replaced.
#[derive(Debug, Default)]
pub(crate) struct Checks {
    begun: u64,
    root: Option<String>,
    found: Vec<Health>,
}

impl Checks {
    /// A check begins: its number.
    pub(crate) const fn begin(&mut self) -> u64 {
        self.begun += 1;
        self.begun
    }

    /// Another project opened, or its settings changed: what was found is forgotten, and a check
    /// under way is not kept.
    pub(crate) fn clear(&mut self) {
        self.begun += 1;
        self.root = None;
        self.found.clear();
    }

    /// Keeps what check `seq` of project `of` found, when it is the newest begun and `of` is the
    /// project open now (`now`).
    pub(crate) fn finish(&mut self, seq: u64, of: &str, now: Option<&str>, found: Vec<Health>) -> bool {
        if seq != self.begun || now != Some(of) {
            return false;
        }
        self.root = Some(of.to_owned());
        self.found = found;
        true
    }

    /// The check's word on `case` in the project open now (`root`).
    pub(crate) fn of(&self, root: Option<&str>, case: &str) -> Option<&Health> {
        self.holds(root).then(|| self.found.iter().find(|h| h.id == case)).flatten()
    }

    /// The use case of the repair tried as `id` (`repair_id`), when the check of the project open
    /// now (`root`) offers it.
    pub(crate) fn repair(&self, root: Option<&str>, id: &str) -> Option<String> {
        self.holds(root).then(|| find_repair(&self.found, id)).flatten()
    }

    pub(crate) fn of_mut(&mut self, root: Option<&str>, case: &str) -> Option<&mut Health> {
        if !self.holds(root) {
            return None;
        }
        self.found.iter_mut().find(|h| h.id == case)
    }

    /// Whether what was found is of project `root`.
    fn holds(&self, root: Option<&str>) -> bool {
        root.is_some() && self.root.as_deref() == root
    }
}

/// A repair stands on what was checked: refused once the use case's entry or site is no longer
/// the one the check read, since its candidates were found for that one.
pub(crate) fn still(h: &Health, entry: &str, site: Option<&str>) -> Result<(), String> {
    if h.entry == entry && h.site.as_deref() == site {
        Ok(())
    } else {
        Err("the use case changed since it was checked; check again".into())
    }
}

/// A re-point writes what check of project `seen` found into project `root` open now: refused when another project opened
/// since the check was read (a use case of the same id there is not the one checked), or when the use case's entry or
/// site there is no longer the one checked.
pub(crate) fn same_check(seen: &str, root: &str, h: &Health, entry: &str, site: Option<&str>) -> Result<(), String> {
    if seen != root {
        return Err("another project opened since the check; check again".into());
    }
    still(h, entry, site)
}

/// The use cases to check, by folder: its path, or why it is no folder of the project's, with the
/// source the use cases name it by.
pub(crate) type Folders = BTreeMap<Result<PathBuf, String>, (String, Vec<(String, Entry)>)>;

/// Checks each folder's use cases with `check`. A folder that is no folder of the project's, or
/// does not read, gives each of its use cases that as its problem, and the others are still checked.
pub(crate) fn check_folders(folders: Folders, check: impl Fn(&Path, &[(String, Entry)]) -> Result<Vec<Health>, String>) -> Vec<Health> {
    let mut all = Vec::new();
    for (src, (source, cases)) in folders {
        let found = match src {
            Ok(path) => check(&path, &cases).map_err(|e| format!("{source}: {e}")),
            Err(why) => Err(why),
        };
        match found {
            Ok(found) => all.extend(found),
            Err(why) => all.extend(cases.iter().map(|(id, e)| broken(id, e, why.clone()))),
        }
    }
    all
}

/// Use case `id`, as `e` says it, unhealthy for `why`.
fn broken(id: &str, e: &Entry, why: String) -> Health {
    Health { id: id.to_owned(), entry: e.entry.clone(), site: e.site.clone(), problem: Some(why), candidates: Vec::new(), key_site: None }
}

/// The settings key that says the person turned down a use case's key site, once and for all.
pub(crate) fn declined(root: &str, id: &str) -> String {
    format!("key-site-declined\u{1f}{root}\u{1f}{id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(id: &str, entry: &str, site: Option<&str>) -> (String, Entry) {
        (id.into(), Entry { entry: entry.into(), actor: "Queue".into(), event: None, site: site.map(str::to_owned), language: None })
    }

    /// A folder that is gone, or does not read, marks its own use cases and leaves the others checked.
    #[test]
    fn a_broken_folder_marks_its_use_cases_and_the_others_are_still_checked() {
        let mut folders: Folders = BTreeMap::new();
        folders.insert(Err("gone: not found".into()), ("gone".into(), vec![case("a", "a.ts#main", Some("a.ts:digest"))]));
        folders.insert(Ok(PathBuf::from("/p/bad")), ("bad".into(), vec![case("b", "b.ts#main", None)]));
        folders.insert(Ok(PathBuf::from("/p/good")), ("good".into(), vec![case("c", "c.ts#main", None)]));
        let found = check_folders(folders, |src, cases| {
            if src.ends_with("bad") {
                return Err("does not read".into());
            }
            Ok(cases.iter().map(|(id, e)| broken(id, e, "fine".into())).map(|h| Health { problem: None, ..h }).collect())
        });
        let got: Vec<(&str, &str, Option<&str>, Option<&str>)> =
            found.iter().map(|h| (h.id.as_str(), h.entry.as_str(), h.site.as_deref(), h.problem.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("b", "b.ts#main", None, Some("bad: does not read")),
                ("c", "c.ts#main", None, None),
                ("a", "a.ts#main", Some("a.ts:digest"), Some("gone: not found")),
            ]
        );
        assert!(found.iter().all(|h| h.candidates.is_empty() && h.key_site.is_none()));
    }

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
    fn a_candidate_is_named_by_its_repair_id_whatever_its_place() {
        let id = |entry: &str, site: Option<&str>| Repoint::Candidate { id: repair_id("moved", entry, site) };
        let b = ("now/b.ts#main".to_owned(), Some("now/b.ts:digest".to_owned()));
        assert_eq!(target(&health(), "old.ts#handle", &id("now/b.ts#main", Some("now/b.ts:digest")), None).unwrap(), b);
        // A newer check that lists them in another order points at the same place.
        let mut reordered = health();
        reordered.candidates.reverse();
        assert_eq!(target(&reordered, "old.ts#handle", &id("now/b.ts#main", Some("now/b.ts:digest")), None).unwrap(), b);
        // A place the check no longer offers, or another use case's, is refused.
        let gone = target(&health(), "old.ts#handle", &id("gone.ts#x", None), None).unwrap_err();
        assert_eq!(gone, NOT_OFFERED);
        let other = Repoint::Candidate { id: repair_id("other", "now/a.ts#handle", None) };
        target(&health(), "old.ts#handle", &other, None).unwrap_err();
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
    fn only_the_newest_check_of_the_project_open_now_is_kept() {
        let mut c = Checks::default();
        let older = c.begin();
        let newer = c.begin();
        assert!(c.finish(newer, "/p", Some("/p"), vec![health()]));
        // The older check ends late: what the newer one found stays.
        let mut stale = health();
        stale.candidates.clear();
        assert!(!c.finish(older, "/p", Some("/p"), vec![stale]));
        assert_eq!(c.of(Some("/p"), "moved").unwrap().candidates.len(), 2);
        // Another project is open: its use cases are not this check's.
        assert!(c.of(Some("/q"), "moved").is_none());
        let late = c.begin();
        assert!(!c.finish(late, "/p", Some("/q"), vec![health()]));
        // Opening a project forgets the check, and one under way then is not kept.
        let under_way = c.begin();
        c.clear();
        assert!(c.of(Some("/p"), "moved").is_none());
        assert!(!c.finish(under_way, "/p", Some("/p"), vec![health()]));
    }

    #[test]
    fn a_repair_is_refused_when_the_use_case_changed_since_the_check() {
        let h = health();
        still(&h, "old.ts#handle", None).unwrap();
        still(&h, "now/a.ts#handle", None).unwrap_err();
        still(&h, "old.ts#handle", Some("old.ts:digest")).unwrap_err();
    }

    #[test]
    fn a_repoint_is_refused_in_another_project_or_once_the_use_case_changed() {
        let h = health();
        same_check("/p", "/p", &h, "old.ts#handle", None).unwrap();
        // Another project opened after the check was read: its use case of the same id is not this one.
        same_check("/p", "/q", &h, "old.ts#handle", None).unwrap_err();
        same_check("/p", "/p", &h, "now/a.ts#handle", None).unwrap_err();
    }

    #[test]
    fn a_repair_try_is_named_by_its_target_not_its_place() {
        let h = health();
        let first = repair_id("moved", "now/b.ts#main", Some("now/b.ts:digest"));
        assert_eq!(first, "repair:moved:now/b.ts#main@now/b.ts:digest");
        assert_ne!(repair_id("moved", "now/a.ts#handle", None), first);
        assert_eq!(repair_id("moved", "now/a.ts#handle", None), "repair:moved:now/a.ts#handle@");
        // A recheck that reorders the candidates keeps the try; one that no longer offers it drops it.
        let mut reordered = h.clone();
        reordered.candidates.reverse();
        assert!(!stale_repair(&first, &[reordered]));
        let mut gone = h;
        gone.candidates.truncate(1);
        assert!(stale_repair(&first, &[gone.clone()]));
        // A try that is no repair is not this check's to drop.
        assert!(!stale_repair("suggestion:1", &[gone]));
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

    #[test]
    fn a_repair_is_found_by_where_it_points_whatever_its_place() {
        let mut c = Checks::default();
        let seq = c.begin();
        let mut reordered = health();
        reordered.candidates.reverse();
        assert!(c.finish(seq, "/p", Some("/p"), vec![reordered]));
        let id = repair_id("moved", "now/a.ts#handle", None);
        assert_eq!(c.repair(Some("/p"), &id), Some("moved".to_owned()));
        assert_eq!(c.repair(Some("/p"), &repair_id("moved", "now/b.ts#main", Some("now/b.ts:digest"))), Some("moved".to_owned()));
        assert_eq!(c.repair(Some("/p"), &repair_id("moved", "gone.ts#x", None)), None);
        assert_eq!(c.repair(Some("/q"), &id), None);
    }
}
