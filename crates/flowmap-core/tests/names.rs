//! Names given in the app (spec: Rule 2.11): found by a key that picks out one datum, held
//! on every line, and given back.

use flowmap_core::flow::{Names, valid_name};
use flowmap_core::{Entry, Level, Options, Tier, analyze_model};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/identity/names-from-the-app")
}

#[test]
fn a_rename_holds_on_every_line_and_can_be_given_back() {
    let entry = Entry::load(&dir().join("entry.json")).unwrap();
    let opts = Options::new(Tier::One, Level::Function);
    let mut model = analyze_model(&dir().join("src"), &entry, &opts).unwrap();
    let before = model.trace_at(Level::Function).to_string();
    assert!(before.contains("creates {result} from {id}"), "{before}");

    // The key is a box's own name for the datum, one no other datum shares.
    let (key, mut all) = model.name_key("result").unwrap();
    all.sort();
    assert_eq!(
        all,
        ["app.ts#onOpen=profile", "service.ts#fetchUser=result"]
    );
    assert!(all.contains(&key));

    let names = Names([(key.clone(), "userProfile".to_string())].into());
    model.rename(&names);
    let after = model.trace_at(Level::Function).to_string();
    assert!(after.contains("creates {userProfile} from {id}"), "{after}");
    assert!(after.contains("-> {userProfile}"), "{after}");
    assert!(!after.contains("{result}"), "{after}");
    assert_eq!(model.label_of(&key).as_deref(), Some("userProfile"));

    // The whole set is given each time: without the name, the code's name comes back.
    model.rename(&Names::default());
    assert_eq!(model.trace_at(Level::Function).to_string(), before);
}

#[test]
fn names_the_trace_cannot_hold_are_refused() {
    assert!(valid_name("profile"));
    assert!(valid_name("$el"));
    assert!(valid_name("input.patch"));
    assert!(valid_name("résumé"));
    for bad in [
        "",
        "two words",
        "1st",
        ".x",
        "a{b}",
        "a#2",
        "a=b",
        "a,b",
        &"x".repeat(65),
    ] {
        assert!(!valid_name(bad), "{bad:?}");
    }
    assert!(Names::parse("\"a.ts#f=x\" = \"two words\"").is_err());
    assert!(Names::parse("\"no-equals\" = \"x\"").is_err());
    assert_eq!(Names::parse("\"a.ts#f=x\" = \"y\"").unwrap().0.len(), 1);
}

#[test]
fn a_datum_one_site_makes_for_several_callers_is_renamed_as_one() {
    // OpenAIProvider.request makes `answer` for both commands: one label, renamed once.
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/exchanges/injected-clients");
    let entry = Entry::load(&dir.join("entry.json")).unwrap();
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog = flowmap_core::catalog::Catalog::builtin().with(
        flowmap_core::catalog::Catalog::parse(
            &std::fs::read_to_string(dir.join("catalog.toml")).unwrap(),
        )
        .unwrap(),
    );
    let mut model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let trace = model.trace_at(Level::Function).to_string();
    assert!(
        trace.contains("OpenAIProvider.request -> actor:OpenAI : {prompt#2} -> {answer}"),
        "{trace}"
    );
    assert!(
        trace.contains("OpenAIProvider.request -> actor:OpenAI : {prompt#4} -> {answer#2}"),
        "{trace}"
    );
    // answer and answer#2 meet at the stage, so they stay apart; each is renamed alone.
    let (key, _) = model.name_key("answer").unwrap();
    model.rename(&Names([(key, "summary".to_string())].into()));
    let after = model.trace_at(Level::Function).to_string();
    assert!(after.contains("-> {answer, summary}"), "{after}");
}
