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
            // A key a call with no function had first (line 42, a factory; line 44, a template
            // making a function): the key names the later call's, which is what runs.
            "worker.ts:43 | 1 | worker.ts#more | worker.ts:digest2",
            "worker.ts:45 | 1 | worker.ts#more | worker.ts:digest3",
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
        ("worker.ts:43", "queue.process", 1),
        ("worker.ts:45", "queue.process", 1),
    ];
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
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
/// lists it as unknown and it registers nothing (Rule 6.15), so its line finds that function,
/// and no start is offered by a line that would find nothing.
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
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let schedule = model.unknown_calls().iter().find(|u| u.callee == "cron.schedule");
    // Handed no function at its handler, it registers nothing: argument 0 starts by its line.
    let starts: Vec<_> = schedule.iter().flat_map(|u| &u.starts).map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(0, "worker.ts#main", Some("worker.ts:4"))], "{:#?}", model.unknown_calls());
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Scheduler".into(), event: None, site: s.site.clone(), language: None };
            let trace = analyze_model(&dir, &started, &opts).map(|m| m.trace_at(Level::Function).to_string());
            assert!(trace.as_ref().is_ok_and(|t| t.contains("store.ts#save")), "{s:?} is offered, but its site finds nothing: {trace:?}");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}

/// A function made in a DOM event's handler runs only while that handler does, and an entry
/// holds one site: the handler's own or the inner function's, not both. So no start is offered
/// for it, and every start offered still analyzes (Rule 6.16).
#[test]
fn a_function_made_in_a_dom_event_handler_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-dom-event-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "export function App() {\n",
        "  return <button onClick={() => queue.process(\"digest\", (job: string) => save(job))}>Go</button>;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process");
    assert!(process.is_some_and(|u| u.starts.is_empty()), "{:#?}", model.unknown_calls());
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
            assert!(analyze_model(&dir, &started, &opts).is_ok(), "{s:?} is offered, but its site finds nothing");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}

/// An object argument with one function, the route's handler, is that function at that
/// argument, and the call's key (`url`) names it (Rule 6.16).
#[test]
fn a_function_in_an_object_argument_starts_by_the_call_key() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-object-arg-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as router from \"routerish\";\n",
        "import { save } from \"./store\";\n",
        "export function main(): void {\n",
        "  router.route({ url: \"/jobs\", handler: (job: string) => save(job) });\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let route = model.unknown_calls().iter().find(|u| u.callee == "router.route").unwrap();
    let starts: Vec<_> = route.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(0, "worker.ts#main", Some("worker.ts:/jobs"))], "{route:#?}");
    let started =
        Entry { entry: "worker.ts#main".into(), actor: "Client".into(), event: None, site: Some("worker.ts:/jobs".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A spread argument may hand a function, so a call whose function comes through one still
/// reads its key, and a saved key site finds that function (Rule 6.16).
#[test]
fn a_function_in_a_spread_argument_runs_by_the_call_key() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-spread-arg-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as queue from \"queueish\";\n",
        "import { save } from \"./store\";\n",
        "export function main(): void {\n",
        "  queue.process(\"digest\", ...[(job: string) => save(job)]);\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let opts = Options::new(Tier::One, Level::Function);
    // Diagnostics offers it, at the spread's argument: the start that runs it.
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#main".to_owned(), Some("worker.ts:digest".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#main".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:digest".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// An object argument with two functions names neither: which one runs is not known, so
/// neither is offered (Rule 6.16).
#[test]
fn an_object_argument_with_two_functions_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-object-two-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as router from \"routerish\";\n",
        "import { save } from \"./store\";\n",
        "export function main(): void {\n",
        "  router.route({\n",
        "    url: \"/jobs\",\n",
        "    before: (job: string) => save(job),\n",
        "    handler: (job: string) => save(job),\n",
        "  });\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let model = analyze_model(&dir, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let route = model.unknown_calls().iter().find(|u| u.callee == "router.route").unwrap();
    assert!(route.starts.is_empty(), "{route:#?}");
    drop(std::fs::remove_dir_all(dir));
}

/// A function made while the component renders, handed in a click handler, is found by its
/// line from the component's entry: it is offered, and it analyzes (Rule 6.16).
#[test]
fn a_function_made_before_a_dom_event_handler_runs_offers_a_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-made-in-render-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "export function App() {\n",
        "  const cb = (job: string) => save(job);\n",
        "  return <button onClick={() => queue.process(\"digest\", cb)}>Go</button>;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process").unwrap();
    let starts: Vec<_> = process.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(1, "app.tsx#App", Some("app.tsx:4"))], "{process:#?}");
    let started = Entry { entry: "app.tsx#App".into(), actor: "Queue".into(), event: None, site: Some("app.tsx:4".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("actor:Queue") && trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A function made in a route handler a site entry runs exists only while that handler runs,
/// and a walk from the entry alone never runs it (Fastify's `get` only types it): no start is
/// offered for it, and every start offered analyzes (Rule 6.16).
#[test]
fn a_function_made_in_a_site_handler_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-site-handler-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let routes = concat!(
        "import type { FastifyInstance } from \"fastify\";\n",
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "export function routes(app: FastifyInstance): void {\n",
        "  app.get(\"/x\", async (request, reply) => {\n",
        "    queue.process(\"digest\", (job: string) => save(job));\n",
        "  });\n",
        "}\n",
    );
    std::fs::write(dir.join("routes.ts"), routes).unwrap();
    let entry =
        Entry { entry: "routes.ts#routes".into(), actor: "Client".into(), event: None, site: Some("routes.ts:5".into()), language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process");
    assert!(process.is_some_and(|u| u.starts.is_empty()), "{:#?}", model.unknown_calls());
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
            assert!(analyze_model(&dir, &started, &opts).is_ok(), "{s:?} is offered, but its site finds nothing");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}

/// An entry for a DOM event names its handler by site; a call elsewhere with a key of the
/// same text is not a site handler of that entry, so its function does not run (Rule 6.10).
#[test]
fn an_event_entry_runs_no_function_a_key_of_its_site_names() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-event-key-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store =
        "export function persist(a: string): string {\n  return a;\n}\nexport function shutdown(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let app = concat!(
        "import * as sig from \"signals\";\n",
        "import { persist, shutdown } from \"./store\";\n",
        "export function App() {\n",
        "  const save = (e: string) => persist(e);\n",
        "  sig.onSignal(\"save\", shutdown);\n",
        "  return <button onClick={save}>Go</button>;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry {
        entry: "app.tsx#App".into(),
        actor: "User".into(),
        event: Some("Click".into()),
        site: Some("app.tsx:save".into()),
        language: None,
    };
    let opts = Options::new(Tier::One, Level::Function);
    let trace = analyze_model(&dir, &entry, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#persist") && !trace.contains("store.ts#shutdown"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A factory called with a key and an object makes its function outside any call with that key,
/// so the key does not name it: walked alone, the factory has no such call around it. It starts
/// at its own line (Rule 6.16).
#[test]
fn a_factory_given_a_key_and_an_object_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-factory-key-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "export function main(): void {\n",
        "  const cb = makeHandler(\"digest\", {});\n",
        "  queue.process(\"digest\", cb);\n",
        "}\n",
        "export function makeHandler(key: string, opts: object): (job: string) => string {\n",
        "  return (job: string) => save(key + job);\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process").unwrap();
    let starts: Vec<_> = process.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(1, "worker.ts#makeHandler", Some("worker.ts:8"))], "{process:#?}");
    let started = Entry {
        entry: "worker.ts#makeHandler".into(),
        actor: "Queue".into(),
        event: None,
        site: Some("worker.ts:8".into()),
        language: None,
    };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A factory given a key makes a function in its own body; a later call with the same key is
/// handed another. The key site names the function made inside that call, not the factory's
/// (Rule 6.16).
#[test]
fn a_key_site_names_the_function_made_inside_its_call_not_a_factorys() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-factory-other-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  makeHandler(\"digest\", {});\n",
        "  queue.process(\"digest\", (job: string) => erase(job));\n",
        "}\n",
        "export function makeHandler(key: string, opts: object): (job: string) => string {\n",
        "  return (job: string) => save(key + job);\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process").unwrap();
    let starts: Vec<_> = process.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(1, "worker.ts#main", Some("worker.ts:digest"))], "{process:#?}");
    let started =
        Entry { entry: "worker.ts#main".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:digest".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#erase"), "{trace}");
    assert!(!trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// One call reached twice, handed nothing the first time and a function the second: the
/// function is still offered, once per argument (Rule 6.16).
#[test]
fn a_call_reached_again_offers_the_function_a_later_visit_hands() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-visits-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register();\n",
        "  register(save);\n",
        "}\n",
        "export function register(cb?: (a: string) => string): void {\n",
        "  queue.process(\"digest\", cb);\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process").unwrap();
    let starts: Vec<_> = process.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
    assert_eq!(starts, [(1, "store.ts#save", None)], "{process:#?}");
    let started = Entry { entry: "store.ts#save".into(), actor: "Queue".into(), event: None, site: None, language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("actor:Queue"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// Two calls to one callee on a line are one row, shown as the first: a function the second
/// is handed gets no start there, since the person would see it on the first call's argument.
#[test]
fn two_calls_to_one_callee_on_a_line_offer_only_the_shown_calls_functions() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-one-line-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function erase(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase } from \"./store\";\n",
        "export function main(): void {\n",
        "  queue.process(\"a\", 0); queue.process(\"b\", (job: string) => erase(job));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let model = analyze_model(&dir, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process").unwrap();
    assert_eq!(process.args, ["\"a\"", "0"], "{process:#?}");
    assert!(process.starts.is_empty(), "{process:#?}");
    drop(std::fs::remove_dir_all(dir));
}

/// A branch pruned because a caller passed a constant (`register(false)`) is not pruned when
/// the box is walked as an entry, so a key there may find another branch's function. The
/// function starts at its line, which finds it either way (Rule 6.16).
#[test]
fn a_function_in_a_branch_a_caller_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-decided-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(false);\n",
        "}\n",
        "export function register(flag: boolean): void {\n",
        "  if (flag) {\n",
        "    queue.process(\"digest\", (a: string) => erase(a));\n",
        "  } else {\n",
        "    queue.process(\"digest\", (b: string) => save(b));\n",
        "  }\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:10".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:10".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A constant `switch` a caller decided (`register("b")`) decides the box too: walked as an
/// entry, every case runs, so a key there may find another case's function. The function
/// starts at its line, which finds it either way (Rule 6.16).
#[test]
fn a_function_in_a_switch_case_a_caller_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-decided-switch-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(\"b\");\n",
        "}\n",
        "export function register(kind: string): void {\n",
        "  switch (kind) {\n",
        "    case \"a\":\n",
        "      queue.process(\"digest\", (a: string) => erase(a));\n",
        "      break;\n",
        "    case \"b\":\n",
        "      queue.process(\"digest\", (b: string) => save(b));\n",
        "      break;\n",
        "  }\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:12".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:12".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A line a caller's constant decided, which a pruned branch's function shares, finds that
/// function first when the box runs as an entry: it is offered to neither (Rule 6.16).
#[test]
fn a_line_a_caller_decided_with_a_pruned_function_offers_no_start() {
    for (name, body) in [
        ("if", "  if (flag) queue.process(\"digest\", (a: string) => erase(a)); else queue.process(\"digest\", (b: string) => save(b));\n"),
        ("ternary", "  queue.process(\"digest\", flag ? (a: string) => erase(a) : (b: string) => save(b));\n"),
    ] {
        let dir = std::env::temp_dir().join(format!("flowmap-start-decided-line-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let store =
            "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
        std::fs::write(dir.join("store.ts"), store).unwrap();
        let worker = [
            "import * as queue from \"bullish\";\n",
            "import { erase, save } from \"./store\";\n",
            "export function main(): void {\n",
            "  register(false);\n",
            "}\n",
            "export function register(flag: boolean): void {\n",
            body,
            "}\n",
        ]
        .concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let model = analyze_model(&dir, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
        let starts: Vec<_> = model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| s.site.clone())).collect();
        assert_eq!(starts, Vec::<Option<String>>::new(), "{name}: {:#?}", model.unknown_calls());
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A line a caller's constant decided, where the pruned branch calls a function written on the same
/// line, finds the function that one makes first when the box runs as an entry: `before` runs then,
/// and `(a) => …` is made before `(b) => …`, so neither is offered (Rule 6.16).
#[test]
fn a_line_a_caller_decided_with_a_pruned_call_to_a_function_on_it_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-decided-call-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(false);\n",
        "}\n",
        "function before(): void { queue.later((a: string) => erase(a)); } ",
        "export function register(flag: boolean): void { if (flag) before(); queue.later((b: string) => save(b)); }\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| s.site.clone())).collect();
    assert_eq!(starts, Vec::<Option<String>>::new(), "{:#?}", model.unknown_calls());
    // The line would have started the wrong function.
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:6".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A line a caller's constant decided, where the pruned branch makes no function, still finds
/// the line's own function first when the box runs as an entry: it starts there (Rule 6.16).
#[test]
fn a_line_a_caller_decided_with_a_pruned_branch_making_no_function_starts_there() {
    for (name, body) in [
        ("if", "  if (flag) erase(\"skip\"); queue.process(\"digest\", (b: string) => save(b));\n"),
        ("switch", "  switch (flag) { case true: erase(\"skip\"); } queue.process(\"digest\", (b: string) => save(b));\n"),
        ("ternary", "  const x = flag ? erase(\"skip\") : x0; queue.process(\"digest\", (b: string) => save(b));\n"),
    ] {
        let dir = std::env::temp_dir().join(format!("flowmap-start-decided-plain-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let store =
            "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
        std::fs::write(dir.join("store.ts"), store).unwrap();
        let worker = [
            "import * as queue from \"bullish\";\n",
            "import { erase, save } from \"./store\";\n",
            "export function main(): void {\n",
            "  register(false);\n",
            "}\n",
            "export function register(flag: boolean, x0?: string): void {\n",
            body,
            "}\n",
        ]
        .concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = Options::new(Tier::One, Level::Function);
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let starts: Vec<_> =
            model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
        assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:7".to_owned()))], "{name}: {:#?}", model.unknown_calls());
        let started = Entry {
            entry: "worker.ts#register".into(),
            actor: "Queue".into(),
            event: None,
            site: Some("worker.ts:7".into()),
            language: None,
        };
        let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
        assert!(trace.contains("store.ts#save"), "{name}: {trace}");
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A pruned branch counts only where its functions start: one that ends on a later line, beside
/// the line's own function, leaves that function first there, so it starts at its line (Rule 6.16).
#[test]
fn a_line_a_pruned_branch_only_ends_on_starts_there() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-decided-ends-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(false);\n",
        "}\n",
        "export function register(flag: boolean): void {\n",
        "  if (flag) {\n",
        "    queue.process(\"digest\", (a: string) => erase(a));\n",
        "  } queue.later((b: string) => save(b));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(0, "worker.ts#register".to_owned(), Some("worker.ts:9".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:9".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A branch a callee pruned because its caller passed a constant (`register(false)` hands
/// `flag` to `helper`) is not pruned when the caller is walked as an entry, so a key there may
/// find the callee's function first. The caller is decided too, and its function starts at its
/// line, which finds it either way (Rule 6.16).
#[test]
fn a_key_a_callee_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-callee-decided-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(false);\n",
        "}\n",
        "export function register(flag: boolean): void {\n",
        "  helper(flag);\n",
        "  queue.process(\"digest\", (b: string) => save(b));\n",
        "}\n",
        "function helper(flag: boolean): void {\n",
        "  if (flag) queue.process(\"digest\", (a: string) => erase(a));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:8".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:8".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A function made in a closure that runs after its maker returned (`makeRegister` returns it,
/// `main` calls it) is never made when the maker is walked as an entry, so it offers no start.
/// A closure run while its maker runs (`forEach`) still offers one (Rule 6.16).
#[test]
fn a_function_made_in_a_returned_closure_offers_no_start() {
    for (name, body, want) in [
        (
            "returned",
            concat!(
                "export function makeRegister(): () => void {\n",
                "  return () => queue.process(\"digest\", (b: string) => save(b));\n",
                "}\n",
                "export function main(): void {\n",
                "  const r = makeRegister();\n",
                "  r();\n",
                "}\n",
            ),
            None,
        ),
        (
            "forEach",
            concat!(
                "export function register(): void {\n",
                "  [1].forEach(() => queue.process(\"digest\", (b: string) => save(b)));\n",
                "}\n",
                "export function main(): void {\n",
                "  register();\n",
                "}\n",
            ),
            Some((1, "worker.ts#register", "worker.ts:digest")),
        ),
        (
            // The first call's closure runs while a later call of its maker does: it is still
            // not live, since walked as an entry `make` never runs it.
            "later call",
            concat!(
                "export function make(run?: () => void): () => void {\n",
                "  if (run) run();\n",
                "  return () => queue.process(\"digest\", (b: string) => save(b));\n",
                "}\n",
                "export function main(): void {\n",
                "  const r = make();\n",
                "  make(r);\n",
                "}\n",
            ),
            None,
        ),
    ] {
        let dir = std::env::temp_dir().join(format!("flowmap-start-returned-closure-{}-{}", name.replace(' ', "-"), std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
        let worker = ["import * as queue from \"bullish\";\n", "import { save } from \"./store\";\n", body].concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = Options::new(Tier::One, Level::Function);
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process");
        let starts: Vec<_> = process.iter().flat_map(|u| &u.starts).map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
        let want: Vec<_> = want.into_iter().map(|(arg, entry, site)| (arg, entry, Some(site))).collect();
        assert_eq!(starts, want, "{name}: {:#?}", model.unknown_calls());
        for u in model.unknown_calls() {
            for s in &u.starts {
                let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
                let trace = analyze_model(&dir, &started, &opts).map(|m| m.trace_at(Level::Function).to_string());
                assert!(
                    trace.as_ref().is_ok_and(|t| t.contains("store.ts#save")),
                    "{name}: {s:?} is offered, but finds nothing: {trace:?}"
                );
            }
        }
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A function made while its box calls a closure its caller handed it offers no start: walked as an
/// entry, the closure is not known. One its own run made still offers one (Rule 6.16).
#[test]
fn a_function_made_while_a_handed_closure_runs_offers_no_start() {
    for (name, body, want) in [
        (
            // A closure an earlier call returned, handed back in: walked as an entry `run` is not
            // known, so the function handed to it is never called.
            "caller's closure",
            concat!(
                "export function register(run?: (cb: () => void) => void): (cb: () => void) => void {\n",
                "  if (run) run(() => queue.process(\"digest\", (b: string) => save(b)));\n",
                "  return (cb: () => void) => cb();\n",
                "}\n",
                "export function main(): void {\n",
                "  const run = register();\n",
                "  register(run);\n",
                "}\n",
            ),
            None,
        ),
        (
            // The same with a closure whose maker still runs: a closure of a box that runs, called
            // from another box, is not entered again (Rule 1.12), so nothing is made.
            "live invoker",
            concat!(
                "export function register(run?: (cb: () => void) => void): void {\n",
                "  if (run) run(() => queue.process(\"digest\", (b: string) => save(b)));\n",
                "}\n",
                "export function main(): void {\n",
                "  const k = (cb: () => void) => cb();\n",
                "  register(k);\n",
                "}\n",
            ),
            None,
        ),
        (
            // And with a named function the caller hands: it calls back into `register`, which runs.
            "named runner",
            concat!(
                "function runner(cb: () => void): void {\n",
                "  cb();\n",
                "}\n",
                "export function register(run?: (cb: () => void) => void): void {\n",
                "  if (run) run(() => queue.process(\"digest\", (b: string) => save(b)));\n",
                "}\n",
                "export function main(): void {\n",
                "  register(runner);\n",
                "}\n",
            ),
            None,
        ),
        (
            // A closure the same run made still offers its start.
            "same run",
            concat!(
                "export function register(): void {\n",
                "  const go = (cb: () => void) => cb();\n",
                "  go(() => queue.process(\"digest\", (b: string) => save(b)));\n",
                "}\n",
                "export function main(): void {\n",
                "  register();\n",
                "}\n",
            ),
            Some((1, "worker.ts#register", "worker.ts:digest")),
        ),
    ] {
        let dir = std::env::temp_dir().join(format!("flowmap-start-handed-closure-{}-{}", name.replace(' ', "-"), std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
        let worker = ["import * as queue from \"bullish\";\n", "import { save } from \"./store\";\n", body].concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = Options::new(Tier::One, Level::Function);
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process");
        let starts: Vec<_> = process.iter().flat_map(|u| &u.starts).map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
        let want: Vec<_> = want.into_iter().map(|(arg, entry, site)| (arg, entry, Some(site))).collect();
        assert_eq!(starts, want, "{name}: {:#?}", model.unknown_calls());
        for u in model.unknown_calls() {
            for s in &u.starts {
                let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
                let trace = analyze_model(&dir, &started, &opts).map(|m| m.trace_at(Level::Function).to_string());
                assert!(
                    trace.as_ref().is_ok_and(|t| t.contains("store.ts#save")),
                    "{name}: {s:?} is offered, but finds nothing: {trace:?}"
                );
            }
        }
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A function made in a returned closure (`factory`'s) stays one that offers no start when a
/// later call reuses the walk that made it (Rule 5.1) and makes it again for other captures:
/// both calls reach `g` through the same last three calls, with arguments made alike (Rule 6.16).
#[test]
fn a_function_a_reused_walk_makes_again_in_a_returned_closure_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-reused-returned-closure-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "type Doc = { v: string };\n",
        "type Cb = (j: string) => string;\n",
        "function w1(x: Doc, f: (x: Doc) => Cb): Cb { return w2(x, f); }\n",
        "function w2(x: Doc, f: (x: Doc) => Cb): Cb { return w3(x, f); }\n",
        "function w3(x: Doc, f: (x: Doc) => Cb): Cb { return w4(x, f); }\n",
        "function w4(x: Doc, f: (x: Doc) => Cb): Cb { return f(x); }\n",
        "function make(seed: string): Doc { return { v: seed }; }\n",
        "function factory(dep: Doc): () => Cb {\n",
        "  return () =>\n",
        "    (j: string) => save(j + dep.v);\n",
        "}\n",
        "function g(dep: Doc): Cb {\n",
        "  const r = factory(dep);\n",
        "  return r();\n",
        "}\n",
        "export function main(seed: string): void {\n",
        "  const a = make(seed);\n",
        "  const b = make(seed);\n",
        "  queue.process(\"one\", w1(a, g));\n",
        "  queue.process(\"two\", w1(b, g));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process: Vec<_> = model.unknown_calls().iter().filter(|u| u.callee == "queue.process").collect();
    assert_eq!(process.len(), 2, "{:#?}", model.unknown_calls());
    assert!(process.iter().all(|u| u.starts.is_empty()), "{process:#?}");
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
            assert!(analyze_model(&dir, &started, &opts).is_ok(), "{s:?} is offered, but its site finds nothing");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}

/// A callee that pruned a branch (`w4`, given `off` from the top) decides its callers even
/// when a later call reuses its walk (Rule 5.1): `keep` reaches `w4` through the same last
/// three calls as `digest`, so `w4` is not walked again, yet `keep` is decided too and its
/// function starts at its line, not by a key `w4`'s skipped function would claim (Rule 6.16).
#[test]
fn a_caller_a_reused_walk_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-reused-decided-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  const off = false;\n",
        "  digest(off); keep(off);\n",
        "}\n",
        "function digest(flag: boolean): void { w1(flag); }\n",
        "export function keep(flag: boolean): void {\n",
        "  w1(flag);\n",
        "  queue.process(\"digest\", (b: string) => save(b));\n",
        "}\n",
        "function w1(flag: boolean): void { w2(flag); }\n",
        "function w2(flag: boolean): void { w3(flag); }\n",
        "function w3(flag: boolean): void { w4(flag); }\n",
        "function w4(flag: boolean): void {\n",
        "  if (flag) queue.process(\"digest\", (a: string) => erase(a));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#keep".to_owned(), Some("worker.ts:10".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#keep".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:10".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// Mutual recursion (`main` and `register` call each other): walked from `main`, `register`'s
/// call to `main` is cut (Rule 1.12), so `register` hands its function with key `x` first. Walked
/// as the entry `register`, `main` runs and `register` is cut, so `main`'s function takes the key.
/// The boxes above a cut own no key: the start is at the function's line, which finds it either
/// way (Rule 6.16).
#[test]
fn a_key_a_recursion_cut_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-recursion-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register();\n",
        "  queue.process(\"x\", (a: string) => erase(a));\n",
        "}\n",
        "export function register(): void {\n",
        "  main();\n",
        "  queue.process(\"x\", (b: string) => save(b));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
        .filter(|(_, entry, _)| entry == "worker.ts#register")
        .collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:9".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:9".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A depth cut-off counts as a recursion cut does: from `main`, `w63` is one call too deep
/// (`MAX_DEPTH`, 64) and its function is never handed, so `register`'s takes the key. Walked as the
/// entry `register`, the stack is one shorter, `w63` runs and hands its own function with that key
/// first, so `register`'s starts at its line (Rule 6.16).
#[test]
fn a_key_above_a_depth_cut_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-depth-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let mut worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register();\n",
        "}\n",
        "export function register(): void {\n",
        "  w1();\n",
        "  queue.process(\"digest\", (b: string) => save(b));\n",
        "}\n",
    )
    .to_owned();
    worker.extend((1..63).map(|i| format!("function w{i}(): void {{ w{}(); }}\n", i + 1)));
    worker.push_str("function w63(): void { queue.process(\"digest\", (a: string) => erase(a)); }\n");
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
        .filter(|(_, entry, _)| entry == "worker.ts#register")
        .collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:8".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:8".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    // The key would have started the wrong function.
    let keyed = Entry { site: Some("worker.ts:digest".into()), ..started };
    let trace = analyze_model(&dir, &keyed, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// An inline cut-off counts as a depth cut does: from `main`, `register` runs under `go`, one
/// closure deep, so `c32` is one closure too deep (`MAX_INLINE`, 32) and its function is never
/// handed, so `register`'s takes the key. Walked as the entry `register`, `c32` runs and hands its
/// own function with that key first, so `register`'s starts at its line (Rule 6.16).
#[test]
fn a_key_above_an_inline_cut_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-inline-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let mut worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  const go = (): void => register();\n",
        "  go();\n",
        "}\n",
        "export function register(): void {\n",
        "  const c32 = (): void => queue.process(\"digest\", (a: string) => erase(a));",
    )
    .to_owned();
    worker.extend((1..32).rev().map(|i| format!(" const c{i} = (): void => c{}();", i + 1)));
    worker.push_str("\n  c1();\n  queue.process(\"digest\", (b: string) => save(b));\n}\n");
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
        .filter(|(_, entry, _)| entry == "worker.ts#register")
        .collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:10".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:10".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    // The key would have started the wrong function.
    let keyed = Entry { site: Some("worker.ts:digest".into()), ..started };
    let trace = analyze_model(&dir, &keyed, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A function inside the handed one is made only once that one runs, so it never comes first on
/// the line: above a recursion cut, `(b) => …` holding `(x) => x` still starts at its line, and
/// that site runs `save` (Rule 6.16).
#[test]
fn a_function_inside_one_above_a_cut_does_not_take_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-cut-nested-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register();\n",
        "  queue.later((a: string) => erase(a));\n",
        "}\n",
        "export function register(): void {\n",
        "  main();\n",
        "  queue.later((b: string) => save([b].map((x) => x)[0]));\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
        .filter(|(_, entry, _)| entry == "worker.ts#register")
        .collect();
    assert_eq!(starts, [(0, "worker.ts#register".to_owned(), Some("worker.ts:9".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:9".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A box above a cut offers its function's line only when no other function starts there: with
/// `main` and `register` on one line, the walk from `main` makes `register`'s `b` first, but walked
/// as the entry `register` the cut falls at `register`, `main` runs and its `a` is made first on
/// that line (Rule 6.16). The same for a depth cut, whose deeper function the walk never made.
#[test]
fn a_line_a_recursion_cut_shares_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-cut-line-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let opts = Options::new(Tier::One, Level::Function);
    let register_starts = |worker: &str| {
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        model
            .unknown_calls()
            .iter()
            .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
            .filter(|(_, entry, _)| entry == "worker.ts#register")
            .collect::<Vec<_>>()
    };
    let recursion = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void { register(); queue.later((a: string) => erase(a)); } ",
        "export function register(): void { main(); queue.later((b: string) => save(b)); }\n",
    );
    assert_eq!(register_starts(recursion), []);
    let mut depth = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register();\n",
        "}\n",
        "export function register(): void { w1(); queue.later((b: string) => save(b)); } ",
        "function w63(): void { queue.later((a: string) => erase(a)); }\n",
    )
    .to_owned();
    depth.extend((1..63).map(|i| format!("function w{i}(): void {{ w{}(); }}\n", i + 1)));
    assert_eq!(register_starts(&depth), []);
    drop(std::fs::remove_dir_all(dir));
}

/// A walk that met a recursion cut (`w4` calls `main`, which runs) reused for a later call
/// (Rule 5.1): `keep` reaches `w4` through the same last three calls as `digest`, so `w4` is not
/// walked again, yet `keep` sits above the cut too and its function starts at its line. Walked as
/// the entry `keep`, `main` runs and hands its own function with that key first (Rule 6.16).
#[test]
fn a_key_above_a_reused_walks_recursion_cut_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-reused-recursion-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  digest(); keep();\n",
        "  queue.process(\"digest\", (a: string) => erase(a));\n",
        "}\n",
        "function digest(): void { w1(); }\n",
        "export function keep(): void {\n",
        "  w1();\n",
        "  queue.process(\"digest\", (b: string) => save(b));\n",
        "}\n",
        "function w1(): void { w2(); }\n",
        "function w2(): void { w3(); }\n",
        "function w3(): void { w4(); }\n",
        "function w4(): void { main(); }\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> = model
        .unknown_calls()
        .iter()
        .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
        .filter(|(_, entry, _)| entry == "worker.ts#keep")
        .collect();
    assert_eq!(starts, [(1, "worker.ts#keep".to_owned(), Some("worker.ts:10".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#keep".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:10".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A function made by a closure the entry made (`register`) but called from another
/// component's click handler (`Child`'s) runs only while that handler does, after the entry's
/// own body has returned: no start is offered for it, and every start offered analyzes
/// (Rule 6.16).
#[test]
fn a_function_made_by_a_closure_a_handler_calls_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-closure-in-handler-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { save } from \"./store\";\n",
        "function Child({ register }: { register: () => void }) {\n",
        "  return <button onClick={() => register()}>Go</button>;\n",
        "}\n",
        "export function App() {\n",
        "  const register = () => queue.process(\"digest\", (j: string) => save(j));\n",
        "  return <Child register={register} />;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let process = model.unknown_calls().iter().find(|u| u.callee == "queue.process");
    assert!(process.is_some_and(|u| u.starts.is_empty()), "{:#?}", model.unknown_calls());
    for u in model.unknown_calls() {
        for s in &u.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Queue".into(), event: None, site: s.site.clone(), language: None };
            assert!(analyze_model(&dir, &started, &opts).is_ok(), "{s:?} is offered, but its site finds nothing");
        }
    }
    drop(std::fs::remove_dir_all(dir));
}

/// An object kept in a variable and then handed (`router.route(options)`) holding one function
/// is that function; its call did not make it, so it starts at its own line. One holding two
/// functions offers none (Rule 6.16).
#[test]
fn a_function_in_a_stored_object_argument_starts_at_its_line() {
    for (name, fields, want) in [
        ("one", "  handler: (job: string) => save(job),\n", Some((0, "worker.ts#main", "worker.ts:6"))),
        ("two", "  before: (job: string) => save(job),\n  handler: (job: string) => save(job),\n", None),
    ] {
        let dir = std::env::temp_dir().join(format!("flowmap-start-stored-object-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("store.ts"), "export function save(a: string): string {\n  return a;\n}\n").unwrap();
        let worker = [
            "import * as router from \"routerish\";\n",
            "import { save } from \"./store\";\n",
            "export function main(): void {\n",
            "  const options = {\n",
            "  url: \"/x\",\n",
            fields,
            "  };\n",
            "  router.route(options);\n",
            "}\n",
        ]
        .concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = Options::new(Tier::One, Level::Function);
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let route = model.unknown_calls().iter().find(|u| u.callee == "router.route").unwrap();
        let starts: Vec<_> = route.starts.iter().map(|s| (s.arg, s.entry.as_str(), s.site.as_deref())).collect();
        let want: Vec<_> = want.into_iter().map(|(arg, entry, site)| (arg, entry, Some(site))).collect();
        assert_eq!(starts, want, "{name}: {route:#?}");
        for s in &route.starts {
            let started = Entry { entry: s.entry.clone(), actor: "Client".into(), event: None, site: s.site.clone(), language: None };
            let trace = analyze_model(&dir, &started, &opts).map(|m| m.trace_at(Level::Function).to_string());
            assert!(trace.as_ref().is_ok_and(|t| t.contains("store.ts#save")), "{name}: {s:?} finds nothing: {trace:?}");
        }
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A call key that a named DOM event handler in the same file also answers to (`onClick={save}`
/// and `queue.process("save", …)`) would find both, so the function starts at its line, and that
/// runs only it (Rule 6.16).
#[test]
fn a_key_a_named_jsx_handler_shares_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-jsx-key-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function persist(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { persist, save } from \"./store\";\n",
        "export function App() {\n",
        "  queue.process(\"save\", (job: string) => persist(job));\n",
        "  return <button onClick={save}>Go</button>;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "app.tsx#App".to_owned(), Some("app.tsx:4".to_owned()))], "{:#?}", model.unknown_calls());
    let started = Entry { entry: "app.tsx#App".into(), actor: "Queue".into(), event: None, site: Some("app.tsx:4".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#persist") && !trace.contains("store.ts#save") && !trace.contains("actor:User"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A named handler in JSX at the module's top level (`const Go = <button onClick={save} />`) is
/// read too: the key `save` is not offered, and the function starts at its line (Rule 6.16).
#[test]
fn a_key_a_module_level_jsx_handler_shares_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-module-jsx-key-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function persist(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { persist, save } from \"./store\";\n",
        "export const Go = <button onClick={save}>Go</button>;\n",
        "export function App() {\n",
        "  queue.process(\"save\", (job: string) => persist(job));\n",
        "  return Go;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "app.tsx#App".to_owned(), Some("app.tsx:5".to_owned()))], "{:#?}", model.unknown_calls());
    let started = Entry { entry: "app.tsx#App".into(), actor: "Queue".into(), event: None, site: Some("app.tsx:5".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#persist") && !trace.contains("store.ts#save"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A test a caller decided true with no `else` decides its box too: walked as an entry, the
/// flag is unknown and `helper()` runs, registering the key first, so the start is the line (Rule 6.16).
#[test]
fn a_true_test_without_an_else_a_caller_decided_starts_at_its_line() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-true-no-else-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let worker = concat!(
        "import * as queue from \"bullish\";\n",
        "import { erase, save } from \"./store\";\n",
        "export function main(): void {\n",
        "  register(true);\n",
        "}\n",
        "export function register(flag: boolean): void {\n",
        "  if (flag || helper()) queue.process(\"digest\", (b: string) => save(b));\n",
        "}\n",
        "function helper(): boolean {\n",
        "  queue.process(\"digest\", (a: string) => erase(a));\n",
        "  return true;\n",
        "}\n",
    );
    std::fs::write(dir.join("worker.ts"), worker).unwrap();
    let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    let starts: Vec<_> =
        model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone()))).collect();
    assert_eq!(starts, [(1, "worker.ts#register".to_owned(), Some("worker.ts:7".to_owned()))], "{:#?}", model.unknown_calls());
    let started =
        Entry { entry: "worker.ts#register".into(), actor: "Queue".into(), event: None, site: Some("worker.ts:7".into()), language: None };
    let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{trace}");
    drop(std::fs::remove_dir_all(dir));
}

/// A line that holds a call entry point's other argument (`registerAfter("daily", () => …, job)`) and a function
/// handed to an unknown call: walked from a caller, the job is a function and the other argument does not run, but
/// walked as an entry the job is unknown, so the line may find the other first. No start is offered at it.
#[test]
fn a_line_an_entry_points_other_argument_shares_offers_no_start() {
    // The handler a local's value, or a field of a local object (`jobs.run`), which the walk reads by value too.
    for (n, (call, param, handler)) in [
        ("register(save)", "job: (a: string) => string", "job"),
        ("register({ run: save })", "jobs: { run: (a: string) => string }", "jobs.run"),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = std::env::temp_dir().join(format!("flowmap-start-other-arg-line-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let store =
            "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
        std::fs::write(dir.join("store.ts"), store).unwrap();
        let worker = format!(
            "import * as queue from \"bullish\";\nimport {{ registerAfter }} from \"@acme/jobs\";\nimport {{ erase, save }} from \"./store\";\n\
             export function main(): void {{\n  {call};\n}}\nexport function register({param}): void {{\n  \
             registerAfter(\"daily\", () => erase(\"wrong\"), {handler}); queue.later((b: string) => save(b));\n}}\n"
        );
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let catalog = flowmap_core::catalog::Catalog::parse(
            "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\ntitle = 0\nactor = \"Queue\"\n",
        )
        .unwrap();
        let mut opts = Options::new(Tier::One, Level::Function);
        opts.catalog = flowmap_core::catalog::Catalog::builtin().with(catalog);
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let starts: Vec<_> = model
            .unknown_calls()
            .iter()
            .filter(|u| u.site == "worker.ts:8")
            .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
            .collect();
        assert!(model.unknown_calls().iter().any(|u| u.site == "worker.ts:8"), "{handler}: queue.later is listed");
        // Whatever is offered must run `save` when reopened, never `erase`.
        for (_, e, site) in &starts {
            let Some(site) = site else { continue };
            let started = Entry { entry: e.clone(), actor: "Queue".into(), event: None, site: Some(site.clone()), language: None };
            let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
            assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{handler} {site}: {trace}");
        }
        assert!(!starts.iter().any(|(_, _, s)| s.as_deref() == Some("worker.ts:8")), "{handler}: {starts:?}");
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A method call that a caller's object answers (`w.discard(…)`, a method that runs nothing) is an unknown call
/// when the box is walked as an entry: the function it is handed then runs and may register the key first. The
/// start is not the key, and whatever is offered runs only the function it was offered for (Rule 6.16).
#[test]
fn a_key_a_callers_object_decided_is_not_offered() {
    // The object a class's (`new Worker()`), an object literal with the function in a field, or one a function returns,
    // whose functions the walk calls through the datum (`fn_fields`, Rule 1.21).
    for (n, made) in ["new Worker()", "{ discard: (_f: () => void) => {} }", "makeWorker()"].into_iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("flowmap-start-dispatch-key-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let store =
            "export function save(a: string): string {\n  return a;\n}\nexport function erase(a: string): string {\n  return a;\n}\n";
        std::fs::write(dir.join("store.ts"), store).unwrap();
        let worker = [
            "import * as queue from \"bullish\";\n",
            "import { erase, save } from \"./store\";\n",
            "class Worker {\n",
            "  discard(_f: () => void): void {}\n",
            "}\n",
            "export function main(): void {\n",
            &format!("  register({made});\n"),
            "}\n",
            "export function register(w: { discard(f: () => void): void }): void {\n",
            "  w.discard(() => queue.process(\"digest\", (a: string) => erase(a)));\n",
            "  queue.process(\"digest\", (b: string) => save(b));\n",
            "}\n",
            "function makeWorker() {\n",
            "  return { discard: (_f: () => void) => {} };\n",
            "}\n",
        ]
        .concat();
        std::fs::write(dir.join("worker.ts"), worker).unwrap();
        let entry = Entry { entry: "worker.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
        let opts = Options::new(Tier::One, Level::Function);
        let model = analyze_model(&dir, &entry, &opts).unwrap();
        let starts: Vec<_> = model
            .unknown_calls()
            .iter()
            .filter(|u| u.site == "worker.ts:11")
            .flat_map(|u| u.starts.iter().map(|s| (s.arg, s.entry.clone(), s.site.clone())))
            .collect();
        assert!(starts.iter().all(|(.., site)| site.as_deref() != Some("worker.ts:digest")), "{made}: {starts:?}");
        for (_, e, site) in &starts {
            let Some(site) = site else { continue };
            let started = Entry { entry: e.clone(), actor: "Queue".into(), event: None, site: Some(site.clone()), language: None };
            let trace = analyze_model(&dir, &started, &opts).unwrap().trace_at(Level::Function).to_string();
            assert!(trace.contains("store.ts#save") && !trace.contains("store.ts#erase"), "{site}: {trace}");
        }
        drop(std::fs::remove_dir_all(dir));
    }
}

/// A DOM event prop on the line whose handler is matched by its line, not its name (`onClick={save as F}`), is
/// collected by a line site too: a function handed to an unknown call on that line offers no start there (Rule 6.16).
#[test]
fn a_line_a_wrapped_jsx_handler_shares_offers_no_start() {
    let dir = std::env::temp_dir().join(format!("flowmap-start-jsx-wrapped-line-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let store = "export function save(a: string): string {\n  return a;\n}\nexport function persist(a: string): string {\n  return a;\n}\n";
    std::fs::write(dir.join("store.ts"), store).unwrap();
    let app = concat!(
        "import * as queue from \"bullish\";\n",
        "import { persist, save } from \"./store\";\n",
        "export function App() {\n",
        "  const b = <button onClick={save as () => string}>Go</button>; queue.later((job: string) => persist(job));\n",
        "  return b;\n",
        "}\n",
    );
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let entry = Entry { entry: "app.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options::new(Tier::One, Level::Function);
    let model = analyze_model(&dir, &entry, &opts).unwrap();
    assert!(model.unknown_calls().iter().any(|u| u.site == "app.tsx:4"), "{:#?}", model.unknown_calls());
    let starts: Vec<_> = model.unknown_calls().iter().flat_map(|u| u.starts.iter().map(|s| (s.entry.clone(), s.site.clone()))).collect();
    assert!(starts.iter().all(|(_, site)| site.as_deref() != Some("app.tsx:4")), "{starts:?}");
    drop(std::fs::remove_dir_all(dir));
}
