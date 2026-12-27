//! A second language behind the language interface (design: Languages): each use case is analyzed by its own
//! language, and everything after the model (traces, the system view) is the same for all of them.

#![expect(clippy::unwrap_used, reason = "test helpers fail the test the same way the tests do")]

use flowmap_core::catalog::Catalog;
use flowmap_core::system::{Case, system};
use flowmap_core::{AnalyzeError, Entry, Files, Language, Languages, Level, Options, Tier, TypeScript, analyze_model, settings};
use flowmap_lang_toy::Toy;
use std::path::{Path, PathBuf};

fn both() -> Languages {
    Languages::new(vec![Box::new(TypeScript::default()), Box::new(Toy)])
}

fn entry(entry: &str, actor: &str) -> Entry {
    Entry { entry: entry.into(), actor: actor.into(), event: None, site: None, language: None }
}

/// The system fixture's TypeScript, which adds a job to the `delivery` queue, beside a toy stage that runs from it.
fn mixed_folder(name: &str) -> PathBuf {
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/system/project/src");
    let dir = std::env::temp_dir().join(format!("flowmap-languages-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["decide.ts", "deliver.ts", "queues.ts"] {
        std::fs::copy(from.join(f), dir.join(f)).unwrap();
    }
    std::fs::write(dir.join("stage.toy"), "fn handle job\n  runs-from delivery\n  make delivered from job\n  return delivered\n").unwrap();
    dir
}

fn queue_catalog() -> Catalog {
    flowmap_core::builtin_catalog()
        .with(Catalog::parse("[[sink]]\nmodule = \"./queues\"\nfunction = \"QueueClient.add\"\npayload = 1\nactor = \"Queue\"\n").unwrap())
}

fn trace(m: &flowmap_core::model::Model) -> String {
    m.trace_at(Level::Function).to_string()
}

#[test]
fn a_toy_use_case_is_traced_as_a_typescript_one_is() {
    // `exchanges/basic` in toy: the same lines, annotations and balance, from a frontend that is not TypeScript's.
    let files = Files::new(vec![
        ("app.toy".into(), "fn onSubmit name email\n  call cards.toy#makeCard name email\n  return card\n".into()),
        ("cards.toy".into(), "fn makeCard name email\n  make card from name email\n  return card\n".into()),
    ]);
    let opts = Options::new(Tier::One, Level::Function);
    let m = both().analyze_files(Path::new("/src"), &files, &entry("app.toy#onSubmit", "Host"), &settings(&opts)).unwrap();
    assert_eq!(
        trace(&m),
        "actor Host : entry app.toy#onSubmit\n\
         exchange actor:Host -> app.toy#onSubmit : {email, name} -> {card}\n\
         exchange app.toy#onSubmit -> cards.toy#makeCard : {email, name} -> {card}\n\
         annotate cards.toy#makeCard : creates {card} from {email, name}\n"
    );
}

#[test]
fn each_use_case_goes_to_its_own_language_and_comes_back_in_order() {
    let src = mixed_folder("many");
    let catalog = queue_catalog();
    let names = flowmap_core::flow::Names::default;
    let cases = vec![
        (entry("decide.ts#onDecide", "Client"), names()),
        (entry("stage.toy#handle", "Queue"), names()),
        (entry("deliver.ts#DeliveryStage.handle", "Queue"), names()),
    ];
    let many = both().analyze_many(&src, &cases, &catalog).unwrap();
    assert_eq!(many.len(), 3);
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    // The TypeScript cases read as they do alone, the toy one as the toy reads it.
    for i in [0, 2] {
        let alone = analyze_model(&src, &cases[i].0, &opts).unwrap();
        assert_eq!(trace(many[i].as_ref().unwrap()), trace(&alone), "{}", cases[i].0.entry);
    }
    let toy = trace(many[1].as_ref().unwrap());
    assert!(toy.contains("exchange actor:Queue -> stage.toy#handle : {job} -> {delivered}\n"), "{toy}");
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn the_system_view_joins_a_typescript_producer_to_a_toy_stage_by_their_queue() {
    let src = mixed_folder("system");
    let cases = vec![
        (entry("decide.ts#onDecide", "Client"), flowmap_core::flow::Names::default()),
        (entry("stage.toy#handle", "Queue"), flowmap_core::flow::Names::default()),
    ];
    let many = both().analyze_many(&src, &cases, &queue_catalog()).unwrap();
    let joined: Vec<Case> = ["decide", "stage"]
        .into_iter()
        .zip(many)
        .map(|(id, m)| Case { id: id.into(), title: id.into(), touches: m.unwrap().touches() })
        .collect();
    let v = system(&joined);
    let lines: Vec<String> = v.exchanges.iter().map(|x| format!("{} -> {}", x.asker, x.answerer)).collect();
    assert!(lines.contains(&"case:decide -> actor:Queue.delivery".to_owned()), "{lines:#?}");
    assert!(lines.contains(&"actor:Queue.delivery -> case:stage".to_owned()), "{lines:#?}");
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn a_use_case_names_its_language_or_its_entry_file_does() {
    let langs = both();
    assert_eq!(langs.of(&entry("app.ts#main", "Host")).unwrap().id(), "typescript");
    assert_eq!(langs.of(&entry("app.toy#main", "Host")).unwrap().id(), "toy");
    // A named language wins over the file's extension.
    let named = Entry { language: Some("toy".into()), ..entry("app.ts#main", "Host") };
    assert_eq!(langs.of(&named).unwrap().id(), "toy");
    // No language reads the file, or the one named is not here.
    assert!(matches!(langs.of(&entry("app.rb#main", "Host")), Err(AnalyzeError::NoLanguage(f)) if f == "app.rb"));
    let unknown = Entry { language: Some("cobol".into()), ..entry("app.ts#main", "Host") };
    assert!(matches!(langs.of(&unknown), Err(AnalyzeError::NoLanguage(l)) if l == "cobol"));
    // The toy is not one of Flowmap's own languages.
    assert!(Languages::default().of(&entry("app.toy#main", "Host")).is_err());
}

#[test]
fn a_case_no_language_reads_fails_on_its_own() {
    let src = mixed_folder("none");
    let cases = vec![
        (entry("app.rb#main", "Host"), flowmap_core::flow::Names::default()),
        (entry("stage.toy#handle", "Queue"), flowmap_core::flow::Names::default()),
    ];
    let many = both().analyze_many(&src, &cases, &queue_catalog()).unwrap();
    assert!(matches!(many[0], Err(AnalyzeError::NoLanguage(_))));
    assert!(trace(many[1].as_ref().unwrap()).contains("stage.toy#handle"));
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn suggestions_and_checks_come_from_every_language() {
    let src = mixed_folder("teach");
    let langs = both();
    let found = langs.suggest(&src, &queue_catalog()).unwrap();
    assert!(found.iter().any(|s| s.entry.entry == "stage.toy#handle" && s.entry.actor == "Queue"), "{found:#?}");
    assert!(found.iter().any(|s| s.entry.entry.starts_with("deliver.ts#")), "{found:#?}");
    let cases = vec![
        ("gone".to_owned(), entry("stage.toy#missing", "Queue")),
        ("decide".to_owned(), entry("decide.ts#onDecide", "Client")),
        ("stage".to_owned(), entry("stage.toy#handle", "Queue")),
        ("ruby".to_owned(), entry("jobs.rb#perform", "Queue")),
    ];
    let health = langs.check(&src, &cases, &queue_catalog()).unwrap();
    let ids: Vec<&str> = health.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["gone", "decide", "stage", "ruby"]);
    assert!(health[0].problem.is_some());
    // A use case no language reads is not skipped: it needs attention.
    assert_eq!(health[3].problem.as_deref(), Some("no language reads `jobs.rb`"), "{health:#?}");
    assert!(health[1].problem.is_none() && health[2].problem.is_none(), "{health:#?}");
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn files_are_read_for_every_language_once() {
    let src = mixed_folder("load");
    let files = both().load(&src).unwrap();
    let rels: Vec<&str> = files.as_slice().iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(rels, ["decide.ts", "deliver.ts", "queues.ts", "stage.toy"]);
    assert!(Toy.watches(&src.join("stage.toy")) && !Toy.watches(&src.join("decide.ts")));
    // A file in a folder its language does not enter is not read, from the folder or from a commit.
    let langs = both();
    assert!(langs.keeps("jobs/stage.toy"));
    assert!(!langs.keeps(".cache/stage.toy"));
    assert!(!langs.keeps("jobs/.cache/stage.toy"));
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn a_recursive_toy_function_stops_at_a_depth_limit_gap() {
    let files = Files::new(vec![("a.toy".into(), "fn again x\n  call a.toy#again x\n  return x\n".into())]);
    let opts = Options::new(Tier::One, Level::Function);
    let m = both().analyze_files(Path::new("/src"), &files, &entry("a.toy#again", "Host"), &settings(&opts)).unwrap();
    let t = trace(&m);
    assert!(t.contains("gap a.toy#again : depth-limit "), "{t}");
}

#[test]
fn the_typescript_call_with_a_kept_compiler_refuses_another_language() {
    let src = mixed_folder("with");
    let opts = Options::new(Tier::One, Level::Function);
    let cobol = Entry { language: Some("cobol".into()), ..entry("decide.ts#onDecide", "Client") };
    assert!(matches!(flowmap_core::analyze_with(&src, &cobol, &opts, None), Err(AnalyzeError::NoLanguage(l)) if l == "cobol"));
    let toy = Entry { language: Some("toy".into()), ..entry("decide.ts#onDecide", "Client") };
    assert!(matches!(flowmap_core::analyze_with(&src, &toy, &opts, None), Err(AnalyzeError::NoLanguage(l)) if l == "toy"));
    assert!(flowmap_core::analyze_with(&src, &entry("decide.ts#onDecide", "Client"), &opts, None).is_ok_and(|m| !trace(&m).is_empty()));
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn suggestion_ids_are_unique_across_languages() {
    let src = mixed_folder("ids");
    let langs = both();
    let ts_id = langs.suggest(&src, &queue_catalog()).unwrap().into_iter().find(|s| s.entry.entry.starts_with("deliver.ts#")).unwrap().id;
    // A toy stage whose suggestion takes the same id as a TypeScript one.
    std::fs::write(src.join("stage.toy"), format!("fn handle job\n  runs-from {ts_id}\n  return job\n")).unwrap();
    let found = langs.suggest(&src, &queue_catalog()).unwrap();
    let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    assert!(ids.contains(&ts_id.as_str()) && ids.contains(&format!("{ts_id}-2").as_str()), "{ids:?}");
    // A renumbered id never takes one a language already gave.
    std::fs::write(
        src.join("stage.toy"),
        format!("fn a job\n  runs-from {ts_id}-2\n  return job\nfn b job\n  runs-from {ts_id}\n  return job\n"),
    )
    .unwrap();
    let found = langs.suggest(&src, &queue_catalog()).unwrap();
    let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    // An id a language gave once keeps it, even when a repeat before it could have taken it.
    std::fs::write(
        src.join("stage.toy"),
        format!("fn a job\n  runs-from {ts_id}\n  return job\nfn b job\n  runs-from {ts_id}-2\n  return job\n"),
    )
    .unwrap();
    let found = langs.suggest(&src, &queue_catalog()).unwrap();
    let id_of = |f: &str| found.iter().find(|s| s.entry.entry.ends_with(f)).map(|s| s.id.clone()).unwrap();
    assert_eq!(id_of("#b"), format!("{ts_id}-2"));
    assert_eq!(id_of("#a"), format!("{ts_id}-3"));
    drop(std::fs::remove_dir_all(src));
}

#[test]
fn a_folder_goes_unwatched_only_when_every_language_skips_it() {
    // TypeScript skips `node_modules`; the toy language reads `.toy` files there, so the watcher must watch it.
    let ts_only = Languages::new(vec![Box::new(TypeScript::default())]);
    assert!(ts_only.skipped_dir("node_modules"));
    assert!(!both().skipped_dir("node_modules"));
    // Both skip hidden folders.
    assert!(both().skipped_dir(".git"));
}
