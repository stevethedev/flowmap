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
