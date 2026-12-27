//! Calls that leave the workspace and that no catalog entry covers (design: Teaching Flowmap).

#![expect(clippy::unwrap_used, reason = "test helpers fail the test the same way the tests do")]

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
    opts.catalog = flowmap_core::builtin_catalog().with(project);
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
            "stage.ts:25 | stage.ts#SummaryStage.handle | openai OpenAI.responses.create, openai OpenAI.responses.*, openai OpenAI.*.*",
            "stage.ts:26 | stage.ts#SummaryStage.handle | lodash-es kebabCase",
            "stage.ts:27 | stage.ts#SummaryStage.handle | mime-types lookup",
            // A method of a named import keeps the export's name; a default import is the module.
            "stage.ts:29 | stage.ts#SummaryStage.handle | http-sdk client.fetch, http-sdk client.*",
            "stage.ts:30 | stage.ts#SummaryStage.handle | rest-api get",
            // A tagged template is a call (Rule 6.9).
            "stage.ts:31 | stage.ts#SummaryStage.handle | sql-tag sql",
            // An instance `new` made of an imported class: the export's name, a default export by its local name.
            "stage.ts:32 | stage.ts#SummaryStage.handle | store-sdk Store.get, store-sdk Store.*",
            "stage.ts:34 | stage.ts#SummaryStage.handle | cache-sdk Cache.read, cache-sdk Cache.*",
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
    assert_eq!(openai.sites, ["stage.ts:25"]);
    assert_eq!(openai.use_cases, 2);
    let counts: Vec<(String, usize)> = openai.keys.iter().map(|(k, n)| (k.function.clone(), *n)).collect();
    assert_eq!(counts, [("OpenAI.responses.create".into(), 1), ("OpenAI.responses.*".into(), 1), ("OpenAI.*.*".into(), 1)]);
}

#[test]
fn a_dismissed_call_is_listed_without_its_entry() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let model = analyze_model(&dir.join("src"), &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let keys: Vec<Key> = model.unknown_calls().iter().filter_map(|u| u.keys.first().cloned()).collect();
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
         [[fluent]]\nmodule = \"nothing-calls-this\"\nfunction = \"A.b\"\n\n\
         [[fluent]]\nmodule = \"rest-api\"\nfunction = \"get\"\n\n\
         [[sink]]\nmodule = \"sql-tag\"\nfunction = \"sql\"\npayload = 0\nactor = \"Database\"\n",
    )
    .unwrap();
    opts.catalog = flowmap_core::builtin_catalog().with(taught);
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let rows: Vec<String> =
        model.catalog_hits().iter().map(|h| format!("{} {} {} | {} | {}", h.kind, h.module, h.function, h.site, h.box_id)).collect();
    assert_eq!(
        rows,
        [
            "exchange openai OpenAI.*.* | stage.ts:25 | stage.ts#SummaryStage.handle",
            "ignore slugify-lite slugify | stage.ts:28 | stage.ts#SummaryStage.handle",
            "fluent rest-api get | stage.ts:30 | stage.ts#SummaryStage.handle",
            "sink sql-tag sql | stage.ts:31 | stage.ts#SummaryStage.handle",
        ],
        "{rows:#?}"
    );
}

#[test]
fn a_call_an_entry_point_names_handed_no_function_is_still_listed() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unknown/project");
    let entry = Entry::load(&dir.join("use-case.json")).unwrap();
    let mut opts = Options::new(Tier::One, Level::Function);
    let point = "[[entry_point]]\nform = \"call\"\nmodule = \"lodash-es\"\nfunction = \"kebabCase\"\nhandler = 0\nactor = \"Queue\"\n";
    opts.catalog = flowmap_core::builtin_catalog().with(Catalog::parse(point).unwrap());
    let model = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let sites: Vec<&str> = model.unknown_calls().iter().map(|u| u.site.as_str()).collect();
    // `kebabCase(job.title)` is handed no function, so it registers nothing and stays listed.
    assert!(sites.contains(&"stage.ts:26"), "{sites:?}");
    assert!(sites.contains(&"stage.ts:25"), "{sites:?}");
}

#[test]
fn a_call_an_entry_point_names_is_listed_unless_it_is_handed_a_function() {
    let rows = unknown_in(
        "pg-query",
        &[(
            "src/main.ts",
            "import { Client } from \"pg\";\n\nexport function run(db: Client, sql: string) {\n  return db.query(sql);\n}\n",
        )],
    );
    assert_eq!(rows, ["pg Client.query"]);
    let rows = unknown_in(
        "cron-handed",
        &[("src/main.ts", "import cron from \"node-cron\";\n\nexport function run() {\n  cron.schedule(\"* * * * *\", () => {});\n}\n")],
    );
    assert!(rows.is_empty(), "{rows:?}");
}

/// The unknown calls of `run` in `src/main.ts` of a project made of `files`, at Tier 1 with the
/// built-in catalog.
fn unknown_in(name: &str, files: &[(&str, &str)]) -> Vec<String> {
    unknown_with(name, files, "")
}

/// As `unknown_in`, with `catalog` (TOML) beside the built-in catalog.
fn unknown_with(name: &str, files: &[(&str, &str)], catalog: &str) -> Vec<String> {
    walk_with(name, files, catalog).0
}

/// The unknown calls, and the actors asked (`actor function`), of `run` in `main.ts`.
fn walk_with(name: &str, files: &[(&str, &str)], catalog: &str) -> (Vec<String>, Vec<String>) {
    let model = model_with(name, files, catalog);
    let rows = model.unknown_calls().iter().filter_map(|u| u.keys.first()).map(|k| format!("{} {}", k.module, k.function)).collect();
    let asked =
        model.touches().iter().filter(|t| !t.from_actor).map(|t| format!("{} {}", t.actor, t.function.as_deref().unwrap_or(""))).collect();
    (rows, asked)
}

/// The catalog entries the same run applies, as `kind module function | site`.
fn hits_with(name: &str, files: &[(&str, &str)], catalog: &str) -> Vec<String> {
    model_with(name, files, catalog).catalog_hits().iter().map(|h| format!("{} {} {} | {}", h.kind, h.module, h.function, h.site)).collect()
}

fn model_with(name: &str, files: &[(&str, &str)], catalog: &str) -> flowmap_core::flow::Model {
    let root = std::env::temp_dir().join(format!("flowmap-unknown-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
    }
    let entry_file = root.join("use-case.json");
    std::fs::write(&entry_file, r#"{ "entry": "main.ts#run", "actor": "Queue" }"#).unwrap();
    let entry = Entry::load(&entry_file).unwrap();
    let opts = Options {
        catalog: flowmap_core::builtin_catalog().with(Catalog::parse(catalog).unwrap()),
        ..Options::new(Tier::One, Level::Function)
    };
    let model = analyze_model(&root.join("src"), &entry, &opts).unwrap();
    drop(std::fs::remove_dir_all(&root));
    model
}

#[test]
fn a_workspace_package_whose_entry_is_missing_is_not_an_outside_call() {
    let rows = unknown_in(
        "missing-main",
        &[
            ("src/package.json", r#"{ "name": "app" }"#),
            ("src/packages/llm/package.json", r#"{ "name": "@acme/llm", "main": "./gone/index.js" }"#),
            ("src/main.ts", "import { send } from \"@acme/llm\";\n\nexport function run(text: string) {\n  return send(text);\n}\n"),
        ],
    );
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn a_catalog_callback_that_gives_nothing_back_is_covered() {
    let rows = unknown_in(
        "callback",
        &[(
            "src/main.ts",
            "import { PrismaClient } from \"@prisma/client\";\n\n\
             export async function run(prisma: PrismaClient) {\n  await prisma.$transaction(async () => {});\n}\n",
        )],
    );
    assert!(rows.is_empty(), "{rows:?}");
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
        ["packages/crm/src/index.ts:16 | packages/crm/src/index.ts#CreateDealCommand.invoke | providers.crm.createDeal | \
             @acme/crm Providers.crm.createDeal, @acme/crm Providers.crm.*, @acme/crm Providers.*.*"],
        "{rows:#?}"
    );
    // The project's entry covers it, so it is no longer unknown.
    let mut opts = Options::new(Tier::One, Level::Function);
    opts.catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let taught = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    assert!(taught.unknown_calls().is_empty(), "{:?}", taught.unknown_calls());
}

/// A method a workspace package's interface declares and nothing runs is listed, named by the
/// package, though the package exports only subpaths (Rule 1.20).
#[test]
fn a_seam_of_a_package_with_only_subpath_exports_is_listed() {
    let root = PathBuf::from("/project/src");
    let package = r#"{ "name": "@acme/q", "exports": { "./types": { "types": "./dist/types.d.ts" } } }"#;
    let types = "export interface QueueProvider {\n  createQueue(name: string): void\n}\n";
    let main = "import type { QueueProvider } from '@acme/q/types'\n\
                export async function main(provider: QueueProvider) {\n  provider.createQueue('mail')\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/types.ts", types), ("main.ts", main)];
    let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
    let e = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &e, &Options::new(Tier::One, Level::Function)).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .map(|u| format!("{} | {}", u.site, u.keys.first().map(|k| format!("{} {}", k.module, k.function)).unwrap_or_default()))
        .collect();
    assert_eq!(rows, ["main.ts:3 | @acme/q QueueProvider.createQueue"], "{rows:#?}");
}

/// A seam's type imported under another name is named by its export, as the package declares
/// it, so the call is still listed (Rule 1.20).
#[test]
fn a_seam_typed_by_an_aliased_import_is_listed_by_its_exported_name() {
    let root = PathBuf::from("/project/src");
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let types = "export interface QueueProvider {\n  createQueue(name: string): void\n}\n";
    let main = "import type { QueueProvider as Provider } from '@acme/q'\n\
                export async function main(provider: Provider) {\n  provider.createQueue('mail')\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", types), ("main.ts", main)];
    let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
    let e = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &e, &Options::new(Tier::One, Level::Function)).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .map(|u| format!("{} | {}", u.site, u.keys.first().map(|k| format!("{} {}", k.module, k.function)).unwrap_or_default()))
        .collect();
    assert_eq!(rows, ["main.ts:3 | @acme/q QueueProvider.createQueue"], "{rows:#?}");
}

/// A method a seam's interface inherits (`QueueProvider extends BaseProvider`) is declared by it
/// too: the call is listed by the interface it is called on, and interfaces that extend each
/// other end the lookup (Rule 1.20).
#[test]
fn a_seam_method_an_interface_inherits_is_listed() {
    let root = PathBuf::from("/project/src");
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let types = "export interface BaseProvider {\n  createQueue(name: string): void\n}\n\
                 export interface QueueProvider extends BaseProvider {\n  close(): void\n}\n\
                 export interface A extends B {}\nexport interface B extends A {}\n";
    let main = "import type { QueueProvider, A } from '@acme/q'\n\
                export async function main(provider: QueueProvider, a: A) {\n  provider.createQueue('mail')\n  a.missing()\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", types), ("main.ts", main)];
    let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
    let e = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &e, &Options::new(Tier::One, Level::Function)).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .map(|u| format!("{} | {}", u.site, u.keys.first().map(|k| format!("{} {}", k.module, k.function)).unwrap_or_default()))
        .collect();
    assert_eq!(rows, ["main.ts:3 | @acme/q QueueProvider.createQueue"], "{rows:#?}");
}

/// A seam's interface exported under another name (`export type { Provider as QueueProvider }`,
/// re-exported so from `./types`, or imported from there and exported so) is found where it is
/// declared, and the call is listed by the public name, the catalog's (Rule 1.20).
#[test]
fn a_seam_exported_under_another_name_is_listed_by_its_public_name() {
    let root = PathBuf::from("/project/src");
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let provider = "interface Provider {\n  createQueue(name: string): void\n}\n";
    let main = "import type { QueueProvider } from '@acme/q'\n\
                export async function main(provider: QueueProvider) {\n  provider.createQueue('mail')\n}\n";
    let local = format!("{provider}export type {{ Provider as QueueProvider }}\n");
    let types = format!("export {provider}");
    let layouts: [Vec<(&str, &str)>; 3] = [
        vec![("packages/q/package.json", package), ("packages/q/src/index.ts", &local), ("main.ts", main)],
        vec![
            ("packages/q/package.json", package),
            ("packages/q/src/types.ts", &types),
            ("packages/q/src/index.ts", "export type { Provider as QueueProvider } from './types'\n"),
            ("main.ts", main),
        ],
        vec![
            ("packages/q/package.json", package),
            ("packages/q/src/types.ts", &types),
            ("packages/q/src/index.ts", "import type { Provider } from './types'\nexport type { Provider as QueueProvider }\n"),
            ("main.ts", main),
        ],
    ];
    for files in layouts {
        let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
        let e = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
        let model = flowmap_core::analyze_sources(&sources, &root, &e, &Options::new(Tier::One, Level::Function)).unwrap();
        let rows: Vec<String> = model
            .unknown_calls()
            .iter()
            .map(|u| format!("{} | {}", u.site, u.keys.first().map(|k| format!("{} {}", k.module, k.function)).unwrap_or_default()))
            .collect();
        assert_eq!(rows, ["main.ts:3 | @acme/q QueueProvider.createQueue"], "{files:?}");
    }
}

/// A parameter typed by a seam's interface hides an import of its name: the call is the
/// interface's, and listed (Rule 1.20).
#[test]
fn a_seam_on_a_parameter_hiding_an_import_is_listed() {
    let root = PathBuf::from("/project/src");
    let package = r#"{ "name": "@acme/q", "main": "dist/index.js" }"#;
    let types = "export interface QueueProvider {\n  createQueue(name: string): void\n}\n";
    let other = "export const provider = {}\n";
    let main = "import type { QueueProvider } from '@acme/q'\nimport { provider } from './other'\n\
                export async function main(provider: QueueProvider) {\n  provider.createQueue('mail')\n}\n";
    let files = [("packages/q/package.json", package), ("packages/q/src/index.ts", types), ("other.ts", other), ("main.ts", main)];
    let sources = flowmap_core::Files::new(files.iter().map(|(r, t)| ((*r).to_owned(), (*t).to_owned())).collect());
    let e = Entry { entry: "main.ts#main".into(), actor: "Host".into(), event: None, site: None, language: None };
    let model = flowmap_core::analyze_sources(&sources, &root, &e, &Options::new(Tier::One, Level::Function)).unwrap();
    let rows: Vec<String> = model
        .unknown_calls()
        .iter()
        .map(|u| format!("{} | {}", u.site, u.keys.first().map(|k| format!("{} {}", k.module, k.function)).unwrap_or_default()))
        .collect();
    assert_eq!(rows, ["main.ts:4 | @acme/q QueueProvider.createQueue"], "{rows:#?}");
}

#[test]
fn a_call_is_known_only_by_the_first_entry_point_it_matches() {
    // The built-in `*.query` (handler 0) comes before the project's `client.query` (handler 1),
    // as discovery reads them: argument 0 is no function, so the call registers nothing.
    let point = "[[entry_point]]\nform = \"call\"\nmodule = \"sdk\"\nfunction = \"client.query\"\nhandler = 1\nactor = \"Queue\"\n";
    let rows = unknown_with(
        "first-entry",
        &[("src/main.ts", "import api from \"sdk\";\n\nexport function run(sql: string) {\n  api.client.query(sql, () => {});\n}\n")],
        point,
    );
    assert_eq!(rows, ["sdk client.query"]);
}

#[test]
fn a_named_node_schedule_job_is_known_by_its_later_handler() {
    // `scheduleJob(name, spec, fn)`: the built-in lists arguments 1 and 2, and 2 is the job.
    let rows = unknown_in(
        "named-schedule",
        &[(
            "src/main.ts",
            "import schedule from \"node-schedule\";\n\nexport function run() {\n  schedule.scheduleJob(\"digest\", \"0 9 * * *\", () => {});\n}\n",
        )],
    );
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn a_spread_before_an_entry_points_handler_leaves_the_call_listed() {
    // Which argument is node-cron's job is not known past `...when`.
    let rows = unknown_in(
        "spread",
        &[(
            "src/main.ts",
            "import cron from \"node-cron\";\n\nexport function run(when: string[]) {\n  cron.schedule(...when, () => {}, () => {});\n}\n",
        )],
    );
    assert_eq!(rows, ["node-cron schedule"]);
}

#[test]
fn a_tag_a_fluent_entry_covers_is_not_listed() {
    let rows = unknown_with(
        "fluent-tag",
        &[("src/main.ts", "import { db } from \"db-sdk\";\n\nexport function run(id: string) {\n  return db.sql`SELECT ${id}`;\n}\n")],
        "[[fluent]]\nmodule = \"db-sdk\"\nfunction = \"db.sql\"\n",
    );
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn a_tag_a_callback_entry_covers_runs_its_functions_and_is_not_listed() {
    // The function among the substitutions runs: the call inside it is what is left to list.
    let rows = unknown_with(
        "callback-tag",
        &[(
            "src/main.ts",
            "import styled from \"styled-lite\";\nimport { kebabCase } from \"lodash-es\";\n\n\
             export function run() {\n  return styled.div`color: ${(p: { c: string }) => kebabCase(p.c)}`;\n}\n",
        )],
        "[[callback]]\nmodule = \"styled-lite\"\nfunction = \"div\"\n",
    );
    assert_eq!(rows, ["lodash-es kebabCase"]);
}

#[test]
fn a_tag_a_fluent_entry_covers_is_recorded_by_the_entry_s_own_key() {
    let hits = hits_with(
        "fluent-tag-hit",
        &[("src/main.ts", "import { db } from \"db-sdk\";\n\nexport function run(id: string) {\n  return db.sql`SELECT ${id}`;\n}\n")],
        "[[fluent]]\nmodule = \"db-sdk\"\nfunction = \"db.*\"\n",
    );
    assert_eq!(hits, ["fluent db-sdk db.* | main.ts:4"]);
}

#[test]
fn a_tag_a_callback_entry_covers_is_recorded() {
    let hits = hits_with(
        "callback-tag-hit",
        &[(
            "src/main.ts",
            "import styled from \"styled-lite\";\n\nexport function run() {\n  return styled.div`color: ${(p: { c: string }) => p.c}`;\n}\n",
        )],
        "[[callback]]\nmodule = \"styled-lite\"\nfunction = \"div\"\n",
    );
    assert_eq!(hits, ["callback styled-lite div | main.ts:4"]);
}

#[test]
fn a_method_an_exchange_entry_covers_by_type_asks_its_actor() {
    // The receiver is a value made by `new`, so the call has no boundary name, only a type (Rule 6.12).
    let (rows, asked) = walk_with(
        "typed-exchange",
        &[(
            "src/main.ts",
            "import { Store } from \"store-sdk\";\n\nexport async function run(p: string) {\n  return new Store().get(p);\n}\n",
        )],
        "[[exchange]]\nmodule = \"store-sdk\"\nfunction = \"Store.get\"\nactor = \"Store\"\n",
    );
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(asked, ["Store Store.get"]);
}

#[test]
fn a_method_a_callback_entry_covers_by_type_runs_its_function_and_is_not_listed() {
    let rows = unknown_with(
        "typed-callback",
        &[(
            "src/main.ts",
            "import { Pool } from \"pool-sdk\";\nimport { kebabCase } from \"lodash-es\";\n\n\
             export function run(s: string) {\n  return new Pool().run(() => kebabCase(s));\n}\n",
        )],
        "[[callback]]\nmodule = \"pool-sdk\"\nfunction = \"Pool.run\"\n",
    );
    assert_eq!(rows, ["lodash-es kebabCase"]);
}

#[test]
fn entries_that_cover_a_call_by_its_receivers_type_are_recorded() {
    let exchange = hits_with(
        "typed-exchange-hit",
        &[(
            "src/main.ts",
            "import { Store } from \"store-sdk\";\n\nexport async function run(p: string) {\n  return new Store().get(p);\n}\n",
        )],
        "[[exchange]]\nmodule = \"store-sdk\"\nfunction = \"Store.*\"\nactor = \"Store\"\n",
    );
    assert_eq!(exchange, ["exchange store-sdk Store.* | main.ts:4"]);
    let callback = hits_with(
        "typed-callback-hit",
        &[(
            "src/main.ts",
            "import { Pool } from \"pool-sdk\";\n\nexport function run(s: string) {\n  return new Pool().run(() => s);\n}\n",
        )],
        "[[callback]]\nmodule = \"pool-sdk\"\nfunction = \"Pool.run\"\n",
    );
    assert_eq!(callback, ["callback pool-sdk Pool.run | main.ts:4"]);
}

#[test]
fn an_entry_points_handler_is_read_as_the_value_the_call_is_handed() {
    // Argument 1 is `cb` as it is when the call runs: null after argument 0 set it, a function
    // whatever argument 2 then does to it.
    let rows = unknown_in(
        "handed-value",
        &[(
            "src/main.ts",
            "import cron from \"node-cron\";\n\n\
             export function run() {\n  let cb: (() => void) | null = () => {};\n  cron.schedule((cb = null, \"x\"), cb);\n}\n",
        )],
    );
    assert_eq!(rows, ["node-cron schedule"]);
    let rows = unknown_in(
        "handed-then-cleared",
        &[(
            "src/main.ts",
            "import cron from \"node-cron\";\n\n\
             export function run() {\n  let cb: (() => void) | null = () => {};\n  cron.schedule(\"x\", cb, (cb = null));\n}\n",
        )],
    );
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn a_class_new_names_through_a_namespace_import_types_its_instance() {
    // `new stores.Store()`: the class is a member of the module object, named as its member calls are.
    let files = [(
        "src/main.ts",
        "import * as stores from \"store-sdk\";\n\nexport function run(p: string) {\n  const s = new stores.Store();\n  return s.get(p);\n}\n",
    )];
    let (rows, asked) = walk_with("namespace-new", &files, "");
    assert_eq!(rows, ["store-sdk Store.get"]);
    assert!(asked.is_empty(), "{asked:?}");
    let (rows, asked) =
        walk_with("namespace-new-covered", &files, "[[exchange]]\nmodule = \"store-sdk\"\nfunction = \"Store.get\"\nactor = \"Store\"\n");
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(asked, ["Store Store.get"]);
}

#[test]
fn a_typed_entry_covers_a_method_named_like_a_mutator() {
    // `set` is a built-in mutator name; the entry by type comes first.
    let files = [(
        "src/main.ts",
        "import { Store } from \"store-sdk\";\n\nexport function run(k: string, v: string) {\n  new Store().set(k, v);\n}\n",
    )];
    let (rows, asked) =
        walk_with("typed-mutator", &files, "[[exchange]]\nmodule = \"store-sdk\"\nfunction = \"Store.set\"\nactor = \"Store\"\n");
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(asked, ["Store Store.set"]);
    let sink = "[[sink]]\nmodule = \"store-sdk\"\nfunction = \"Store.set\"\npayload = 1\nactor = \"Store\"\n";
    let (rows, asked) = walk_with("typed-mutator-sink", &files, sink);
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(asked, ["Store Store.set"]);
}

#[test]
fn new_of_a_member_of_a_global_or_a_local_gives_no_type() {
    // `new window.Store()` is a global's member; `new c.Store()` a member of a local, even one with a type.
    let global = [("src/main.ts", "export function run(p: string) {\n  const s = new window.Store();\n  return s.get(p);\n}\n")];
    let (rows, asked) =
        walk_with("global-new", &global, "[[exchange]]\nmodule = \"globalThis\"\nfunction = \"window.Store.get\"\nactor = \"Store\"\n");
    assert!(rows.is_empty(), "{rows:?}");
    assert!(asked.is_empty(), "{asked:?}");
    let local = [(
        "src/main.ts",
        "import { Client } from \"store-sdk\";\n\nexport function run(p: string) {\n  const c = new Client();\n  const s = new c.Store();\n  return s.get(p);\n}\n",
    )];
    let (rows, asked) = walk_with("local-new", &local, "");
    assert!(rows.is_empty(), "{rows:?}");
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn new_of_a_member_of_an_unresolved_relative_import_gives_no_type() {
    let files = [(
        "src/main.ts",
        "import * as stores from \"./gone\";\n\nexport function run(p: string) {\n  const s = new stores.Store();\n  return s.get(p);\n}\n",
    )];
    let (rows, asked) =
        walk_with("relative-new", &files, "[[exchange]]\nmodule = \"./gone\"\nfunction = \"Store.get\"\nactor = \"Store\"\n");
    assert!(rows.is_empty(), "{rows:?}");
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn an_unknown_call_is_named_by_its_receiver_before_the_arguments_run() {
    // `client.request((client = new B()))`: the receiver is read first, so this is A's call.
    let files = [(
        "src/main.ts",
        "import { A } from \"a-sdk\";\nimport { B } from \"b-sdk\";\n\n\
         export function run() {\n  let client: A | B = new A();\n  return client.request((client = new B()));\n}\n",
    )];
    let rows = unknown_with("receiver-first", &files, "");
    assert_eq!(rows, ["a-sdk A.request"]);
    // A dismissal of B's `request` does not hide it.
    let rows = unknown_with("receiver-first-ignored", &files, "[[ignore]]\nmodule = \"b-sdk\"\nfunction = \"B.request\"\n");
    assert_eq!(rows, ["a-sdk A.request"]);
}

#[test]
fn an_entry_points_handler_is_read_from_the_receiver_before_the_arguments_run() {
    // `client.register(job, (client = new B(), before))`: A's entry registers argument 0, so the
    // job waits and `before` runs here, even though the arguments leave a B in `client`.
    let files = [(
        "src/main.ts",
        "import { A } from \"a-sdk\";\nimport { B } from \"b-sdk\";\nimport { doJob } from \"job-sdk\";\n\
         import { doBefore } from \"before-sdk\";\n\n\
         function before() {\n  doBefore();\n}\n\n\
         export function run() {\n  let client: A | B = new A();\n  client.register(() => doJob(), (client = new B(), before));\n}\n",
    )];
    let points = "[[entry_point]]\nform = \"call\"\nmodule = \"a-sdk\"\nfunction = \"A.register\"\nhandler = 0\nactor = \"Queue\"\n\n\
                  [[entry_point]]\nform = \"call\"\nmodule = \"b-sdk\"\nfunction = \"B.register\"\nhandler = 1\nactor = \"Queue\"\n";
    let rows = unknown_with("handler-receiver-first", &files, points);
    assert_eq!(rows, ["before-sdk doBefore"]);
}
