//! Use cases that no longer find their code, found by a lookup and repaired only from names
//! in the code (design: Teaching Flowmap, Upkeep).

use flowmap_core::catalog::Catalog;
use flowmap_core::check::{Health, check};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::{Path, PathBuf};

fn entry(entry: &str, site: Option<&str>) -> Entry {
    Entry { entry: entry.into(), actor: "Queue".into(), event: None, site: site.map(str::to_owned), language: None }
}

fn brief(h: &Health) -> String {
    let cands: Vec<String> = h.candidates.iter().map(|c| format!("{} {}", c.entry, c.site.as_deref().unwrap_or("-"))).collect();
    format!("{} | {} | {} | {}", h.id, h.problem.as_deref().unwrap_or("ok"), cands.join(", "), h.key_site.as_deref().unwrap_or("-"))
}

#[test]
fn broken_use_cases_are_found_and_offered_repairs_from_names_in_the_code() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/upkeep/project/src");
    let cases = vec![
        ("by-key".to_owned(), entry("jobs/digest.ts#main", Some("jobs/digest.ts:digest"))),
        ("by-line".to_owned(), entry("jobs/digest.ts#main", Some("jobs/digest.ts:4"))),
        ("unkeyed".to_owned(), entry("jobs/digest.ts#main", Some("jobs/digest.ts:7"))),
        ("moved".to_owned(), entry("old/place.ts#handle", None)),
        ("renamed".to_owned(), entry("moved/stage.ts#Stage.handle", None)),
        ("key-moved".to_owned(), entry("jobs/digest.ts#main", Some("jobs/digest.ts:rebuild"))),
        ("line-gone".to_owned(), entry("jobs/digest.ts#main", Some("jobs/digest.ts:40"))),
        ("opener".to_owned(), entry("components/Pair.tsx#Opener", Some("components/Pair.tsx:open"))),
        ("closer".to_owned(), entry("components/Pair.tsx#Closer", Some("components/Pair.tsx:open"))),
    ];
    let health = check(&src, &cases, &flowmap_core::builtin_catalog()).unwrap();
    let rows: Vec<String> = health.iter().map(brief).collect();
    assert_eq!(
        rows,
        [
            "by-key | ok |  | -",
            // A line site whose function a keyed call is handed: offered the key, which survives edits above it.
            "by-line | ok |  | jobs/digest.ts:digest",
            "unkeyed | ok |  | -",
            "moved | old/place.ts is not in the folder | now/place.ts#handle - | -",
            "renamed | moved/stage.ts has no function Stage.handle | moved/stage.ts#Stage.run - | -",
            "key-moved | nothing in jobs/digest.ts is handed by rebuild | other/rebuild.ts#start other/rebuild.ts:rebuild | -",
            "line-gone | no function is made at jobs/digest.ts:40 | jobs/digest.ts#main jobs/digest.ts:7, jobs/digest.ts#main jobs/digest.ts:digest | -",
            // A DOM event's handler is named in its own component: Closer's `open` is a prop.
            "opener | ok |  | -",
            "closer | nothing in components/Pair.tsx is handed by open |  | -",
        ],
        "{rows:#?}"
    );
    // Every repair runs.
    let opts = Options::new(Tier::One, Level::Function);
    for h in &health {
        for c in &h.candidates {
            analyze_model(&src, &entry(&c.entry, c.site.as_deref()), &opts).unwrap_or_else(|e| panic!("{}: {c:?}: {e}", h.id));
        }
    }
}

/// A key names one function only when its call is handed one: `queue.retry("audit", a, b)`
/// runs both, so neither line is offered the key, nor is the key a repair candidate. Of two
/// calls with one key (`queue.process("digest", …)` at lines 7 and 23), the walk finds the
/// first by the key (Rule 6.16), so the second keeps its line; so do lines 25 and 26, whose keys
/// an earlier call has (`cb` at line 16, line 17's two functions).
#[test]
fn a_key_shared_by_several_functions_is_not_offered() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project/src");
    let cases = vec![
        ("single".to_owned(), entry("worker.ts#main", Some("worker.ts:7"))),
        ("shared".to_owned(), entry("worker.ts#main", Some("worker.ts:20"))),
        ("lost".to_owned(), entry("worker.ts#main", Some("worker.ts:99"))),
        ("second".to_owned(), entry("worker.ts#main", Some("worker.ts:23"))),
    ];
    let health = check(&src, &cases, &flowmap_core::builtin_catalog()).unwrap();
    assert_eq!(health[0].key_site.as_deref(), Some("worker.ts:digest"), "{:?}", health[0]);
    assert_eq!(health[1].key_site, None, "{:?}", health[1]);
    let sites: Vec<&str> = health[2].candidates.iter().filter_map(|c| c.site.as_deref()).collect();
    assert!(sites.contains(&"worker.ts:19") && sites.contains(&"worker.ts:20"), "{sites:?}");
    assert!(!sites.iter().any(|s| s.ends_with(":audit") || s.ends_with(":pair") || s.ends_with(":mail")), "{sites:?}");
    assert!(sites.contains(&"worker.ts:25") && sites.contains(&"worker.ts:26"), "{sites:?}");
    assert!(sites.contains(&"worker.ts:digest") && sites.contains(&"worker.ts:23"), "{sites:?}");
    assert_eq!(health[3].key_site, None, "{:?}", health[3]);
}

/// A DOM event named by a prop the component was handed finds no function: whoever renders
/// it makes the function, so the walk has nothing to run.
#[test]
fn a_dom_event_named_by_a_prop_is_broken() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points/src");
    let click = |site: &str| Entry {
        entry: "components/Row.tsx#Row".into(),
        actor: "User".into(),
        event: Some("Click".into()),
        site: Some(format!("components/Row.tsx:{site}")),
        language: None,
    };
    let cases =
        vec![("prop".to_owned(), click("onActivate")), ("prop-member".to_owned(), click("open")), ("made".to_owned(), click("remove"))];
    let rows: Vec<String> = check(&src, &cases, &flowmap_core::builtin_catalog()).unwrap().iter().map(brief).collect();
    assert_eq!(
        rows,
        [
            "prop | nothing in components/Row.tsx is handed by onActivate |  | -",
            // A site with an event is offered a prop of that name and event in another component.
            "prop-member | nothing in components/Row.tsx is handed by open | components/Pair.tsx#Opener components/Pair.tsx:open | -",
            "made | ok |  | -",
        ],
        "{rows:#?}"
    );
}

/// Every fixture's own entry checks healthy: the lookup does not cry wolf.
#[test]
fn every_fixture_entry_is_healthy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut seen = 0;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() && p.file_name().is_some_and(|n| n != "src" && n != "_stubs") {
                stack.push(p);
            }
        }
        for name in ["entry.json", "use-case.json"] {
            let file = dir.join(name);
            if !file.is_file() || !dir.join("src").is_dir() {
                continue;
            }
            let e = Entry::load(&file).unwrap();
            // A Rust fixture is a crate, read from its folder; the others from `src/`.
            let src: &Path = &if dir.join("Cargo.toml").is_file() { dir.clone() } else { dir.join("src") };
            let catalog = std::fs::read_to_string(dir.join("catalog.toml"))
                .map_or_else(|_| flowmap_core::builtin_catalog(), |t| flowmap_core::builtin_catalog().with(Catalog::parse(&t).unwrap()));
            let h = check(src, &[("case".to_owned(), e.clone())], &catalog).unwrap();
            assert_eq!(h[0].problem, None, "{} {e:?}", dir.display());
            seen += 1;
        }
    }
    assert!(seen > 30, "{seen}");
}

/// Every use case Find use cases suggests checks healthy too: routes, stage events, DOM events.
#[test]
fn every_suggestion_is_healthy() {
    for name in ["project", "entry-points"] {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest").join(name);
        let catalog = std::fs::read_to_string(dir.join("catalog.toml"))
            .map_or_else(|_| flowmap_core::builtin_catalog(), |t| flowmap_core::builtin_catalog().with(Catalog::parse(&t).unwrap()));
        let found = flowmap_core::suggest::suggest_with(&dir.join("src"), &catalog).unwrap();
        let cases: Vec<(String, Entry)> = found.iter().map(|s| (s.id.clone(), s.entry.clone())).collect();
        assert!(!cases.is_empty(), "{name}");
        for h in check(&dir.join("src"), &cases, &catalog).unwrap() {
            assert_eq!(h.problem, None, "{name} {}", h.id);
        }
        // And the walk agrees: each runs.
        let opts = Options { catalog: catalog.clone(), ..Options::new(Tier::One, Level::Function) };
        for (id, e) in &cases {
            analyze_model(&dir.join("src"), e, &opts).unwrap_or_else(|err| panic!("{name} {id}: {err}"));
        }
    }
}
