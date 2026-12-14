//! Calls that leave the workspace and that no catalog entry covers (design: Teaching Flowmap).

use flowmap_core::catalog::Catalog;
use flowmap_core::unknown::{Key, group};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

fn key(module: &str, function: &str) -> Key {
    Key { module: module.into(), function: function.into() }
}

#[test]
fn outside_calls_no_entry_covers_are_listed_with_their_keys() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let mut opts = Options::new(Tier::One, Level::Function);
    let project = Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap();
    opts.catalog = Catalog::builtin().with(project);
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .map(|u| {
            let keys: Vec<String> = u.keys.iter().map(|k| format!("{} {}", k.module, k.function)).collect();
            format!("{} | {} | {}", u.site, u.box_id, keys.join(", "))
        })
        .collect();
    assert_eq!(
        rows,
        [
            "stage.ts:18 | stage.ts#SummaryStage.handle | openai OpenAI.responses.create, openai OpenAI.responses.*, openai OpenAI.*.*",
            "stage.ts:19 | stage.ts#SummaryStage.handle | lodash-es kebabCase",
            "stage.ts:20 | stage.ts#SummaryStage.handle | mime-types lookup",
        ],
        "{rows:#?}"
    );

    // The call as written, its arguments apart, so a person can point at one.
    let openai = &model.unknown_calls()[0];
    assert_eq!(openai.callee, "this.#client.responses.create");
    assert_eq!(openai.args, ["{ input: job.title }"]);

    // Across use cases, a call is one row per exact key, and each candidate key says how
    // many call sites an entry with it would match.
    let groups = group(&[&model, &model]);
    let openai = groups.iter().find(|g| g.key == key("openai", "OpenAI.responses.create")).unwrap();
    assert_eq!(openai.sites, ["stage.ts:18"]);
    assert_eq!(openai.use_cases, 2);
    let counts: Vec<(String, usize)> = openai.keys.iter().map(|(k, n)| (k.function.clone(), *n)).collect();
    assert_eq!(counts, [("OpenAI.responses.create".into(), 1), ("OpenAI.responses.*".into(), 1), ("OpenAI.*.*".into(), 1)]);
}

#[test]
fn a_dismissed_call_is_listed_without_its_entry() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let model = analyze_model(&dir.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let keys: Vec<Key> = model.unknown_calls().iter().map(|u| u.keys[0].clone()).collect();
    assert!(keys.contains(&key("slugify-lite", "slugify")), "{keys:?}");
}

#[test]
fn the_catalog_entries_a_run_applies_are_listed_with_their_sites() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let mut opts = Options::new(Tier::One, Level::Function);
    let taught = Catalog::parse(
        "[[exchange]]\nmodule = \"openai\"\nfunction = \"OpenAI.*.*\"\nactor = \"OpenAI\"\n\n\
         [[ignore]]\nmodule = \"slugify-lite\"\nfunction = \"slugify\"\n\n\
         [[fluent]]\nmodule = \"nothing-calls-this\"\nfunction = \"A.b\"\n",
    )
    .unwrap();
    opts.catalog = Catalog::builtin().with(taught);
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let rows: Vec<String> =
        model.catalog_hits().iter().map(|h| format!("{} {} {} | {} | {}", h.kind, h.module, h.function, h.site, h.box_id)).collect();
    assert_eq!(
        rows,
        [
            "exchange openai OpenAI.*.* | stage.ts:18 | stage.ts#SummaryStage.handle",
            "ignore slugify-lite slugify | stage.ts:21 | stage.ts#SummaryStage.handle",
        ],
        "{rows:#?}"
    );
}

#[test]
fn a_call_an_entry_point_names_is_known_not_listed() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let mut opts = Options::new(Tier::One, Level::Function);
    let point = "[[entry_point]]\nform = \"call\"\nmodule = \"lodash-es\"\nfunction = \"kebabCase\"\nhandler = 0\nactor = \"Queue\"\n";
    opts.catalog = Catalog::builtin().with(Catalog::parse(point).unwrap());
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let sites: Vec<&str> = model.unknown_calls().iter().map(|u| u.site.as_str()).collect();
    assert!(!sites.contains(&"stage.ts:19"), "{sites:?}");
    assert!(sites.contains(&"stage.ts:18"), "{sites:?}");
}

/// A call through a workspace interface that nothing in the code implements runs nothing:
/// it is listed as unknown, named by package and type as the catalog names it, until an
/// entry covers it (design: Teaching Flowmap).
#[test]
fn calls_through_a_workspace_interface_with_no_implementation_are_listed() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/crm-delivery");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let plain = analyze_model(&dir.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let rows: Vec<String> = plain
        .unknown_calls()
        .iter()
        .map(|u| {
            let keys: Vec<String> = u.keys.iter().map(|k| format!("{} {}", k.module, k.function)).collect();
            format!("{} | {} | {} | {}", u.site, u.box_id, u.callee, keys.join(", "))
        })
        .collect();
    assert_eq!(
        rows,
        ["packages/crm/src/index.ts:16 | packages/crm/src/index.ts#CreateDealCommand.invoke | providers.hubspot.createDeal | \
             @acme/crm Providers.hubspot.createDeal, @acme/crm Providers.hubspot.*, @acme/crm Providers.*.*"],
        "{rows:#?}"
    );
    // The project's entry covers it, so it is no longer unknown.
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = Catalog::builtin().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let taught = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    assert!(taught.unknown_calls().is_empty(), "{:?}", taught.unknown_calls());
}
