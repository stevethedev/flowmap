//! The system view joins use cases by the queues between them (design: System view).

use flowmap_core::catalog::Catalog;
use flowmap_core::system::{Case, system};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

#[test]
fn a_job_one_use_case_adds_reaches_the_stage_that_runs_it() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin().with(
        Catalog::parse(
            "[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n",
        )
        .unwrap(),
    );
    let case = |id: &str, entry: &str, actor: &str| {
        let e = Entry {
            entry: entry.into(),
            actor: actor.into(),
            event: None,
            site: None,
        };
        Case {
            id: id.into(),
            title: id.into(),
            touches: analyze_model(&src, &e, &opts).unwrap().touches(),
        }
    };
    let v = system(&[
        case("decide", "decide.ts#onDecide", "Client"),
        case("deliver", "deliver.ts#DeliveryStage.handle", "Queue"),
    ]);
    let lines: Vec<String> = v
        .exchanges
        .iter()
        .map(|x| format!("{} -> {}", x.asker, x.answerer))
        .collect();
    assert!(
        lines.contains(&"case:decide -> actor:Queue.delivery".to_string()),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&"actor:Queue.delivery -> case:deliver".to_string()),
        "{lines:#?}"
    );
}

#[test]
fn many_use_cases_from_one_parse_match_each_on_its_own() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let entries: Vec<Entry> = [
        ("decide.ts#onDecide", "Client"),
        ("deliver.ts#DeliveryStage.handle", "Queue"),
        ("decide.ts#onDecide", "Host"),
    ]
    .into_iter()
    .map(|(e, a)| Entry {
        entry: e.into(),
        actor: a.into(),
        event: None,
        site: None,
    })
    .collect();
    // Enough cases for several threads, each with its own parse.
    let cases: Vec<_> = (0..20)
        .map(|i| (entries[i % entries.len()].clone(), Default::default()))
        .collect();
    let opts = Options::new(Tier::One, Level::Function);
    let many = flowmap_core::analyze_many(&src, &cases, &opts.catalog).unwrap();
    assert_eq!(many.len(), cases.len());
    for ((e, _), m) in cases.iter().zip(many) {
        let alone = analyze_model(&src, e, &opts).unwrap();
        assert_eq!(
            m.unwrap().trace_at(Level::Function).to_string(),
            alone.trace_at(Level::Function).to_string(),
            "{}",
            e.entry
        );
    }
}

#[test]
fn a_stage_event_hands_its_job_to_the_queue_it_names() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin()
        .with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let src = dir.join("src");
    let case = |event: &str| {
        let e = Entry {
            entry: "main.ts#main".into(),
            actor: "Queue".into(),
            event: None,
            site: Some(format!("main.ts:{event}")),
        };
        Case {
            id: event.into(),
            title: event.into(),
            touches: analyze_model(&src, &e, &opts).unwrap().touches(),
        }
    };
    let v = system(&[
        case("social-ingestion-score:completed"),
        case("social-ingestion-filter:completed"),
        case("social-ingestion-deduplicate:failed"),
    ]);
    let lines: Vec<String> = v
        .exchanges
        .iter()
        .map(|x| format!("{} -> {}", x.asker, x.answerer))
        .collect();
    for want in [
        "actor:Queue.social-ingestion-score -> case:social-ingestion-score:completed",
        "case:social-ingestion-score:completed -> actor:Queue.social-ingestion-filter",
        "actor:Queue.social-ingestion-filter -> case:social-ingestion-filter:completed",
        "case:social-ingestion-filter:completed -> actor:Queue.social-ingestion-deduplicate",
        "actor:Queue.social-ingestion-deduplicate -> case:social-ingestion-deduplicate:failed",
    ] {
        assert!(lines.contains(&want.to_string()), "{want}\n{lines:#?}");
    }
}

#[test]
fn stage_events_with_one_setup_read_as_each_alone() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/stage-events");
    let catalog = Catalog::builtin()
        .with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = catalog.clone();
    let src = dir.join("src");
    let cases: Vec<_> = [
        "social-ingestion-score:completed",
        "social-ingestion-filter:completed",
        "social-ingestion-deduplicate:failed",
    ]
    .into_iter()
    .map(|ev| {
        (
            Entry {
                entry: "main.ts#main".into(),
                actor: "Queue".into(),
                event: None,
                site: Some(format!("main.ts:{ev}")),
            },
            Default::default(),
        )
    })
    .collect();
    let many = flowmap_core::analyze_many(&src, &cases, &catalog).unwrap();
    for ((e, _), m) in cases.iter().zip(many) {
        assert_eq!(
            m.unwrap().trace_at(Level::Function).to_string(),
            analyze_model(&src, e, &opts)
                .unwrap()
                .trace_at(Level::Function)
                .to_string(),
            "{:?}",
            e.site
        );
    }
}
