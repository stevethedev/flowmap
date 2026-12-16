//! Starting a use case from a function an unknown call is handed (design: Teaching Flowmap).

use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

#[test]
fn a_function_handed_to_an_unknown_call_says_how_a_use_case_would_start_from_it() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/start/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(move |s| format!("{} | {} | {} | {}", u.site, s.arg, s.entry, s.site.as_deref().unwrap_or("-"))))
        .collect();
    assert_eq!(
        rows,
        [
            // Nothing names it but its line.
            "worker.ts:10 | 0 | worker.ts#main | worker.ts:10",
            // A function of its own is its own entry.
            "worker.ts:13 | 1 | worker.ts#shutdown | -",
            // Two calls on one line: each key names its own function.
            "worker.ts:14 | 1 | worker.ts#main | worker.ts:opened",
            "worker.ts:14 | 1 | worker.ts#main | worker.ts:closed",
            // Made elsewhere and handed by name: the box that made it, at its own line.
            "worker.ts:16 | 1 | worker.ts#makeHandler | worker.ts:36",
            // A key that names two functions names neither: each starts at its line.
            "worker.ts:17 | 1 | worker.ts#main | worker.ts:19",
            "worker.ts:17 | 2 | worker.ts#main | worker.ts:20",
            // Two on one line, with no key to tell them apart: only the first is offered.
            "worker.ts:22 | 1 | worker.ts#main | worker.ts:22",
            // A key an earlier call's function has: its line, since the key finds that one.
            "worker.ts:23 | 1 | worker.ts#main | worker.ts:23",
            // Two calls on one line, neither keyed: only the first call's function is offered.
            "worker.ts:24 | 0 | worker.ts#main | worker.ts:24",
            // A key a function made elsewhere has (`cb` at line 16): its line, since the key finds that one.
            "worker.ts:25 | 1 | worker.ts#main | worker.ts:25",
            // A key the first of two functions has (line 17): its line too.
            "worker.ts:26 | 1 | worker.ts#main | worker.ts:26",
            // A keyed function has its line too, and so does a function a known call is
            // handed (line 28): the later calls' functions on those lines are not offered.
            "worker.ts:27 | 1 | worker.ts#main | worker.ts:ping",
            // Handed with a key before it: the key names it, and survives edits above it.
            "worker.ts:7 | 1 | worker.ts#main | worker.ts:digest",
        ],
        "{rows:#?}"
    );

    // Each start runs as a use case of its own, and runs only its function: the ones that
    // erase never save, and the rest never erase.
    // By the call's line, the call and the argument, as the person points at them.
    let erases = [
        ("worker.ts:14", "queue.once", 1),
        ("worker.ts:17", "queue.retry", 2),
        ("worker.ts:23", "queue.process", 1),
        ("worker.ts:25", "queue.consume", 1),
    ];
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone() };
            let trace = analyze_model(&dir.join("src"), &started, &opts).unwrap().trace_at(Level::Function).to_string();
            let (want, not) = if erases.contains(&(u.site.as_str(), u.callee.as_str(), s.arg)) {
                ("store.ts#erase", "store.ts#save")
            } else {
                ("store.ts#save", "store.ts#erase")
            };
            assert!(trace.contains("actor:Queue") && trace.contains(want) && !trace.contains(not), "{s:?}\n{trace}");
            assert!(!trace.contains("worker.ts#shutdown") || s.entry == "worker.ts#shutdown", "{s:?}\n{trace}");
        }
    }
}

/// A call an entry point names, handed a function where it says the handler is not: the walk
/// lists it as unknown, and a line site finds only the handler argument's functions (Rule 6.15),
/// so no start is offered by a line that would find nothing.
#[test]
fn a_start_is_offered_only_where_its_site_finds_it() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-entry-point-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as cron from \"node-cron\";\n",
        "import { save } from \"./store\";\n",
        "export function main(at: string): void {\n",
        "  cron.schedule(async (a: string) => save(a), at);\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    assert!(model.unknown_calls().iter().any(|u| u.callee == "cron.schedule"), "{:#?}", model.unknown_calls());
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Scheduler".into(), event: None, site: s.site.clone() };
            assert!(analyze_model(&dir, &started, &opts).is_ok(), "{s:?} is offered, but its site finds nothing");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}
