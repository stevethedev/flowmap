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
            // Handed with a key before it: the key names it, and survives edits above it.
            "worker.ts:7 | 1 | worker.ts#main | worker.ts:digest",
        ],
        "{rows:#?}"
    );

    // Each start runs as a use case of its own, and runs only its function.
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone() };
            let trace = analyze_model(&dir.join("src"), &started, &opts).unwrap().trace_at(Level::Function).to_string();
            assert!(trace.contains("actor:Queue") && trace.contains("store.ts#save"), "{s:?}\n{trace}");
            assert!(!trace.contains("worker.ts#shutdown") || s.entry == "worker.ts#shutdown", "{s:?}\n{trace}");
        }
    }
}
