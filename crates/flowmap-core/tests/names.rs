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
