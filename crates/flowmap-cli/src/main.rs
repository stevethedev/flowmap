//! `flowmap`: command-line interface.
//!
//!   flowmap analyze <src-dir> --entry <entry.json> [--tier 1|2] [--level fn|file|folder]
//!                  [--open <box-id>]... [--reveal <box-id>]... [--format mermaid|markdown|json]
//!                                         print the view with these boxes open (JSON by default),
//!                                         and the containers of each revealed box
//!                  --search <query>       print the boxes and data whose names hold it, as JSON
//!   flowmap suggest <src-dir>      print use cases found in the code, as use-cases.toml tables
//!   flowmap system <src-dir> --entry <entry.json>... [--catalog <catalog.toml>]
//!                                  print the system view: each use case's exchanges with actors
//!   flowmap commits <src-dir>      list the commits before the one checked out
//!   flowmap compare <src-dir> --entry <entry.json> --rev <commit> [--catalog <catalog.toml>]
//!                  [--open <box-id>]... [--reveal <box-id>]... [--json]
//!                                  print what differs in the use case since that commit
//!   flowmap check-trace <file>     validate a trace and report whether it is canonical
//!   flowmap fmt-trace <file>       print a trace in canonical form

use flowmap_core::catalog::Catalog;
use flowmap_core::{Entry, Level, Options, Tier, Trace, analyze};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  flowmap analyze <src-dir> --entry <entry.json> [--tier 1|2] [--level fn|file|folder]
                  [--tsconfig <tsconfig.json>] [--tsc <path>] [--catalog <catalog.toml>] [--names <names.toml>]
                  [--open <box-id>]... [--reveal <box-id>]... [--format mermaid|markdown|json]
                  [--search <query>]
  flowmap suggest <src-dir>
  flowmap system <src-dir> --entry <entry.json>... [--catalog <catalog.toml>] [--tier 1|2]
  flowmap commits <src-dir>
  flowmap compare <src-dir> --entry <entry.json> --rev <commit> [--catalog <catalog.toml>]
                  [--open <box-id>]... [--reveal <box-id>]... [--json]
  flowmap check-trace <file>
  flowmap fmt-trace <file>

Tier 2 (the default) needs --tsconfig; --tsc defaults to the pinned compiler in sidecar/.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("flowmap: {msg}");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let (cmd, rest) = args.split_first().ok_or(USAGE)?;
    match cmd.as_str() {
        "suggest" => {
            let src = rest.first().ok_or(USAGE)?;
            let found = flowmap_core::suggest::suggest(std::path::Path::new(src))
                .map_err(|e| e.to_string())?;
            for s in found {
                println!("# {}\n{}", s.at, s.to_toml("."));
            }
            Ok(ExitCode::SUCCESS)
        }
        "commits" => {
            let src = rest.first().ok_or(USAGE)?;
            for c in flowmap_core::history::commits(std::path::Path::new(src), 30)
                .map_err(|e| e.to_string())?
            {
                println!("{} {} ({})", c.short, c.title, c.author);
            }
            Ok(ExitCode::SUCCESS)
        }
        "compare" => {
            let mut src = None;
            let mut entry = None;
            let mut rev = None;
            let mut catalog = Catalog::builtin();
            let mut open = std::collections::BTreeSet::new();
            let mut reveal = Vec::new();
            let mut json = false;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--entry" => {
                        entry = Some(PathBuf::from(it.next().ok_or("--entry needs a path")?))
                    }
                    "--rev" => rev = Some(it.next().ok_or("--rev needs a commit")?.clone()),
                    "--catalog" => {
                        let path = it.next().ok_or("--catalog needs a path")?;
                        let text =
                            std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                        let more = Catalog::parse(&text).map_err(|e| format!("{path}: {e}"))?;
                        catalog = catalog.with(more);
                    }
                    "--open" => {
                        open.insert(it.next().ok_or("--open needs a box id")?.clone());
                    }
                    "--reveal" => reveal.push(it.next().ok_or("--reveal needs a box id")?.clone()),
                    "--json" => json = true,
                    _ if src.is_none() && !a.starts_with('-') => src = Some(PathBuf::from(a)),
                    _ => return Err(format!("unexpected argument `{a}`\n{USAGE}")),
                }
            }
            let src = src.ok_or(USAGE)?;
            let entry =
                Entry::load(&entry.ok_or("--entry is required")?).map_err(|e| e.to_string())?;
            let rev = rev.ok_or("--rev is required")?;
            let opts = Options {
                catalog,
                ..Options::new(Tier::One, Level::Function)
            };
            let now =
                flowmap_core::analyze_model(&src, &entry, &opts).map_err(|e| e.to_string())?;
            let sources =
                flowmap_core::history::sources_at(&src, &rev).map_err(|e| e.to_string())?;
            let root = std::fs::canonicalize(&src).map_err(|e| e.to_string())?;
            let then = flowmap_core::analyze_sources(&sources, &root, &entry, &opts)
                .map_err(|e| format!("at {rev}: {e}"))?;
            let tree = |m: &flowmap_core::flow::Model| {
                flowmap_core::view::Tree::from_trace(&m.trace_at(Level::Function), "src")
            };
            let (tn, tt) = (tree(&now), tree(&then));
            for id in &reveal {
                tn.reveal(&mut open, id);
            }
            let c = flowmap_core::compare::compare(&then, &tt, &now, &tn, &open);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?
                );
            } else {
                print!("{}", flowmap_core::compare::summary(&c));
            }
            Ok(ExitCode::SUCCESS)
        }
        "system" => {
            let mut src = None;
            let mut entries = Vec::new();
            let mut catalog = Catalog::builtin();
            let mut tier = Tier::One;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--entry" => {
                        entries.push(PathBuf::from(it.next().ok_or("--entry needs a path")?))
                    }
                    "--catalog" => {
                        let path = it.next().ok_or("--catalog needs a path")?;
                        let text =
                            std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                        catalog = catalog
                            .with(Catalog::parse(&text).map_err(|e| format!("{path}: {e}"))?);
                    }
                    "--tier" => {
                        tier = match it.next().map(String::as_str) {
                            Some("1") => Tier::One,
                            Some("2") => Tier::Two,
                            _ => return Err("--tier takes 1 or 2".into()),
                        }
                    }
                    _ if src.is_none() && !a.starts_with('-') => src = Some(PathBuf::from(a)),
                    _ => return Err(format!("unexpected argument `{a}`\n{USAGE}")),
                }
            }
            let src = src.ok_or(USAGE)?;
            let opts = Options {
                catalog,
                ..Options::new(tier, Level::Function)
            };
            let loaded: Vec<(Entry, flowmap_core::flow::Names)> = entries
                .iter()
                .map(|p| {
                    Entry::load(p)
                        .map(|e| (e, Default::default()))
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<_, _>>()?;
            let models = flowmap_core::analyze_many(&src, &loaded, &opts.catalog)
                .map_err(|e| e.to_string())?;
            let mut cases = Vec::new();
            for (path, model) in entries.iter().zip(models) {
                let model = model.map_err(|e| format!("{}: {e}", path.display()))?;
                let id = path
                    .file_stem()
                    .map_or("case".into(), |s| s.to_string_lossy().into_owned());
                cases.push(flowmap_core::system::Case {
                    title: id.clone(),
                    id,
                    touches: model.touches(),
                });
            }
            let v = flowmap_core::system::system(&cases);
            let set = |xs: &[String]| match xs.is_empty() {
                true => "∅".to_string(),
                false => format!("{{{}}}", xs.join(", ")),
            };
            for x in &v.exchanges {
                println!(
                    "{} -> {} : {} -> {}",
                    x.asker,
                    x.answerer,
                    set(&x.given),
                    set(&x.got)
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "analyze" => {
            let mut src = None;
            let mut entry = None;
            let mut tier = Tier::Two;
            let mut level = Level::Function;
            let mut tsconfig = None;
            let mut tsc = None;
            let mut catalog = Catalog::builtin();
            let mut names = flowmap_core::flow::Names::default();
            let mut open: Option<std::collections::BTreeSet<String>> = None;
            let mut format: Option<String> = None;
            let mut reveal: Vec<String> = Vec::new();
            let mut search: Option<String> = None;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--entry" => {
                        entry = Some(PathBuf::from(it.next().ok_or("--entry needs a path")?))
                    }
                    "--tier" => {
                        tier = match it.next().map(String::as_str) {
                            Some("1") => Tier::One,
                            Some("2") => Tier::Two,
                            _ => return Err("--tier takes 1 or 2".into()),
                        }
                    }
                    "--tsconfig" => {
                        tsconfig = Some(PathBuf::from(it.next().ok_or("--tsconfig needs a path")?))
                    }
                    "--format" => {
                        let f = it
                            .next()
                            .ok_or("--format needs mermaid, markdown or json")?;
                        if !matches!(f.as_str(), "mermaid" | "markdown" | "json") {
                            return Err(format!("unknown format `{f}`: mermaid, markdown or json"));
                        }
                        format = Some(f.clone());
                    }
                    "--open" => {
                        let id = it.next().ok_or("--open needs a box id")?;
                        open.get_or_insert_with(Default::default).insert(id.clone());
                    }
                    "--reveal" => {
                        reveal.push(it.next().ok_or("--reveal needs a box id")?.clone());
                        open.get_or_insert_with(Default::default);
                    }
                    "--search" => {
                        search = Some(it.next().ok_or("--search needs a query")?.clone());
                        open.get_or_insert_with(Default::default);
                    }
                    "--tsc" => tsc = Some(PathBuf::from(it.next().ok_or("--tsc needs a path")?)),
                    "--catalog" => {
                        let path = it.next().ok_or("--catalog needs a path")?;
                        let text =
                            std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                        let more = Catalog::parse(&text).map_err(|e| format!("{path}: {e}"))?;
                        catalog = catalog.with(more);
                    }
                    // `"box=local" = "name"` pairs, as one use case's table in names.toml.
                    "--names" => {
                        let path = it.next().ok_or("--names needs a path")?;
                        let text =
                            std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                        names = flowmap_core::flow::Names::parse(&text)
                            .map_err(|e| format!("{path}: {e}"))?;
                    }
                    "--level" => {
                        level = it
                            .next()
                            .and_then(|l| Level::parse(l))
                            .ok_or("--level takes fn, file or folder")?
                    }
                    _ if src.is_none() && !a.starts_with('-') => src = Some(PathBuf::from(a)),
                    _ => return Err(format!("unexpected argument `{a}`\n{USAGE}")),
                }
            }
            let src = src.ok_or(USAGE)?;
            let entry =
                Entry::load(&entry.ok_or("--entry is required")?).map_err(|e| e.to_string())?;
            let tsc = tsc.or_else(|| {
                std::env::current_dir()
                    .ok()
                    .and_then(|d| flowmap_core::tsgo::dev_binary(&d))
            });
            let opts = Options {
                tsconfig,
                tsc,
                catalog,
                names,
                ..Options::new(tier, level)
            };
            if open.is_some() || format.is_some() {
                let open = open.unwrap_or_default();
                let model =
                    flowmap_core::analyze_model(&src, &entry, &opts).map_err(|e| e.to_string())?;
                let name = src
                    .file_name()
                    .map_or("system".into(), |n| n.to_string_lossy());
                let tree =
                    flowmap_core::view::Tree::from_trace(&model.trace_at(Level::Function), &name);
                if let Some(q) = search {
                    let hits = flowmap_core::view::search(&model, &tree, &q, 30);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&hits).map_err(|e| e.to_string())?
                    );
                    return Ok(ExitCode::SUCCESS);
                }
                let mut open = open;
                for id in &reveal {
                    tree.reveal(&mut open, id);
                }
                let v = flowmap_core::view::view(&model, &tree, &open);
                match format.as_deref() {
                    Some("mermaid") => print!("{}", flowmap_core::export::mermaid(&v)),
                    Some("markdown") => {
                        print!("{}", flowmap_core::export::markdown(&v, &entry.entry))
                    }
                    _ => println!("{}", flowmap_core::export::json(&v)),
                }
                return Ok(ExitCode::SUCCESS);
            }
            let trace = analyze(&src, &entry, &opts).map_err(|e| e.to_string())?;
            print!("{}", trace.canonical());
            Ok(ExitCode::SUCCESS)
        }
        "check-trace" | "fmt-trace" => {
            let [path] = rest else {
                return Err(USAGE.into());
            };
            let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            let trace = Trace::parse(&text).map_err(|e| format!("{path}: {e}"))?;
            if cmd == "fmt-trace" {
                print!("{}", trace.canonical());
                return Ok(ExitCode::SUCCESS);
            }
            if trace.is_canonical() && trace.to_string() == text {
                println!("{path}: ok");
                Ok(ExitCode::SUCCESS)
            } else {
                println!("{path}: valid but not canonical; run `flowmap fmt-trace {path}`");
                Ok(ExitCode::from(1))
            }
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(format!("unknown command `{cmd}`\n{USAGE}")),
    }
}
