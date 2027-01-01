//! The system view joins use cases by the queues between them (design: System view).

#![expect(clippy::unwrap_used, clippy::panic, reason = "test helpers fail the test the same way the tests do")]

use flowmap_core::catalog::Catalog;
use flowmap_core::system::{Case, system};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

#[test]
fn a_job_one_use_case_adds_reaches_the_stage_that_runs_it() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog()
        .with(Catalog::parse("[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let case = |id: &str, entry: &str, actor: &str| {
        let e = Entry { entry: entry.into(), actor: actor.into(), event: None, site: None, language: None };
        Case { id: id.into(), title: id.into(), touches: analyze_model(&src, &e, &opts).unwrap().touches() }
    };
    let v = system(&[case("decide", "decide.ts#onDecide", "Client"), case("deliver", "deliver.ts#DeliveryStage.handle", "Queue")]);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    assert!(lines.contains(&"case:decide -> actor:Queue.delivery".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"actor:Queue.delivery -> case:deliver".to_owned()), "{lines:#?}");
}

// Ruby's: a job enqueued by its class (`ReceiptJob.perform_later`) goes to the queue named for the class, the one its
// `perform` runs from.
#[test]
fn a_ruby_job_one_use_case_enqueues_reaches_its_perform() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/rails");
    let opts = Options::new(Tier::One, Level::Function);
    let cases: Vec<Case> = flowmap_core::suggest::suggest(&src)
        .unwrap()
        .into_iter()
        .map(|s| Case { touches: analyze_model(&src, &s.entry, &opts).unwrap().touches(), id: s.id, title: s.title })
        .collect();
    let v = system(&cases);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    assert!(lines.contains(&"case:post-orders -> actor:Queue.receipt-job".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"actor:Queue.receipt-job -> case:receipt-job".to_owned()), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("actor:Queue ") || l.ends_with("actor:Queue")), "{lines:#?}");
    // They meet at the table too: the action creates an `Order` that the job finds.
    assert!(lines.contains(&"case:post-orders -> actor:Database.Order".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"case:receipt-job -> actor:Database.Order".to_owned()), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.ends_with("actor:Database")), "{lines:#?}");
}

#[test]
fn many_use_cases_from_one_parse_match_each_on_its_own() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let entries: Vec<Entry> =
        [("decide.ts#onDecide", "Client"), ("deliver.ts#DeliveryStage.handle", "Queue"), ("decide.ts#onDecide", "Host")]
            .into_iter()
            .map(|(e, a)| Entry { entry: e.into(), actor: a.into(), event: None, site: None, language: None })
            .collect();
    // Enough cases for several threads, each with its own parse.
    let cases: Vec<_> = (0..20).map(|i| (entries[i % entries.len()].clone(), flowmap_core::flow::Names::default())).collect();
    let opts = Options::new(Tier::One, Level::Function);
    let many = flowmap_core::analyze_many(&src, &cases, &opts.catalog).unwrap();
    assert_eq!(many.len(), cases.len());
    for ((e, _), m) in cases.iter().zip(many) {
        let alone = analyze_model(&src, e, &opts).unwrap();
        assert_eq!(m.unwrap().trace_at(Level::Function).to_string(), alone.trace_at(Level::Function).to_string(), "{}", e.entry);
    }
}

#[test]
fn each_use_case_is_handed_on_as_it_is_walked_and_a_stop_ends_the_rest() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let e = Entry { entry: "decide.ts#onDecide".into(), actor: "Client".into(), event: None, site: None, language: None };
    let cases: Vec<_> = (0..20).map(|_| (e.clone(), flowmap_core::flow::Names::default())).collect();
    let catalog = flowmap_core::builtin_catalog();
    let seen = Mutex::new(Vec::new());
    let go = AtomicBool::new(false);
    flowmap_core::analyze_each(&src, &cases, &catalog, &go, &|i, m| {
        assert!(m.is_ok());
        seen.lock().unwrap().push(i);
    })
    .unwrap();
    let mut all = seen.into_inner().unwrap();
    all.sort_unstable();
    assert_eq!(all, (0..20).collect::<Vec<_>>());
    // Stopped from the first result on: the walks that had not started do not run.
    let stop = AtomicBool::new(false);
    let count = Mutex::new(0);
    flowmap_core::analyze_each(&src, &cases, &catalog, &stop, &|_, _| {
        *count.lock().unwrap() += 1;
        stop.store(true, Ordering::SeqCst);
    })
    .unwrap();
    let n = count.into_inner().unwrap();
    assert!((1..20).contains(&n), "{n} of 20 ran");
}

#[test]
fn a_stage_event_hands_its_job_to_the_queue_it_names() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let case = |event: &str| {
        let e = Entry {
            entry: "main.ts#main".into(),
            actor: "Queue".into(),
            event: None,
            site: Some(format!("main.ts:{event}")),
            language: None,
        };
        Case { id: event.into(), title: event.into(), touches: analyze_model(&src, &e, &opts).unwrap().touches() }
    };
    let v = system(&[case("import-score:completed"), case("import-filter:completed"), case("import-deduplicate:failed")]);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    for want in [
        "actor:Queue.import-score -> case:import-score:completed",
        "case:import-score:completed -> actor:Queue.import-filter",
        "actor:Queue.import-filter -> case:import-filter:completed",
        "case:import-filter:completed -> actor:Queue.import-deduplicate",
        "actor:Queue.import-deduplicate -> case:import-deduplicate:failed",
    ] {
        assert!(lines.contains(&want.to_owned()), "{want}\n{lines:#?}");
    }
}

#[test]
fn stage_events_with_one_setup_read_as_each_alone() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = catalog.clone();
    let src = dir.join("src");
    let cases: Vec<_> = ["import-score:completed", "import-filter:completed", "import-deduplicate:failed"]
        .into_iter()
        .map(|ev| {
            (
                Entry {
                    entry: "main.ts#main".into(),
                    actor: "Queue".into(),
                    event: None,
                    site: Some(format!("main.ts:{ev}")),
                    language: None,
                },
                flowmap_core::flow::Names::default(),
            )
        })
        .collect();
    let many = flowmap_core::analyze_many(&src, &cases, &catalog).unwrap();
    for ((e, _), m) in cases.iter().zip(many) {
        assert_eq!(
            m.unwrap().trace_at(Level::Function).to_string(),
            analyze_model(&src, e, &opts).unwrap().trace_at(Level::Function).to_string(),
            "{:?}",
            e.site
        );
    }
}

/// A repeatable job is the Scheduler's use case: it gives the job to the queue the add names,
/// so the stage that runs from that queue is linked (Rule 6.18).
#[test]
fn a_schedule_gives_its_job_to_the_queue_its_stage_runs_from() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/schedules");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let case = |id: &str, entry: &str, actor: &str, site: Option<&str>| {
        let e = Entry { entry: entry.into(), actor: actor.into(), event: None, site: site.map(str::to_owned), language: None };
        Case { id: id.into(), title: id.into(), touches: analyze_model(&src, &e, &opts).unwrap_or_else(|e| panic!("{id}: {e}")).touches() }
    };
    let v = system(&[
        case("export", "worker/main.ts#main", "Scheduler", Some("worker/main.ts:coverage-export:schedule")),
        case("digest", "worker/main.ts#main", "Scheduler", Some("worker/main.ts:digest:schedule")),
        case("reports", "worker/main.ts#main", "Scheduler", Some("worker/main.ts:reports:schedule")),
        case("local", "worker/local.ts#startLocal", "Scheduler", Some("worker/local.ts:digest:schedule")),
        case("archive", "worker/bulk.ts#startBulk", "Scheduler", Some("worker/bulk.ts:archive:schedule")),
        case("stage", "worker/stages/coverage-export.ts#CoverageExportStage.handle", "Queue", None),
    ]);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    assert_eq!(
        lines,
        [
            "actor:Queue.coverage-export -> case:stage",
            "actor:Scheduler -> case:archive",
            "actor:Scheduler -> case:digest",
            "actor:Scheduler -> case:export",
            "actor:Scheduler -> case:local",
            "actor:Scheduler -> case:reports",
            "case:archive -> actor:Queue.archive",
            "case:digest -> actor:Queue.digest",
            "case:export -> actor:Queue.coverage-export",
            "case:local -> actor:Queue.digest",
            "case:reports -> actor:Queue.reports",
        ],
        "{lines:#?}"
    );
    // The digest's add without `repeat` is not part of its schedule.
    let digest = Entry {
        entry: "worker/main.ts#main".into(),
        actor: "Scheduler".into(),
        event: None,
        site: Some("worker/main.ts:digest:schedule".into()),
        language: None,
    };
    let trace = analyze_model(&src, &digest, &opts).unwrap().trace_at(Level::Function).to_string();
    assert!(!trace.contains("'now'"), "{trace}");
    // Startup work no add uses stays out, as a handler's setup does: no line or box of it (the
    // `name` table still lists what config is called there).
    assert!(!trace.lines().any(|l| !l.starts_with("name ") && l.contains("#configure")), "{trace}");
    // The Scheduler gives the setup its parameters; a module-level value it reads is read.
    assert!(trace.contains("exchange actor:Scheduler -> worker/main.ts#main : {config, provider} -> ∅\n"), "{trace}");
    assert!(trace.contains("exchange worker/main.ts#main -> store:"), "{trace}");
}

#[test]
fn each_site_of_a_shared_setup_is_handed_on_as_it_finishes() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let cases: Vec<_> = ["import-score:completed", "import-filter:completed", "import-deduplicate:failed"]
        .into_iter()
        .map(|ev| {
            (
                Entry {
                    entry: "main.ts#main".into(),
                    actor: "Queue".into(),
                    event: None,
                    site: Some(format!("main.ts:{ev}")),
                    language: None,
                },
                flowmap_core::flow::Names::default(),
            )
        })
        .collect();
    let many: Vec<String> = flowmap_core::analyze_many(&src, &cases, &catalog)
        .unwrap()
        .into_iter()
        .map(|m| m.unwrap().trace_at(Level::Function).to_string())
        .collect();
    let seen = Mutex::new(Vec::new());
    let go = AtomicBool::new(false);
    flowmap_core::analyze_each(&src, &cases, &catalog, &go, &|i, m| {
        seen.lock().unwrap().push((i, m.unwrap().trace_at(Level::Function).to_string()));
    })
    .unwrap();
    let mut seen = seen.into_inner().unwrap();
    seen.sort_by_key(|(i, _)| *i);
    assert_eq!(seen.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2], "once per site");
    assert_eq!(seen.into_iter().map(|(_, t)| t).collect::<Vec<_>>(), many);
    // A site is handed on before the next runs: a stop at the first ends the group there.
    let stop = AtomicBool::new(false);
    let count = Mutex::new(0);
    flowmap_core::analyze_each(&src, &cases, &catalog, &stop, &|_, _| {
        *count.lock().unwrap() += 1;
        stop.store(true, Ordering::SeqCst);
    })
    .unwrap();
    assert_eq!(count.into_inner().unwrap(), 1);
}

/// The targets of what a Scheduler use case of `files` at `site` hands to actors, with `catalog`.
fn scheduled_targets(files: &[(&str, &str)], catalog: &str, site: &str) -> Vec<Option<String>> {
    let root = PathBuf::from("/project/src");
    let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
    let opts = Options {
        catalog: flowmap_core::builtin_catalog().with(Catalog::parse(catalog).unwrap()),
        ..Options::new(Tier::One, Level::Function)
    };
    let e = Entry { entry: "main.ts#main".into(), actor: "Scheduler".into(), event: None, site: Some(site.into()), language: None };
    let m = flowmap_core::analyze_sources(&sources, &root, &e, &opts).unwrap_or_else(|e| panic!("{site}: {e}"));
    m.touches().into_iter().filter(|t| !t.from_actor && t.actor == "Queue").map(|t| t.target).collect()
}

const QUEUE_SINK: &str = "[[sink]]\nmodule = \"@acme/q\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n";

/// A workspace package that exports only subpaths is still a workspace package: the seam's
/// interface methods name what they return, and the schedule runs (Rule 1.20, 6.18).
#[test]
fn a_package_with_only_subpath_exports_names_its_seams() {
    let package = r#"{ "name": "@acme/q", "exports": { "./types": { "types": "./dist/types.d.ts" }, "./memory": { "types": "./dist/memory.d.ts" } } }"#;
    let types = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let memory = "import type { QueueClient } from './types'\nexport class MemoryQueueClient implements QueueClient {\n  \
                  async add(name: string, data: object, options?: object): Promise<void> {}\n}\n";
    let main = "import type { QueueProvider } from '@acme/q/types'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files =
        [("packages/q/package.json", package), ("packages/q/src/types.ts", types), ("packages/q/src/memory.ts", memory), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A provider's method that returns a workspace class implementing the catalog's interface:
/// the interface's sink covers the class's add (Rule 6.18).
#[test]
fn a_seam_returning_an_adapter_class_uses_its_interfaces_sink() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export class Adapter implements QueueClient {\n  async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): Adapter\n}\n";
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// An adapter class implementing an interface a barrel imports and exports again is found by
/// the interface's sink: the import is followed to the declaration (Rule 6.18).
#[test]
fn an_adapter_of_an_interface_a_barrel_imports_and_exports_uses_its_sink() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let types = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n";
    let index = "import type { QueueClient } from './types'\nexport type { QueueClient }\n";
    let main = "import type { QueueClient } from '@acme/q'\nclass Mem implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                export async function main() {\n  const q = new Mem('mail')\n  await q.add('x', {}, { repeat: 1 })\n}\n";
    let files =
        [("packages/q/package.json", package), ("packages/q/src/types.ts", types), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
    // Behind the entry's `export * from './barrel'` too: the barrel declares nothing, but imports it.
    let files = [
        ("packages/q/package.json", package),
        ("packages/q/src/types.ts", types),
        ("packages/q/src/barrel.ts", index),
        ("packages/q/src/index.ts", "export * from './barrel'\n"),
        ("main.ts", main),
    ];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// An adapter implementing an interface that extends the catalog's (`ExtendedClient extends
/// QueueClient`) is a client of the catalog's interface too (Rule 6.18).
#[test]
fn an_adapter_of_an_interface_extending_the_catalogs_uses_its_sink() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface ExtendedClient extends QueueClient {}\n";
    let main = "import type { ExtendedClient } from '@acme/q'\nclass Mem implements ExtendedClient {\n  constructor(readonly name: string) {}\n  \
                async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                export async function main() {\n  const q = new Mem('mail')\n  await q.add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// An interface the package exports under another name (`export { Client as QueueClient }`)
/// is named for the catalog by that name: an adapter implementing it and a seam returning it
/// both use the `QueueClient.add` sink (Rule 1.20, 6.18).
#[test]
fn an_interface_exported_under_another_name_is_named_by_it() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let client =
        "interface Client {\n  add(name: string, data: object, options?: object): Promise<void>\n}\nexport { Client as QueueClient }\n";
    let adapter = "import type { QueueClient } from '@acme/q'\nclass Mem implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                   async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                   export async function main() {\n  const q = new Mem('mail')\n  await q.add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", client), ("main.ts", adapter)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
    let seam = format!("{client}export interface QueueProvider {{\n  createQueue(name: string): Client\n}}\n");
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", seam.as_str()), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// An interface the package's entry exports under its own name keeps it, though the entry or
/// another of its files also exports it under an alias (`export { QueueClient, QueueClient as
/// LegacyClient }`): the adapter still uses the `QueueClient.add` sink (Rule 6.18).
#[test]
fn an_interface_exported_under_its_own_name_and_an_alias_keeps_its_own() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let client = "interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n";
    let adapter = "import type { QueueClient } from '@acme/q'\nclass Mem implements QueueClient {\n  constructor(readonly name: string) {}\n  \
                   async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                   export async function main() {\n  const q = new Mem('mail')\n  await q.add('x', {}, { repeat: 1 })\n}\n";
    let both = format!("{client}export {{ QueueClient, QueueClient as LegacyClient }}\n");
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", both.as_str()), ("main.ts", adapter)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
    let types = format!("export {client}");
    let index = "export { QueueClient } from './types'\n";
    let legacy = "export { QueueClient as AnotherClient } from './types'\n";
    let files = [
        ("packages/q/package.json", package),
        ("packages/q/src/types.ts", types.as_str()),
        ("packages/q/src/index.ts", index),
        ("packages/q/src/legacy.ts", legacy),
        ("main.ts", adapter),
    ];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
    // Exported where it is declared (`export interface QueueClient`), or by the entry's
    // `export * from './types'`, it keeps its own name though another file aliases it.
    let legacy = "export { QueueClient as LegacyClient } from './index'\n";
    let files = [
        ("packages/q/package.json", package),
        ("packages/q/src/index.ts", types.as_str()),
        ("packages/q/src/legacy.ts", legacy),
        ("main.ts", adapter),
    ];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
    let legacy = "export { QueueClient as LegacyClient } from './types'\n";
    let files = [
        ("packages/q/package.json", package),
        ("packages/q/src/types.ts", types.as_str()),
        ("packages/q/src/index.ts", "export * from './types'\n"),
        ("packages/q/src/legacy.ts", legacy),
        ("main.ts", adapter),
    ];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A package with no root entry, only subpaths, keeps an interface's own name when a file of
/// it exports it so, though another file aliases it (`export { QueueClient as LegacyClient }`).
#[test]
fn a_subpath_only_package_keeps_an_interfaces_own_name_beside_an_alias() {
    let package = r#"{ "name": "@acme/q", "exports": { "./types": "./src/types.ts", "./legacy": "./src/legacy.ts" } }"#;
    let types = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let legacy = "export { QueueClient as LegacyClient } from './types'\n";
    let main = "import type { QueueProvider } from '@acme/q/types'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files =
        [("packages/q/package.json", package), ("packages/q/src/types.ts", types), ("packages/q/src/legacy.ts", legacy), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

#[test]
fn a_tagged_template_sink_goes_to_the_queue_its_value_names_from_its_own_line() {
    let src = [
        "import { Queue } from \"bullmq\";",
        "",
        "export function main(job: { id: string }) {",
        "  const q = new Queue(\"fallback\");",
        "  q.dispatch`${\"social-score\"} ${job}`;",
        "  console.log(",
        "    q.dispatch`${pick()} ${job}`,",
        "  );",
        "}",
        "",
        "function pick(): string {",
        "  return \"x\";",
        "}",
        "",
    ]
    .join("\n");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let sources = flowmap_core::Files::new(vec![("main.ts".into(), src)]);
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog().with(
        Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"dispatch\"\npayload = 1\ntarget_arg = 0\nactor = \"Queue\"\n").unwrap(),
    );
    let entry = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    // The interpolation a sink's `target_arg` picks names the queue; one that names nothing is
    // nowhere known, not the receiver's queue (Rule 6.14).
    let targets: Vec<Option<String>> = model.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    assert_eq!(targets, [Some("social-score".to_owned()), None], "{targets:#?}");
    // Each template is a call at its own line, alone or inside another call (Rule 6.9).
    let all = |b: &str| b.to_owned();
    assert_eq!(model.calls_between(&all, "main.ts#main", "actor:Queue"), ["main.ts:5", "main.ts:7"]);
}

#[test]
fn a_tag_tries_the_catalog_in_a_calls_order_sink_then_callback_then_actor() {
    // One key with two entries: a tag is what the same call would be (Rule 6.9).
    let src = [
        "import { client, pool } from \"db-sdk\";",
        "",
        "export function main(job: { id: string }) {",
        "  client.write(job);",
        "  client.write`${job}`;",
        "  pool.run(() => job.id);",
        "  pool.run`${() => job.id}`;",
        "}",
        "",
    ]
    .join("\n");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let sources = flowmap_core::Files::new(vec![("main.ts".into(), src)]);
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog().with(
        Catalog::parse(concat!(
            "[[sink]]\nmodule = \"db-sdk\"\nfunction = \"client.write\"\npayload = 0\nactor = \"Queue\"\n",
            "[[exchange]]\nmodule = \"db-sdk\"\nfunction = \"client.write\"\nactor = \"Store\"\n",
            "[[callback]]\nmodule = \"db-sdk\"\nfunction = \"pool.run\"\n",
            "[[exchange]]\nmodule = \"db-sdk\"\nfunction = \"pool.run\"\nactor = \"Store\"\n",
        ))
        .unwrap(),
    );
    let entry = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let all = |b: &str| b.to_owned();
    assert_eq!(model.calls_between(&all, "main.ts#main", "actor:Queue"), ["main.ts:4", "main.ts:5"]);
    assert!(model.calls_between(&all, "main.ts#main", "actor:Store").is_empty());
}

#[test]
fn queue_clients_made_alike_keep_their_own_queues_when_a_walk_is_reused() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/queue-names/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog()
        .with(Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"enqueue\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let targets: std::collections::BTreeSet<Option<String>> =
        analyze_model(&src, &e, &opts).unwrap().touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    assert_eq!(targets, [Some("alpha".to_owned()), Some("beta".to_owned())].into_iter().collect(), "{targets:?}");
}

#[test]
fn clients_naming_one_queue_keep_their_own_lines_when_a_walk_is_reused() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/queue-receivers/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog()
        .with(Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"enqueue\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    let targets: std::collections::BTreeSet<Option<String>> =
        analyze_model(&src, &e, &opts).unwrap().touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    let want = [Some("alpha".to_owned()), Some("beta".to_owned()), Some("gamma".to_owned())];
    assert_eq!(targets, want.into_iter().collect(), "{targets:?}");
}

/// The queues each job of `src` goes to, in order, with the `./queues` client's `add` as the sink.
fn queue_targets(dir: &str) -> Vec<Option<String>> {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system").join(dir).join("src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog().with(
        Catalog::parse("[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n")
            .unwrap_or_default(),
    );
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None, language: None };
    analyze_model(&src, &e, &opts)
        .map(|m| m.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect())
        .unwrap_or_default()
}

#[test]
fn a_reused_walk_names_the_queue_its_field_was_written_from() {
    assert_eq!(queue_targets("queue-rewritten"), [Some("alpha".to_owned())], "the third holder is alpha's");
}

#[test]
fn a_walk_is_not_reused_once_its_store_holds_another_queue() {
    assert_eq!(queue_targets("queue-held"), [Some("alpha".to_owned()), Some("beta".to_owned())]);
}

#[test]
fn a_walk_is_not_reused_once_its_store_holds_a_client_named_otherwise() {
    assert_eq!(queue_targets("queue-returned"), [Some("alpha".to_owned()), Some("beta".to_owned())]);
}

#[test]
fn a_reused_walk_sends_each_job_to_the_queue_it_had_then() {
    let alpha = Some("alpha".to_owned());
    let beta = Some("beta".to_owned());
    assert_eq!(queue_targets("queue-switched"), [alpha.clone(), beta.clone(), alpha, beta]);
}

/// A helper deep enough that its walk could be reused (Rule 5.1) still gives each queue it is
/// handed its own Scheduler use case (Rule 6.18).
#[test]
fn a_helper_adding_two_schedules_keeps_both_when_its_walk_could_be_reused() {
    let main = "import { Queue } from 'bullmq'\n\
                function every(q: Queue) {\n  return q.add('tick', {}, { repeat: { every: 1000 } })\n}\n\
                function c(q: Queue) {\n  return every(q)\n}\n\
                function b(q: Queue) {\n  return c(q)\n}\n\
                function a(q: Queue) {\n  return b(q)\n}\n\
                export async function main() {\n  await a(new Queue('alpha'))\n  await a(new Queue('beta'))\n}\n";
    let files = [("main.ts", main)];
    assert_eq!(scheduled_targets(&files, "", "main.ts:alpha:schedule"), [Some("alpha".to_owned())]);
    assert_eq!(scheduled_targets(&files, "", "main.ts:beta:schedule"), [Some("beta".to_owned())]);
}

/// A queue named by a dotted string keeps its whole name: `billing.digest` and `marketing.digest`
/// are two schedules, not one `digest` (Rule 6.18).
#[test]
fn dotted_queue_names_are_kept_whole() {
    let main = "import { Queue } from 'bullmq'\n\
                export async function main() {\n\
                \x20 await new Queue('billing.digest').add('tick', {}, { repeat: { every: 1000 } })\n\
                \x20 await new Queue('marketing.digest').add('tick', {}, { repeat: { every: 1000 } })\n}\n";
    let files = [("main.ts", main)];
    assert_eq!(scheduled_targets(&files, "", "main.ts:billing-digest:schedule"), [Some("billing-digest".to_owned())]);
    assert_eq!(scheduled_targets(&files, "", "main.ts:marketing-digest:schedule"), [Some("marketing-digest".to_owned())]);
}

/// A queue name loses every trailing `queue`: `digest-queue-queue` is `digest` wherever it is
/// read, as finding use cases names it, and naming it again changes nothing (Rule 6.18).
#[test]
fn a_queue_name_ending_in_queue_twice_is_named_once() {
    assert_eq!(flowmap_core::flow::kebab_name("digest-queue-queue"), "digest");
    assert_eq!(flowmap_core::flow::kebab_name(&flowmap_core::flow::kebab_name("digestQueueQueue")), "digest");
    let main = "import { Queue } from 'bullmq'\n\
                export async function main() {\n  await new Queue('digest-queue-queue').add('tick', {}, { repeat: { every: 1000 } })\n}\n";
    for k in ["queue", "jobs", "digest"] {
        eprintln!("{k}: {:?}", std::panic::catch_unwind(|| scheduled_targets(&[("main.ts", main)], "", &format!("main.ts:{k}:schedule"))));
    }
    assert_eq!(scheduled_targets(&[("main.ts", main)], "", "main.ts:digest:schedule"), [Some("digest".to_owned())]);
}

/// A sink's target given as a dotted string is named whole, as a stage's dotted `name` is (Rule 6.14).
#[test]
fn a_dotted_sink_target_is_named_whole() {
    let main = "export async function main(context: { dispatch(q: string, job: unknown): Promise<void> }) {\n\
                \x20 await context.dispatch('billing.digest', { id: 1 })\n}\n";
    let root = PathBuf::from("/project/src");
    let sources = flowmap_core::Files::new(vec![("main.ts".into(), main.into())]);
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::builtin_catalog().with(
        Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"dispatch\"\npayload = 1\ntarget_arg = 0\nactor = \"Queue\"\n").unwrap(),
    );
    let entry = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let targets: Vec<Option<String>> = model.touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    assert_eq!(targets, [Some("billing-digest".to_owned())]);
}

/// A chain that starts at an imported workspace function, `wrap(provider).createQueue(…)`, is
/// named by the type of what the function returns: the seam types the client, and its
/// repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_called_on_what_an_imported_function_returns_is_named_by_its_type() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let wrap = "import type { QueueProvider } from '@acme/q'\nexport function wrap(p: QueueProvider): QueueProvider {\n  return p\n}\n";
    let main = "import type { QueueProvider } from '@acme/q'\nimport { wrap } from './wrap'\n\
                export async function main(provider: QueueProvider) {\n  await wrap(provider).createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("wrap.ts", wrap), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A method a seam's interface inherits types what it returns: the client of an inherited
/// `createQueue` is the catalog's, and its repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_method_an_interface_inherits_types_its_result() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface BaseProvider {\n  createQueue(name: string): QueueClient\n}\n\
                 export interface QueueProvider extends BaseProvider {}\n";
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A seam method returning an alias of the catalog's interface types its result as the interface:
/// `type Client = QueueClient` is followed, and the repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_returning_an_alias_types_its_result() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 type Client = QueueClient\n\
                 export interface QueueProvider {\n  createQueue(name: string): Client\n}\n";
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A seam's interface exported under another name is found where it is declared: its
/// `createQueue` types the client, and the repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_exported_under_another_name_types_its_result() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let types = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface Provider {\n  createQueue(name: string): QueueClient\n}\n";
    let index = "export type { QueueClient, Provider as QueueProvider } from './types'\n";
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files =
        [("packages/q/package.json", package), ("packages/q/src/types.ts", types), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A parameter typed by a seam's interface hides an import of its name: its `createQueue` still
/// types the client, and the repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_on_a_parameter_hiding_an_import_types_its_result() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let main = "import type { QueueProvider } from '@acme/q'\nimport { provider } from './other'\n\
                export async function main(provider: QueueProvider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [
        ("packages/q/package.json", package),
        ("packages/q/src/index.ts", index),
        ("other.ts", "export const provider = {}\n"),
        ("main.ts", main),
    ];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A type imported under another name is named by its export, as the package declares it: the
/// seam still types the client, and its repeatable add is a schedule (Rule 1.20, 6.18).
#[test]
fn a_seam_typed_by_an_aliased_import_is_named_by_its_export() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let main = "import type { QueueProvider as Provider } from '@acme/q'\n\
                export async function main(provider: Provider) {\n  await provider.createQueue('mail').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A walk that made a schedule is not reused (Rule 5.1): a schedule is no effect a reuse gives
/// again, so the second client, made alike through the same calls, would lose its own (Rule 6.18).
#[test]
fn a_walk_that_made_a_schedule_is_not_reused() {
    let main = "import { Queue } from 'bullmq'\n\
                function w1(x: Queue, f: (q: Queue) => unknown): unknown { return w2(x, f) }\n\
                function w2(x: Queue, f: (q: Queue) => unknown): unknown { return w3(x, f) }\n\
                function w3(x: Queue, f: (q: Queue) => unknown): unknown { return w4(x, f) }\n\
                function w4(x: Queue, f: (q: Queue) => unknown): unknown { return f(x) }\n\
                function make(seed: string): Queue { return new Queue(seed) }\n\
                function every(q: Queue) { return q.add('tick', {}, { repeat: { every: 1000 } }) }\n\
                export async function main(seed: string) {\n  const alphaQueue = make(seed)\n  const betaQueue = make(seed)\n  \
                await w1(alphaQueue, every)\n  await w1(betaQueue, every)\n}\n";
    let files = [("main.ts", main)];
    assert_eq!(scheduled_targets(&files, "", "main.ts:alpha:schedule"), [Some("alpha".to_owned())]);
    assert_eq!(scheduled_targets(&files, "", "main.ts:beta:schedule"), [Some("beta".to_owned())]);
}

/// A class implementing two interfaces takes the sink the catalog lists first among them, as
/// finding use cases does: `B.add`, which repeats, before `A.add` (Rule 6.18).
#[test]
fn an_adapter_of_two_interfaces_takes_the_catalogs_first_sink() {
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface A {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface B {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n";
    let main = "import type { A, B } from '@acme/q'\nclass Mem implements A, B {\n  constructor(readonly name: string) {}\n  \
                async add(name: string, data: object, options?: object): Promise<void> {}\n}\n\
                export async function main() {\n  const q = new Mem('mail')\n  await q.add('x', {}, { repeat: 1 })\n}\n";
    let catalog = "[[sink]]\nmodule = \"@acme/q\"\nfunction = \"B.add\"\npayload = 1\nactor = \"Queue\"\nrepeat_arg = 2\n\n\
                   [[sink]]\nmodule = \"@acme/q\"\nfunction = \"A.add\"\npayload = 1\nactor = \"Queue\"\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", main)];
    assert_eq!(scheduled_targets(&files, catalog, "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// Only the keys an options object was written with say it repeats: one a helper returns
/// without `repeat`, read for one, is a one-off add, not part of the schedule (Rule 6.18).
#[test]
fn options_read_for_a_repeat_they_lack_do_not_repeat() {
    let main = "import { Queue } from 'bullmq'\n\
                function defaults() { return { jobId: 'x' } }\n\
                function enqueue(q: Queue, opts: { jobId: string, repeat?: object }) {\n  const { repeat } = opts\n  \
                return q.add('once', {}, opts)\n}\n\
                export async function main() {\n  const q = new Queue('mail')\n  \
                await q.add('tick', {}, { repeat: { every: 1000 } })\n  await enqueue(q, defaults())\n}\n";
    assert_eq!(scheduled_targets(&[("main.ts", main)], "", "main.ts:mail:schedule"), [Some("mail".to_owned())]);
}

/// A queue named by a string with spaces is named by it whole, in kebab case, as finding use
/// cases names it: by `new` and by a seam (Rule 6.18).
#[test]
fn a_queue_named_with_spaces_is_named_in_kebab_case() {
    let main = "import { Queue } from 'bullmq'\n\
                export async function main() {\n  await new Queue('daily digest').add('tick', {}, { repeat: { every: 1000 } })\n}\n";
    assert_eq!(scheduled_targets(&[("main.ts", main)], "", "main.ts:daily-digest:schedule"), [Some("daily-digest".to_owned())]);
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let index = "export interface QueueClient {\n  add(name: string, data: object, options?: object): Promise<void>\n}\n\
                 export interface QueueProvider {\n  createQueue(name: string): QueueClient\n}\n";
    let seam = "import type { QueueProvider } from '@acme/q'\nexport async function main(provider: QueueProvider) {\n  \
                await provider.createQueue('daily digest').add('x', {}, { repeat: 1 })\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", index), ("main.ts", seam)];
    assert_eq!(scheduled_targets(&files, QUEUE_SINK, "main.ts:daily-digest:schedule"), [Some("daily-digest".to_owned())]);
}

/// A schedule keeps the gap of an unresolved call that makes what its add is given, and only
/// that one: the setup's other gaps are not the schedule's. The payload stays unbalanced, and the
/// call's gap explains it (Rule 6.18, 9.3).
#[test]
fn a_schedule_keeps_the_gap_of_an_unresolved_call_its_add_is_given() {
    let main = "import { Queue } from 'bullmq'\n\
                export async function main(build: () => object, other: () => object) {\n  const q = new Queue('mail')\n  \
                other()\n  await q.add('tick', build(), { repeat: { every: 1000 } })\n}\n";
    let root = PathBuf::from("/project/src");
    let sources = flowmap_core::Files::new(vec![("main.ts".to_owned(), main.to_owned())]);
    let opts = Options::new(Tier::One, Level::Function);
    let e = Entry {
        entry: "main.ts#main".into(),
        actor: "Scheduler".into(),
        event: None,
        site: Some("main.ts:mail:schedule".into()),
        language: None,
    };
    let trace = flowmap_core::analyze_sources(&sources, &root, &e, &opts).unwrap().trace_at(Level::Function).to_string();
    let gaps: Vec<&str> = trace.lines().filter(|l| l.starts_with("gap ")).collect();
    assert_eq!(gaps, ["gap main.ts#main : unbalanced {_}", "gap main.ts#main : unresolved-call build main.ts:5"], "{trace}");
}

/// The trace of `main.ts#main` run by the Scheduler for `site`, one file at Tier 1.
fn schedule_trace(main: &str, site: &str) -> String {
    let root = PathBuf::from("/project/src");
    let sources = flowmap_core::Files::new(vec![("main.ts".to_owned(), main.to_owned())]);
    let opts = Options::new(Tier::One, Level::Function);
    let e = Entry { entry: "main.ts#main".into(), actor: "Scheduler".into(), event: None, site: Some(site.into()), language: None };
    flowmap_core::analyze_sources(&sources, &root, &e, &opts).unwrap().trace_at(Level::Function).to_string()
}

/// A request whose answer an add is given inside a nested literal is the schedule's: the
/// literal's group holds it as a member (Rule 6.18).
#[test]
fn a_schedule_keeps_a_request_its_add_is_given_inside_a_nested_literal() {
    let main = "import { Queue } from 'bullmq'\n\
                export async function main() {\n  const settings = await fetch('/settings')\n  await fetch('/health')\n  \
                const q = new Queue('digest')\n  await q.add('send', { data: { settings } }, { repeat: { every: 1000 } })\n}\n";
    let trace = schedule_trace(main, "main.ts:digest:schedule");
    assert!(trace.contains("-> actor:Server : {'/settings'} -> {settings}"), "{trace}");
    assert!(!trace.contains("'/health'"), "{trace}");
}

/// A schedule keeps the gap of a call through a field the walk cannot follow, when its result
/// is what the add is given (Rule 6.18, 9.4).
#[test]
fn a_schedule_keeps_the_gap_of_a_field_call_its_add_is_given() {
    let main = "import { Queue } from 'bullmq'\n\
                class Worker {\n  build: () => object\n  constructor(opts: { build: () => object }) { this.build = opts.build }\n  \
                async start() {\n    const q = new Queue('mail')\n    await q.add('tick', this.build(), { repeat: { every: 1000 } })\n  }\n}\n\
                export async function main(opts: { build: () => object }) {\n  const w = new Worker(opts)\n  await w.start()\n}\n";
    let trace = schedule_trace(main, "main.ts:mail:schedule");
    let gaps: Vec<&str> = trace.lines().filter(|l| l.starts_with("gap ")).collect();
    assert!(gaps.iter().any(|g| g.contains("dynamic-dispatch main.ts:7 this.build()")), "{trace}");
}

/// A typed field written with a made client keeps the name it was made for: `this.queue = new Queue("digest")`
/// is `digest`, not the field's own `queue`, so the schedule links to the stage (Rule 6.18).
#[test]
fn a_field_written_with_a_made_queue_is_named_by_it() {
    let main = "import { Queue } from 'bullmq'\n\
                class Jobs {\n  queue: Queue\n  constructor() {\n    this.queue = new Queue('digest')\n  }\n  \
                start() {\n    return this.queue.add('tick', {}, { repeat: { every: 1000 } })\n  }\n}\n\
                export async function main() {\n  const jobs = new Jobs()\n  await jobs.start()\n}\n";
    assert_eq!(scheduled_targets(&[("main.ts", main)], "", "main.ts:digest:schedule"), [Some("digest".to_owned())]);
}
