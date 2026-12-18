//! The system view joins use cases by the queues between them (design: System view).

use flowmap_core::catalog::Catalog;
use flowmap_core::system::{Case, system};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

#[test]
fn a_job_one_use_case_adds_reaches_the_stage_that_runs_it() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin()
        .with(Catalog::parse("[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let case = |id: &str, entry: &str, actor: &str| {
        let e = Entry { entry: entry.into(), actor: actor.into(), event: None, site: None };
        Case { id: id.into(), title: id.into(), touches: analyze_model(&src, &e, &opts).unwrap().touches() }
    };
    let v = system(&[case("decide", "decide.ts#onDecide", "Client"), case("deliver", "deliver.ts#DeliveryStage.handle", "Queue")]);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    assert!(lines.contains(&"case:decide -> actor:Queue.delivery".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"actor:Queue.delivery -> case:deliver".to_owned()), "{lines:#?}");
}

#[test]
fn many_use_cases_from_one_parse_match_each_on_its_own() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let entries: Vec<Entry> =
        [("decide.ts#onDecide", "Client"), ("deliver.ts#DeliveryStage.handle", "Queue"), ("decide.ts#onDecide", "Host")]
            .into_iter()
            .map(|(e, a)| Entry { entry: e.into(), actor: a.into(), event: None, site: None })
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
    let e = Entry { entry: "decide.ts#onDecide".into(), actor: "Client".into(), event: None, site: None };
    let cases: Vec<_> = (0..20).map(|_| (e.clone(), flowmap_core::flow::Names::default())).collect();
    let catalog = Catalog::builtin();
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
    opts.catalog = Catalog::builtin().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let case = |event: &str| {
        let e = Entry { entry: "main.ts#main".into(), actor: "Queue".into(), event: None, site: Some(format!("main.ts:{event}")) };
        Case { id: event.into(), title: event.into(), touches: analyze_model(&src, &e, &opts).unwrap().touches() }
    };
    let v = system(&[
        case("social-ingestion-score:completed"),
        case("social-ingestion-filter:completed"),
        case("social-ingestion-deduplicate:failed"),
    ]);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    for want in [
        "actor:Queue.social-ingestion-score -> case:social-ingestion-score:completed",
        "case:social-ingestion-score:completed -> actor:Queue.social-ingestion-filter",
        "actor:Queue.social-ingestion-filter -> case:social-ingestion-filter:completed",
        "case:social-ingestion-filter:completed -> actor:Queue.social-ingestion-deduplicate",
        "actor:Queue.social-ingestion-deduplicate -> case:social-ingestion-deduplicate:failed",
    ] {
        assert!(lines.contains(&want.to_owned()), "{want}\n{lines:#?}");
    }
}

#[test]
fn stage_events_with_one_setup_read_as_each_alone() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let catalog = Catalog::builtin().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = catalog.clone();
    let src = dir.join("src");
    let cases: Vec<_> = ["social-ingestion-score:completed", "social-ingestion-filter:completed", "social-ingestion-deduplicate:failed"]
        .into_iter()
        .map(|ev| {
            (
                Entry { entry: "main.ts#main".into(), actor: "Queue".into(), event: None, site: Some(format!("main.ts:{ev}")) },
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

#[test]
fn each_site_of_a_shared_setup_is_handed_on_as_it_finishes() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let catalog = Catalog::builtin().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let cases: Vec<_> = ["social-ingestion-score:completed", "social-ingestion-filter:completed", "social-ingestion-deduplicate:failed"]
        .into_iter()
        .map(|ev| {
            (
                Entry { entry: "main.ts#main".into(), actor: "Queue".into(), event: None, site: Some(format!("main.ts:{ev}")) },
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
    let sources = flowmap_core::Sources::from_files(&root, vec![("main.ts".into(), src)]);
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin().with(
        Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"dispatch\"\npayload = 1\ntarget_arg = 0\nactor = \"Queue\"\n").unwrap(),
    );
    let entry = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None };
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
    let sources = flowmap_core::Sources::from_files(&root, vec![("main.ts".into(), src)]);
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin().with(
        Catalog::parse(concat!(
            "[[sink]]\nmodule = \"db-sdk\"\nfunction = \"client.write\"\npayload = 0\nactor = \"Queue\"\n",
            "[[exchange]]\nmodule = \"db-sdk\"\nfunction = \"client.write\"\nactor = \"Store\"\n",
            "[[callback]]\nmodule = \"db-sdk\"\nfunction = \"pool.run\"\n",
            "[[exchange]]\nmodule = \"db-sdk\"\nfunction = \"pool.run\"\nactor = \"Store\"\n",
        ))
        .unwrap(),
    );
    let entry = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let all = |b: &str| b.to_owned();
    assert_eq!(model.calls_between(&all, "main.ts#main", "actor:Queue"), ["main.ts:4", "main.ts:5"]);
    assert!(model.calls_between(&all, "main.ts#main", "actor:Store").is_empty());
}

#[test]
fn queue_clients_made_alike_keep_their_own_queues_when_a_walk_is_reused() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/queue-names/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin()
        .with(Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"enqueue\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None };
    let targets: std::collections::BTreeSet<Option<String>> =
        analyze_model(&src, &e, &opts).unwrap().touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    assert_eq!(targets, [Some("alpha".to_owned()), Some("beta".to_owned())].into_iter().collect(), "{targets:?}");
}

#[test]
fn clients_naming_one_queue_keep_their_own_lines_when_a_walk_is_reused() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/queue-receivers/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin()
        .with(Catalog::parse("[[sink]]\nmodule = \"*\"\nfunction = \"enqueue\"\npayload = 1\nactor = \"Queue\"\n").unwrap());
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None };
    let targets: std::collections::BTreeSet<Option<String>> =
        analyze_model(&src, &e, &opts).unwrap().touches().into_iter().filter(|t| t.actor == "Queue").map(|t| t.target).collect();
    let want = [Some("alpha".to_owned()), Some("beta".to_owned()), Some("gamma".to_owned())];
    assert_eq!(targets, want.into_iter().collect(), "{targets:?}");
}

/// The queues each job of `src` goes to, in order, with the `./queues` client's `add` as the sink.
fn queue_targets(dir: &str) -> Vec<Option<String>> {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system").join(dir).join("src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin().with(
        Catalog::parse("[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n")
            .unwrap_or_default(),
    );
    let e = Entry { entry: "main.ts#main".into(), actor: "User".into(), event: None, site: None };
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
