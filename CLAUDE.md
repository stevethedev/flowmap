# Flowmap

Flowmap reads a TypeScript/JavaScript codebase **without executing anything in it** and draws a live,
zoomable **data flow diagram** (DFD). It is not a dependency graph and not a sequence diagram.

- Top level: actors (User, Host application, Server) exchange data with the system, drawn as one box.
  Double-click opens a box: system → package → folder → file → functions and stores. Expansion is explicit only.
- Every exchange is one row, caller (asker) to callee (answerer): `Exchange {given} For {got back}`. The
  exchanges between one asker and one answerer share a line, with a card holding a row each.
  Sets use braces, `∅` is nothing, `x?` is optional.
- Labels come only from names in the code. A datum keeps one name from its origin through every rename.
- Box bodies annotate: `reads {x}`, `creates {x}`, `creates {x} from {y}`, `updates {x} from {y}`, `delivers {x}`.
- Balance: Out ⊆ In ∪ Reads ∪ Creates ∪ Updates. Gaps are flagged, never filled.
- Selecting a datum highlights its whole path (lines and boxes), via lineage derived from the annotations.

## Source of truth

- `docs/analyzer-spec.md`: Rules 1–10, the trace format, acceptance checks. **Build against it, test-first.**
- `docs/design.md`: the design decisions (stack, pipeline, rendering, security, persistence).
- Live versions: [Design doc](https://claude.ai/artifact/QXuXASrbZiBDk37gQz7xHd),
  [Analyzer Spec](https://claude.ai/artifact/GywyHpqkvWhUJopZi5RGzj). If the Markdown copies are missing,
  export them from each doc's menu (Export → Markdown) into `docs/`.
- When code and spec disagree, change one of them on purpose and record it in the spec with a fixture.

## Layout

```
crates/flowmap-model  what an analysis found, in no language's terms: model.rs (Model, built from Parts), trace, view,
                      export, compare, system, unknown, diagnostics, groups, catalog types, history (feature git); lang.rs is the
                      interface a language implements (Language, Session, Files, FileChanges, Settings). No oxc
crates/flowmap-lang-ts the TypeScript/JavaScript frontend: workspace.rs (oxc facts), flow.rs (use-case walk), suggest.rs,
                      check.rs, tsgo.rs (Tier 2); `TypeScript` implements Language, `Tsgo` is its Session
crates/flowmap-lang-rust the Rust frontend, Tier 1 only (syn; nothing runs, macros are never expanded): facts.rs (one file's
                      items), workspace.rs (crates from Cargo.toml, module trees), resolve.rs (paths to functions, methods
                      by written type, statics, outside paths through `use`), walk.rs (Rules 1–6: statics are stores,
                      catalog actors; a line site's closure or async block runs after its setup), suggest.rs (axum routes,
                      actix route attributes, `tokio::spawn`; a named handler is its own entry), catalog.toml (keys: crate,
                      then the path dotted, `fs.File.write_all`, `println!`); second in `Languages::default`.
                      Its fixtures are crates (`fixtures/rust/`, `Cargo.toml` beside `entry.json`); tests/compile.rs
                      compiles each with rustc against `fixtures/_stubs/rust/`
crates/flowmap-lang-ruby the Ruby frontend, Tier 1 only (ruby-prism; nothing runs): facts.rs (one file's methods by
                      owner, their named parameters), resolve.rs (methods by owner and kind through superclasses and
                      mixins, constants looked up lexically), walk.rs (Rules 1–5 from the entry's body: calls to the
                      code's methods, `Class.new` and `initialize`, hash parts by key, values taken apart (`|k, v|`),
                      outside calls, blocks run where the method given them yields, instance, class and global variables
                      as stores, mutators changing values in place), links.rs (which data hold one object and which are
                      inside another, so a change reaches every store holding it), suggest.rs (Rails routes to the
                      actions the code defines, jobs' `perform`), catalog.toml (keys: the outside constant's first name,
                      then the rest dotted with the method, `ActiveRecord` / `Base.find`, `Kernel` / `puts`); third in
                      `Languages::default`. Its fixtures are under
                      `fixtures/ruby/` (the TS traces of exchanges/basic, identity/rename, annotations/projections,
                      stores/class-fields, mutation/through-callees), and lib.rs's tests read them too
crates/flowmap-lang-toy test-only language (`.toy` files, publish = false) that proves the interface: tests/languages.rs
crates/flowmap-core   the facade, the one place that names languages: `Languages` picks each use case's language and
                      dispatches analysis, suggest, check, loading and the watcher's filters; re-exports the other crates
crates/flowmap-cli    `flowmap` command: analyze (--open <box>, --format mermaid|markdown|json prints a view), suggest, unknown,
                      system, commits, compare, check-trace, fmt-trace
crates/flowmap-app    Tauri shell; ui/ is the webview (React Flow, ELK in a worker). Not a default member:
                      it embeds ui/dist, so build the UI first. project.rs writes `.flowmap/`; teach.rs, find.rs, start.rs
                      and upkeep.rs back the teaching panels
fixtures/             one folder per spec fixture: src/, tsconfig.json, entry.json, expected*.trace; folders without
                      entry.json (system, suggest, compare, unknown, start, upkeep) are read by their own tests in tests/
fixtures/PENDING      fixtures expected to fail; delete a line when its fixture passes
sidecar/              dev-only npm package: pins TypeScript 7.1 (fixture typecheck, and the native tsc for Tier 2 tests)
scripts/              check-fixtures.mjs, stage-tsc.mjs, make-icons.mjs; release scripts (sync-version, tag-release, release-draft,
                      release-notes, release-check) with node:test tests in scripts/__tests__
package.json          root: release tooling only (changesets); the version every crate and the app take
```

Planned, if a corpus needs it: parsing only the files a use case reaches (memory on vscode, `tests/scale.rs`) and
re-parsing only changed files (oxc re-parses all of them on each save, about 70 ms on excalidraw). Built: incremental
Tier 2 (the kept compiler) and SQLite for saved views (`views.sqlite`). Not planned: a per-file fact cache (see Cold start).

## Commands

```sh
cargo test                                       # unit tests + fixture harness (core and CLI)
FLOWMAP_FIXTURE=identity/rename cargo test --test fixtures -- --nocapture
FLOWMAP_BLESS=1 cargo test --test fixtures       # rewrite goldens from analyzer output; review the diff
cargo run -p flowmap-cli -- analyze fixtures/exchanges/basic/src --entry fixtures/exchanges/basic/entry.json \
  --tsconfig fixtures/exchanges/basic/tsconfig.json   # Tier 2 by default; --tier 1 for oxc only
(cd sidecar && npm ci --ignore-scripts)          # installs the pinned native tsc that Tier 2 tests need
node scripts/check-fixtures.mjs                  # fixtures typecheck with TS 7.1
FLOWMAP_EXCALIDRAW=/path/to/excalidraw cargo test -p flowmap-core --release --test acceptance  # skips if unset
cargo fmt --all && cargo clippy --workspace --all-targets --locked -- -D warnings   # needs ui/dist built
git config blame.ignoreRevsFile .git-blame-ignore-revs   # once: `git blame` skips formatting-only commits
(cd crates/flowmap-app/ui && npm ci --ignore-scripts)  # the app's JS deps
(cd crates/flowmap-app/ui && npm run check)  # the webview: types, oxlint, Prettier, knip (`npm run fix` fixes what it can)
(cd crates/flowmap-app/ui && npm test)       # the webview's unit tests (vitest; `layout.ts` so far)
npm ci --ignore-scripts && npm test             # root: changesets and the release scripts' tests
npm run changeset                                # a changelog note for a change users will notice (.changeset/README.md)
(cd crates/flowmap-app/ui && npm run tauri dev)  # the app; the script runs the CLI from crates/flowmap-app, beside
                                                 # tauri.conf.json; `npm run tauri -- dev -- -- <folder>` opens one
```

## Decisions

- Languages: TypeScript/JavaScript first, then Rust, then Ruby (`Languages::default` = TypeScript, Rust, Ruby). Rust
  core + CLI + thin Tauri shell. A folder is skipped only when every language skips it, so Ruby skips Rust's `target`.
- Language interface (design: Languages): a frontend implements `flowmap_model::lang::Language` (`id`, `keeps`,
  `enters`, `watches`, `skipped_dir`, `analyze`, `analyze_files`, `analyze_each`, `suggest`, `check`) and reports a
  `Model` (`Model::new(Parts)`); a Tier 2 helper is a `Session` (`apply`, `needs_restart`). Each use case has one
  language: its entry's `language` (use-cases.toml, entry.json), else the one that `keeps` its entry file as source;
  none is `AnalyzeError::NoLanguage`. Views, exports, comparisons and the system view are the model's, so use cases in
  different languages join by queue. `cargo deny` bans `oxc_parser`, `oxc_ast` and `oxc_ast_visit` outside
  `flowmap-lang-ts`. Later: join HTTP routes across languages in the system view (a client's `fetch("/api/x")`
  matched to the server use case whose route site is `/api/x`), as `system::join_queues` joins queues.
  Each language ships its built-in catalog (`Language::builtin_catalog`, TOML text; JavaScript's is
  `flowmap-lang-ts/src/catalog.toml`); `flowmap_core::builtin_catalog()` joins every language's in the languages'
  order, and a project's `.flowmap/catalog.toml` is added to it. The model keeps only the catalog's types.
- Rust frontend (spec: Rust frontend; design: Languages): Tier 1 only, syn with proc-macro2's `span-locations`. No
  rust-analyzer: it needs `cargo metadata`, build scripts and proc macros, all code from the analyzed repo. Crates come
  from `Cargo.toml` read as data (members, package names with `-` as `_`), modules from `mod` items. Calls through trait
  objects, `impl Trait` or type parameters are `dynamic-dispatch` gaps. Walks are not summarized (Rule 5.1): deep calls
  end in a `depth-limit` gap. Its catalog keys a macro by its name with `!` (`println!`).
- Ruby frontend (design: Languages): Tier 1 only, ruby-prism (Ruby's own parser, C built by its build script), chosen
  over lib-ruby-parser (stops at Ruby 3.1) and tree-sitter-ruby (a concrete tree, behind the language). `cargo deny`
  bans `ruby-prism` outside `flowmap-lang-ruby`. No `ruby`, Bundler or Rake: Gemfiles are not read yet. A file with any
  syntax error has no facts (prism recovers, but half a file would look whole). Entries name methods the Ruby way:
  `file#Admin::User#save` (instance), `file#Admin::User.find` (the owner's own: `def self.x`, `class << self`). Methods
  made at run time (`define_method`, `method_missing`, `Class.new do`) are not facts. Suggest (suggest.rs, Rule 6.13)
  reads `config/routes.rb` and `config/routes/*.rb` without running them: verbs with `to:`, `=>` or `controller:` and
  `action:`, or a path that names them (`post "stories/preview"` is `stories#preview`, as Rails' `using_match_shorthand?`:
  suggest.rs `shorthand`), `match` for each method its `via:` names (`:all` is `ANY`; none, no route), `root`,
  `resources` and `resource` (`only:`, `except:`, `controller:`, nested, `member`, `collection`), `namespace` and
  `scope`; a `concern` draws nothing. Each route is the Client's, entering
  `Admin::PostsController#index` when one file defines it (regular plurals only: `resource :profile` is
  `ProfilesController`). A class whose ancestors name `ActiveJob::Base` or `ApplicationJob` as superclass, or include
  `Sidekiq::Job` or `Sidekiq::Worker`, none of them the code's, offers its `perform` to the Queue. Nothing under `test/`
  or `spec/`; a `to:` that is not `controller#action` (`redirect`, a Rack app) is no action. Not yet: Rake tasks (a
  block, so a site), `draw`, `mount`, `resources` given `path:` or `module:`, and engines (`isolate_namespace`: an
  engine's routes look its controllers up without the engine's module). The catalog (`catalog.toml`, Rules 6.3, 6.7,
  6.8; walk.rs `outside`, `catalog_call`) keys an outside call by the constant it is made on, as Rust's does by crate:
  `Net::HTTP.get` is `Net` / `HTTP.get`, a call on what `X.new` made of an outside class by the class
  (`Faraday.new(…).post` is `Faraday` / `post`), and a call on what a call an entry goes on from handed back by both
  (`Rails.logger.info`); a method no class of the code defines, on the class, one of its objects or `self`, by each
  outside class or module its class comes from (resolve.rs `outside_ancestors`: `Order < ApplicationRecord <
  ActiveRecord::Base` makes `order.save` `ActiveRecord` / `Base.save`; an outside include counts for the class's own, as
  `Sidekiq::Job` gives `perform_async`), then with no receiver by `Kernel` (`puts`). A constant the code gives a value
  (`LIMIT = 5`, facts.rs `values`, by its full name, looked up from where it is written) keys nothing. Ruby's own
  mutators and copies on what an outside call handed back (`JSON.parse(s)[k] = v`, `.dup`) are Ruby's, unless an entry
  covers the call (walk.rs `goes_to_catalog`); such a mutator, not a copy, is listed when the value is a library's
  (`Subscription.retrieve(id).delete`). Built in:
  `params` is the Client's (an exchange), `render`, `redirect_to`, `head`, `send_data`, `send_file` deliver to the use
  case's actor through every caller (a keyword argument is the last argument), ActiveRecord's queries and writes, by
  name, ask the Database, a class's own one handing back an object of the class (`Order.find(id).pay` runs `Order#pay`),
  each naming the model it is made on (walk.rs `Keyed::on`, the exchange's `model`: `Database.Order` in the system view),
  `perform_later` and Sidekiq's `perform_async` hand the Queue the job, `Net::HTTP` and Faraday ask the Server, `File`
  the FileSystem, `puts` and `p` the Terminal. Only a call on an outside constant, or on what one handed back, that no
  entry covers, dismisses or goes on from is listed as unknown (a model's column readers are not), and none of Ruby's
  own (`STANDARD`); each call of a chain no entry covers is listed (`Rails.logger`, `Rails.logger.info`), so its last
  call can be taught. A job enqueued by its class (`ReceiptJob.perform_later`, `Mail::Worker.perform_async`) goes to the
  queue named in kebab case (`system::kebab_name`, shared with TypeScript: `receipt-job`, `mail-worker`) for the class
  whose `perform` runs it (`ReceiptJob < BaseJob` goes to `base-job`), which a Queue use case entering that `perform`
  consumes, so the system view joins them (tests/system.rs). A fluent entry on a class's own method hands back the class
  itself (walk.rs `Value::itself`, `class_call`): `ReceiptJob.set(wait: 5.minutes).perform_later` goes to `receipt-job`
  (built in: ActiveJob's `Base.set`, Sidekiq's `Job.set`). An entry on an action (an instance method of a class from
  `ActionController::Base` or `API`: lib.rs `in_controller`) gets back only what it delivered and changed, not what it
  returns, as Rails ignores that. Callbacks (facts.rs `CallbackFact`, `HOOKS`; resolve.rs `filters`, `model_hooks`):
  an action runs its class's filters around it, in its frame (walk.rs `body_around`, `filter`): `before_action`,
  `around_action` (as a before), `after_action`, chained as Rails does (the superclass's, then each class body's in the
  order written, a concern's `included do` where it is included: resolve.rs `chain_callbacks`, `LinkFact::at`),
  `only:`, `except:`, `skip_` and `prepend_` deciding which, a block filter only when the action's own file declares
  it. A model's `save`, `create`, `update`, `destroy` and `valid?` (on `self`, an object of the class, or
  `Model.create`) run its callbacks in Rails' order, `on:` deciding which (walk.rs `model_callbacks`). Each callback is
  an exchange where its name is written (`facts::Named`, `hook`), getting back nothing it returns but what it
  delivered. A callback the walk does not run (a model's block, a lambda, a block filter declared in another file:
  `facts::Body`) is an `unresolved-call` gap (`not_run`). A callback's `if:` and `unless:` methods (facts.rs
  `tests`) run as exchanges its box asks, before it; one that is not a method name is a gap (`unseen_test`), and either
  way the callback may not run. Each frame knows whether every path so far sent the use case's actor a response (walk.rs
  `Sent`: a sink with no actor of its own, a callee that always sends, or `raise`; branches, `and`/`or` and rescues
  join it, blocks (but those an outside method always runs once: walk.rs `ONCE`, `transaction`, `with_lock`, `tap`; a
  `raise ActiveRecord::Rollback` in a transaction's block (`IN_TRANSACTION`: `transaction`, `with_lock`), or in what it calls,
  leaves it having sent nothing, unless a `rescue` there (a modifier one too) catches it and does not raise it again (`Walk::rescues`) or an `ensure` sends:
  `Sent::rolled`, `Walk::transactions`; anywhere else it is a `raise`; a `next` or `break` before a send leaves the
  block, a block filter too, having sent nothing: `Sent::left`), safe-navigation calls and
  anything the walk does not follow path by path (loops, `case … in`, lambdas) may not send, and a
  `return` before a send escapes). A `skip_` with `if:` or `unless:` leaves its filter on the chain, after the skip's
  conditions, as one that may not run (resolve.rs `Hooked::skips`). A before filter that always sends halts the chain: the
  later filters, the action and its after filters do not run. The request's `params` are one datum the Client gives an
  action (lib.rs `request`, walk.rs `Walk::params`): `params` with no receiver reads it in the action, its filters and
  what they call, a box that reads it (`Frame::request`) is handed it by the box calling it, and the Client gives it only
  when something read it; a key read inline is its part, named by the key (`params[:id]` is `id?`, walk.rs
  `key_read`), and a key of a part is that part's (`params[:post][:title]`, `params.dig(:post, :title)`:
  `request_part`). Strong parameters (`params_call`): `require(:post)` and `expect(post: [...])` are part `post`, and
  `permit` makes a copy, as Rails does, whose keys are still the request's parts but whose changes change no request
  (`Walk::permitted`; `permit!` hands back the request's own). Only code running on a controller reads it (a
  mailer's `params` are its own); outside an action (a controller's own
  `def self.x`) `params` is still asked of the Client (the catalog's `*.params`). A model's attribute writers (a class from
  `ActiveRecord`: resolve.rs `Index::record`; walk.rs `writes_attributes`: `title=`, `attributes=`, `assign_attributes`,
  `write_attribute`, `[]=`) change its object in place (`changes`), on an object of the model or on `self` in its own
  methods (`self_call`), unless the code defines the method: what `save` sends carries them, and a field holding the
  object is written (`@story.attributes = story_params`). A model's query that hands back a relation (walk.rs
  `RELATIONS`: `where`, `all`, of a class from `ActiveRecord` only; the catalog's `[[fluent]]` `Base.order`, `limit`,
  `includes` and the rest, each a new datum made from what it is given, which asks the Database, as `Base.all` is asked,
  only when it starts the relation (`Order.order(:id)`); a scope the code defines) is the model itself
  (`Value::itself`): a call on it is the class's own (`Order.where(…).first` asks the Database with the relation,
  `.open` runs the scope; `tap` and `dup` keep the relation and `then` gives its block it, `on_relation`, unless the class defines them), and
  a block Ruby's own method runs over it (`OVER`) is yielded one of the model's objects (`each_with_index` an index
  beside it; `each(&:save)` is `o.save` on one, `on_record`: the model's method, given no block, its attr reader, or the
  catalog's call with the model's callbacks; `symbol_block`, and what it sends may not be sent), then `find`/`detect` hands back
  that object, `each` the relation, `select`/`reject`/`filter` and `map`/`flat_map`/`filter_map` a new Array datum, Ruby's
  own `Array` (`ruby_own`) and of no model, made from the records kept and what the block decided with, or from what
  the block made; a field only ever written values of one such class is a value of it when read (`Walk::store_own`), so
  what the code adds to `Array` runs on it and a local holding it changes it in place. On the class itself (`Order.select { … }`) such a
  method asks for every record first. `Value::or` keeps a
  relation against an empty side (a scope that may be `nil`), and a field holding one keeps it while nothing else is
  written to it (`Walk::store_relations`). An association in a model's body (facts.rs `AssocFact`: `has_many`,
  `has_and_belongs_to_many`, `belongs_to`, `has_one`) names its model by `class_name:` or Active Support's default
  inflections (facts.rs `singular`: `comments` is `Comment`, `people` `Person`; polymorphic names none), looked up from the
  class declaring it, or for a concern the class including or prepending it; read on one of an Active Record model's objects
  (`story.comments`, `comments` inside it, `map(&:user)`), before a superclass's methods as Rails places it (`Index::association`:
  each class's readers after its prepends, itself and its includes, so a `def` or `attr_*` among those wins, and its
  `super` reads the association: `association_above`), it asks
  for the model's records whoever `Base.all` is asked of, given the record (walk.rs
  `association`), and is a relation of them (`has_many`) or one of them; one naming no model of the code's still answers, with
  what it makes from the record, of no known class.
  An action
  that may send nothing renders its view, which
  Rails hands the controller's instance variables: before the after filters, its box reads every field of its class
  written so far, by it, its filters or their callees, and delivers it (`implicit_render`, `Action`). Views are not
  read, so a field counts whether its template shows it or not. Not yet for callbacks: callback objects, `validate
  :method`, `after_initialize` and `after_find`. Not yet: a job enqueued on a value of no known class, one table for a
  model and its subclasses (single-table inheritance: `Admin < User` is `Database.Admin`), associations' custom inflections (`config/initializers/inflections.rb` is not read), `through:`/`source:` naming
  another model, association writers (`story.user = u`), an association a concern declares again (the last declaration should win), `scope :x, -> { }` (made at run time), an Array's elements' class (`select { … }.each` is a
  `dynamic-dispatch` gap), a field's relation decided by every write, not those walked so far, a relation's value answers (`count`, `pluck`: still
  of the model's class), Rails' logger, mailers, a rollback raised in a method a transaction's block calls (it does not end the
  block, so a later send counts), a `next` or `return` in an `ensure` that swallows a raised exception (a `raise`
  counts as a send), association writers on a saved record (`story.tags = …` saves at
  once), `respond_to`'s formats, a controller's private helper as an entry
  (facts do not record visibility, so it is taken for an action and its return is dropped), and what `set` is given
  reaching the Queue (`wait:`). The walk: a call with no receiver (or on `self`) is the owner's method of the same kind,
  then a top-level one (run on the caller's `self`: its `params` and instance variables are the caller's, and its calls
  with no receiver reach the caller's methods first); `new` makes an object of the class (lexical constant lookup) and
  runs its `initialize`; a method on a value of known class is that
  class's. Methods are looked up through ancestors as Ruby does (resolve.rs `ancestors`: prepends, the class, includes
  the last first, then the superclass's; a class's own through what it extends, then the superclass's own; a module
  already in the superclass's chain is not mixed in again), only through classes and modules the code defines. `self`,
  and its instance variables' stores, are the class the call was looked up on (`Callee::on`, walk.rs `Frame::me`):
  `Base#initialize` run by `Cart.new` writes `Cart#@items`, and a call on `self` in it reaches `Cart`'s methods first;
  constants and class variables stay with the class the code is written in. A field's classes and `attr_*` methods come
  from any ancestor. `super` (bare: the method's parameters as they are now, and its block) runs the next method up
  `self`'s chain (`Index::above`); one the code does not define is an `unresolved-call` gap. A name some class defines,
  called on a value of no known class, is a `dynamic-dispatch` gap; a method defined in several files is
  `unresolved-call`. `h.fetch(:k)` bound to a name is part `k`, `h[:k]` and `h.dig(:k)` an optional one; a `nil` default
  makes a parameter optional. Taking a value apart (walk.rs `Spread`, `take_apart`): `a, (b, c), *d = list` and a block
  with several parameters given one value (`h.each { |k, v| }`, `|a, *rest|`, `|a, |`, `_2`; not `|a|` or `|*all|`) give
  each name a part by its place (`0` on, `-1` on from the end; `b` of `(a, b), c = list` is `list`'s `0.1`), and the
  rest a new array made from it; a part of an element is an element of its collection (`v` is `h`'s, `piece`). Several
  values go in order (`@a, $b = x, y`, a yield of several), the rest what is left; a field target is written as `@b = y`
  is (facts.rs `visit_multi_write_node`: `@r, @l = Repo.new, Log.new` gives each its class). Ruby's own methods yield
  what they do (`yields`): `each_with_index` an element and nothing, `each_with_object(m)` an element and `m`,
  `inject(m)` `m` and an element, `tap` the receiver. Blocks share their method's frame. A block given to one of the
  code's methods (`Class.new` too) runs where it yields, in the frame that wrote it (walk.rs `Lent`, `yield_to`): what
  `yield` passes is got back on that call, what the block hands back is given if the method uses it (returns it, passes
  it on, makes or changes data from it: `used_below`); `block.call`, `block.()`, `block[]` on a `&block` parameter run
  it too, and `&block` or a bare `&` hands it on, to the code's methods or to an outside call. An entry's block is the
  actor's, so its `yield` is an `unresolved-call` gap, as is one handed as a value (`&:save`); a method given none
  yields nothing, and one not walked (recursion, depth) runs its block once at the call. Instance and class variables
  are stores (Rule 3), one per class field, in the file that first opens the class: `store:<file>#Cart#@items` (an
  instance's), `Cart.@x` (the class's own, in `def self.x`), `Cart.@@x`; data are named without the `@`, `@h.fetch(:k)`
  reads part `k`, `initialize` writing its own `@x` is initialization (Rule 3.8; a class variable is not), and `new`
  gets nothing back from `initialize`. A field read is an object of the one class its writes give: every
  `@repo = Repo.new` or `||=` in the code (facts.rs `FieldNew`, whether the walk ran it or not) and what the walk saw
  written, so `@repo.save` runs `Repo#save` from any method, entry or not; two classes, or one the code doesn't define
  (`Redis.new`), are none. `attr_reader`, `attr_writer`, `attr_accessor` and `attr` in a class body (facts.rs
  `AttrFact`; `class << self` for the class's own) answer `cart.items`, `cart.items = x` and `cart.total += x` (also
  `||=`, `&&=`) as reads and writes of `@items` by the calling box, no box of their own; a `def` of the same name wins,
  for the reader and the writer apart (`c.count += x` runs `def count` or reads `@count`, then runs `def count=` or
  writes it; on an object of no known class it is a `dynamic-dispatch` gap), and `self.x =` in `initialize` is
  initialization. Ruby's own mutators on a field (walk.rs `MUTATORS`: `@items << x`, `push`, `@h[k] = v`, `merge!`; not
  `save!` or `update`, a model's) write its store from their arguments without reading it (Rule 5.2), and from what
  their block decided with; one that hands back what it held (`shift`, `pop`) or takes a block reads it too.
  `@cache[k] ||= v` (and `op=`, `&&=`) reads the field, or its part `k`, then writes it. A key is written from only when
  it is data. Chains that hand the field back (`@items << a << b`) all write it. A field of a class that defines the
  method runs it; one only ever written a class the code doesn't define (`Set.new`, or a literal `[]`, `{}`, `""`, facts
  too) is Ruby's own, though the code has a method of that name, unless some write gives it a value of no class the
  facts can tell (a parameter: facts.rs `FieldNew` with no class, `Index::field_unknown`). A mutator given a block hands
  back the field, a taker an element. An attr reader reaches its field the same way (`items << x`, `self.tags.push(t)`,
  `cart.items << x` and `@cart.items << x` for an object of known class, `Registry.names << n`, `self.cache[k] ||= v`;
  walk.rs `changed_field`), unless a `def` of that name answers; the object it is called on is read, the field is not. A
  local holding `self` (`me = self`) is on `self`, so in `initialize` it sets the object up (`holds_self`). A mutator on
  a local or a parameter of no known class, where the code defines no method of that name, changes it in place (walk.rs
  `changes`, `mutate`, as the Rust walk does): a part changes its whole, a local holding a field's datum writes its
  store (in `initialize`, when every read of it there was of the new object's own field, as initialization:
  `Frame::held`; one a helper hands back is a later write), what the box made gains deps (`creates {x} from {y}`), and
  anything else is `updates {x} from {y}`, got back by every caller that passed it in (Rule 5.4) but by none above where
  it was made (Rule 5.6); `h[k] = v` and `h[k] ||= v` change `h` (a `dynamic-dispatch` gap when the code defines `[]=`);
  on an object whose class the code gives `[]=` (one of the code's, or a reopened `Hash`), `h[k] op= v` runs its `[]`
  (Ruby's own gives an element), then its `[]=` (`index_compound`), for a local or a field (`field_runs`). A value of
  Ruby's own class (a literal, a copy of one, `X.new` for a class the code doesn't define: `ruby_own`, with the class)
  runs a method the code adds to that class (`class Array; def keep_in`), as a field does; otherwise Ruby's own mutator
  changes it even when the code defines one of that name elsewhere, and a value that may be of two such classes, one of
  which the code adds the method to, is a `dynamic-dispatch` gap. Every array literal, `[]` too, is a datum (written to
  a store, an empty `[]` or `{}` writes no data until something, here or in a callee, changes it: `made_empty`); a
  literal changed in place is no longer a constant; `dup` and `clone` make a shallow copy, so changing it changes no
  original but its parts are the original's. Data that hold one object are linked both ways (links.rs `Objects`, `same`:
  a field and what it is assigned, `l = []; @items = l`, `@shown = @items`), and an element a mutator puts in a
  collection to what holds it, one way (`inside`: `@items << tag`); a change in place through any of them (a local, a
  parameter, a callee, another field) writes every store it reaches (`shared_change`), as initialization in the
  `initialize` whose write linked it. A field given a new object (`=`, `&&=`, `+=`, also through an attr writer:
  `Gives`) leaves the old one's links, which the others keep, with what it holds and what holds it (`leave`, `holding`);
  `||=` may keep its object, so it keeps them. A store is every object's of its class, so only a write on `self` leaves:
  in `initialize` it ends just what that run's own writes linked, which stay linked to one another and hold what the run
  put in it (`Frame::run`, `set_up`, `unlink`, `held_in`, `hand_over`: `@opts = opts; @opts = DEFAULTS.merge(@opts)`,
  `@shown = @items` before `@items = items.dup`), and another object's write (`a.items = x`) keeps the links. A global
  variable is a field of no owner, everyone's own (walk.rs `Field::of`): `store:<file>#$config`, in the first file (in
  path order) that writes it, else the first that reads it (`Index::global`, facts.rs `FileFacts::globals`;
  `alias $new $old` makes `$new` the store of `$old`); it is read, written, changed in place and runs its one class's
  methods (`$repo = Repo.new`, the class looked up from the class or module the write is in: `FieldNew::scope`) as a
  class variable does, and writing it in `initialize` sets nothing up. Ruby's own (`$stdout`, `$0`, `$LOAD_PATH`, `$-w`,
  `English`'s `$PROCESS_ID`: `facts::is_rubys_global`) are none. Not yet: links are not per branch (a field given a new
  object in one branch of an `if` loses its links after it) or per object (`a.reset` ends what `b` holds too, and so
  does a second `initialize` run unlinking what both linked), attr and index targets of a destructuring
  (`self.x, h[k] = a, b`), a method's `*args` as a new array (it holds the arguments, so `args << x` updates them; a new
  array needs `run(*args)` and `super` to hand on its elements, not the array), `method_missing`, `module_function`,
  `included` hooks, procs and lambdas held in a value (`-> { }`), a key of `params` optional or not by how it is
  read (the first read decides: `params[:post]` before `require(:post)` makes both `post?`), and a block's `next`
  and `break`.
- Tier 1: oxc (`oxc_parser`, `oxc_semantic`, `oxc_resolver`), per-file facts.
- Tier 2: TypeScript 7.1's native `tsc --api`, driven from Rust (`crates/flowmap-lang-ts/src/tsgo.rs`). No Node at
  runtime: the Tauri app packs the pinned compiler folder as a resource (`npm run bundle`). Protocol: MessagePack frames
  `[type, method, payload]` over stdin/stdout (named pipe via `--pipe` on Windows, which Windows CI runs),
  JSON payloads. Unversioned, so the binary is pinned to `sidecar/package.json`'s exact TypeScript version.
  Positions are UTF-16 code units; convert oxc byte offsets with `tsgo::utf16_offset`. Paths are sent without
  Windows' verbatim prefix (`for_tsc`): tsc finds no project at `\\?\C:\…`.
  Never pass `--runExternalCode`.
- Pipeline: 1 per-file facts → 2 sidecar resolution → 3 framework rules (React) → 4 function summaries →
  5 use-case slicing → 6 exchanges, identity, annotations, balance.
- Closed boxes are computed from the function-level trace, never re-analyzed. Incremental result must equal a full rebuild.
- Config: `.flowmap/` TOML at repo root (sorted keys, one entry per line).
- Test corpus: excalidraw @ `4372494d` (acceptance: Export as PNG), hono 5.0.0 @ `f2d1868` (acceptance: app.fetch),
  express 5.3.0 @ `43fca52` (acceptance: res.json), cal.com @ `ae027bb` (acceptance: reserveSlot),
  hedge @ `8ebde9f` (acceptance: hedge build; also a time bound), Flowmap itself @ `d3ab621` (acceptance: flowmap analyze,
  Rust, `FLOWMAP_SELF`), Lobsters @ `063b69dc` (acceptance: submit story, Ruby, `FLOWMAP_LOBSTERS`; also every suggestion
  analyzes and the story's jobs join in the system view), vscode @ `2f1e4418` (scale only: `tests/scale.rs`).

## Security rules (the analyzed repo is untrusted)

- Never execute repo content: no configs, plugins, package scripts, git hooks or git config. Never spawn `git`; use gix read-only.
- All reads and writes go through a workspace-scoped filesystem (cap-std). Never write through symlinks: temp file + atomic rename.
- 1 MB per-file cap. IPC takes node IDs, never paths. Strict CSP; Markdown rendered without raw HTML; escape every export.
- Tier 2's `tsc --api` runs without `--runExternalCode` (no tsconfig plugins) and never installs dependencies.
  Install JS tooling with `--ignore-scripts`.

## Build order

1. Scaffold, CI on three platforms, cargo-deny. **Done.**
2. Fixture harness: typecheck, canonical trace, diff, bless, two tiers, PENDING list. **Done.**
3. Tier 1 oxc facts, then Rules 1, 2, 4 → `exchanges/basic`, `identity/rename`, `annotations/projections` pass. **Done.**
4. Rules 3 and 5 (stores, mutation through callees). **Done.**
5. Rules 6 and 7 (actors, delivery, JSX, hooks, callback props): **done** in the Tier 1 walk.
   Tier 2 via native tsc: **done** for callback props typed by declaration (`tier2/typed-callback-prop`).
6. Rules 8–10 (slicing, gaps, closed boxes). **Done**: all fixtures pass; `fixtures/PENDING` is empty.
7. Acceptance on excalidraw: **done**. `fixtures/acceptance/excalidraw-export-png/checks.txt` holds the three checks
   (required lines and edges, forbidden boxes, allowed gaps), not a full golden. The ancestor updates it once
   showed are fixed by Rule 5.6 (a caller updates only data it had before the call).
   Tier 2 needs excalidraw's dependencies (`pnpm install --ignore-scripts`): without them the literal type of
   `EXPORT_IMAGE_TYPES.png` is unknown and the SVG branch stays in the slice.
   Hono `app.fetch` (`fixtures/acceptance/hono-fetch/`): **done** at both tiers. Run with
   `FLOWMAP_HONO=/tmp/hono` (clone hono, check out `f2d1868`, `pnpm install --ignore-scripts`; Tier 2 uses
   `tsconfig.build.json`). It added Rules 1.11 (classes: private members, getters, setters, constructors,
   objects made by `new`, calls through fields: the code's values plus a gap), 1.12 (IIFEs, hoisted functions,
   recursion, rest parameters, calling an element of data), 2.9 and 8.7 (`catch`, `.catch`, `finally`).
   `gaps-only unbalanced <box>` allows a box's unbalanced gap. Getters now run in excalidraw too.
   Express `res.json` (`fixtures/acceptance/express-json/`): **done**, Tier 1 (plain JavaScript, no tsconfig).
   Run with `FLOWMAP_EXPRESS=/tmp/express` (clone express, check out `43fca52`; no install needed). It added
   Rules 1.13 (JavaScript sources, CommonJS `require`/`exports`, module objects `res.send = function`,
   `Object.create(X.prototype)`) and 6.8 (a sink names its actor: `node:http` ServerResponse goes to Client).
   Fixture stubs for Node live in `fixtures/_stubs/node-http.d.ts`.
   cal.com `reserveSlot` (`fixtures/acceptance/calcom-reserve-slot/`): **done**, Tier 1 from the repository root
   (about 5,000 files in about 0.7 s; Tier 2 would need its dependencies and generated Prisma client). Run with
   `FLOWMAP_CALCOM=/tmp/cal.com` (shallow clone at `ae027bb`). The fixture's `catalog.toml` names
   `@calcom/prisma`'s PrismaClient. It added Rules 1.14 (workspace packages by `package.json` name), 1.15 (written
   types, field types, catalog lookups by type with `*`, optional chaining), 2.10, 3.8 (constructor writes are
   initialization) and 8.8 (requests to actors are outputs). `gaps-only none` allows no gap.
   Private monorepo trial (the user's own repo: not vendored, no acceptance test, never named here): a queue
   stage's `handle`, Tier 1, about 0.5 s over 3,240 files; reaches OpenAI and the Database. It
   added `export default` as an export, package entries from `package.json` (`dist/` read as `src/`), Rules 1.16
   (injected objects: a field's one `new` class or its written type), 1.17 (functions handed to unseen callees
   run), 1.18 (array destructuring, `Promise.all`) and 6.9 (tagged templates are calls). Fixture
   `exchanges/injected-clients` carries them. The repo is read only; nothing from it runs.
   Names from the app (Rule 2.11): the Inspector's Rename, while tracing a datum, names it on every line and
   saves `"box=local" = "name"` under the use case in `.flowmap/names.toml` (Flowmap writes it, atomically).
   Core: `flow::Names`, `Model::{rename, name_key, label_of}`, `Options.names`; CLI `--names <file>` takes
   one use case's flat table; fixtures may carry `names.toml` (identity/names-from-the-app, tests/names.rs).
   One site, many callers (Rule 2.12): data one expression makes in different call paths share a label unless a
   single line (an exchange, or what one datum is made from) holds two of them, so a box's insides show once.
   Lineage keeps them apart. the private monorepo 873 to 438 lines, excalidraw 1,422 to 549, same box-to-box edges.
   One call, many callers (Rule 1.19): exchanges keep their call site; the same call reached by several call
   paths (same boxes, same condition) is one line with the union of what each gave and got.
   Private monorepo API trial (a Fastify route): an entry with `site` and no `event`
   names any function made on that line (Rule 6.10, fixture actors/route-handler); `[[callback]]` catalog entries
   run the function a call is given with a value of the receiver's type (Rule 6.11, Prisma `$transaction`,
   fixture actors/transaction). Rule 6.12: `[[handler]]` (parameter types for a function a framework will call)
   and `[[fluent]]` (returns its receiver) catalog entries; typed lookups also on call results; a catalog module
   matches its own paths. Built-in Fastify entries: the Client gets what `reply.send` delivers (actors/fastify-reply).
   A handler parameter whose type has a sink method (the reply) is not something the actor gives.
   Private monorepo CRM delivery trial: a field's written type types what is read from it (destructured
   config clients), workspace types are named by package for the catalog (`@acme/crm` Providers), and
   output fields (Rule 2.13): a key with different values across returns is one datum for the actor
   (actors/crm-delivery).
   Finding use cases (Rule 6.13): `flowmap_core::suggest` reads the code for route registrations (Client,
   site `file:KEY`) and queue stages (`handle(job)`, Queue), skipping tests; `flowmap suggest <src>` prints
   them; the app's "Find use cases" lists them and Add appends to `.flowmap/use-cases.toml` (atomic, creating
   `.flowmap/` if needed). Sites can name a handler by the key of the call it is handed to. Every suggestion on
   the private monorepo (161) analyzes; that run found literals the trace couldn't hold (identity/odd-literals).
   Returned choices (Rule 2.14): `return c ? a : b` is a or b (not bound choices, not constants-only), null and
   undefined drop out of a function's result, and data a box returns from different statements are alternatives
   that share a label (identity/returned-choices). One trial stage went from 802 to 716 lines.
   System view (design: System view): `Model::touches()` lists a use case's exchanges with actors (with the catalog
   function); `flowmap_core::system::system` joins use cases into one View, a Prisma model per actor
   (`Database.orderReview`), each use case a `BoxKind::UseCase` box `case:<id>`. App command `system_view`
   (Tier 1, all use cases); the picker's "System: all use cases"; opening a case box runs that use case.
   CLI `flowmap system <src> --entry …`. Queues are named: a stage's from its class's `name` (string, const or
   enum member, read as text: `stage_queue`), a job's from the name its queue client was read by, through
   parameters and fields (`arg_paths`, `param_paths`, `field_paths`), kebab case, suffix match when unique
   (`system::join_queues`). Test tests/system.rs on fixtures/system/project. the private monorepo: 15 of 19 named
   producer queues reach their stage.
   Stage events (wiring): `suggest` also finds `x.on("<stage>:completed"|":failed", handler)` (Queue, site
   `file:<stage>:<event>`); a site handler by call key may be any function the call is handed, made elsewhere
   (`handlers.filterCompleted`, read by `peek_fn` without running anything). Such a use case consumes `<stage>`
   (`event_of_site`). A site handler's setup runs whole, and its own effects, gaps and deliveries are dropped
   (case-0 exchanges kept only for what they compute: `lineage`). Shared setups: `flow::setup` collects the
   handlers of every wanted site, `flow::finish` runs one site's on a clone (`Run` is Clone; a clone has no
   Tier 2 compiler, `TsgoSlot`). `run` goes the same way for a single site, so a use case reads the same alone
   and in `analyze_many`, which groups site entries by entry and actor (`run_sites`; test in tests/system.rs).
   Parameter paths are per call: a call with no path for a parameter clears the last one's; a string argument
   is its own path. Rule 1.21: an object literal a function
   returns keeps its functions callable through the datum (`fn_fields`), and when destructured from it
   (`const { mark } = useMarker()`, fixture react/hook-callbacks). Destructuring defaults that name a
   function apply when the key is missing. Rule 6.14: a `[[sink]]` may name its target argument (`target_arg`),
   and `module = "*"` matches a method on a value the code was handed (`context.dispatch(QueueName.X, job)`);
   targets read by `Enum.Member` resolve to the enum's value (`queue_name`), through parameters and object
   properties (`arg_field_paths`). Fixture actors/stage-events, tests/system.rs, tests/suggest.rs.
   the private monorepo (215 use cases with the dispatch sink in its catalog): 31 of 53 queues linked (was 15 of 48);
   unlinked consumers are mostly cron schedules. With shared setups: 33 of 53 linked, 9 s on two cloud cores
   for all 215 (17 s when each stage event ran `main` itself); one stage event alone takes about 1.7 s. Route
   handlers by key now get their catalog parameter types again (Fastify reply is the way back, not given).
   Search (design: Search): `view::search(model, tree, query, limit)` ranks boxes (label, a function's method
   name, then its path) and data (label, then a name the code gives it) case-blind: whole name, starts with,
   holds, elsewhere. A datum's box is where it is made, else the code box that first passes it. `Tree::reveal`
   opens a box's containers. App commands `search` and `reveal`; the webview's search box (`/` or Ctrl/Cmd+F,
   arrows, Enter) reveals, centres at most 1.1x (`MAX_FOCUS`), selects, and for a datum traces it. In the system
   view the webview filters its own boxes. CLI `analyze … --search <q>` prints hits, `--reveal <id>` opens a
   box's containers. Checked in Chromium against a mocked IPC with a private monorepo's API route; not yet in
   the Tauri window.
   Comparing commits (design: Comparing commits): feature `git` (gix 0.80, no default features, `revision`)
   adds `history::{commits, sources_at}`: objects only, repository opened `isolated` (no system, user or env
   config), links skipped, the folder walk's own filter (`workspace::is_kept`) and 1 MB cap. `Sources::from_files`
   builds sources from read files; `analyze_sources` analyzes them at Tier 1. `compare::compare(old, old_tree,
   new, new_tree, open)` matches exchanges between the same two boxes by data names without numbers: same both
   ways = unchanged, a leftover pair = changed, the rest added or removed; boxes whose annotations or gaps differ
   are `changed`; closed boxes with a difference deeper inside (diffed with every box open) are `inside`. App
   commands `commits` and `compare(rev, open)` (rev must be a hex id); both sides Tier 1 (the app's Tier 1 "now"
   is made again per generation when the shown analysis is Tier 2), cached in `App.earlier`. The webview's
   "Compare with" picker marks boxes and lines (green new, amber changed), shows "was …" on changed lines and
   lists what is gone in the side panel; it matches exchanges by `xkey` (asker, answerer, data), not by id.
   CLI `commits <src>`, `compare <src> --entry --rev [--open|--reveal] [--json]`. Fixture fixtures/compare
   (`use-case.json`, so the fixture walks skip it), tests/compare.rs (builds a two-commit repository with git).
   Fixed on the way: the old label placer could move a label to the same place for ever (hono's fetch with
   hono-base.ts open hung the webview); ELK places the cards now (see Webview).
   Jumping to the code (design: Jumping to the code): each flow `Exchange` keeps the call it was made in (`Run::cur`,
   set around every `call`; `site` wins) as `line` = `rel:line` at the end of the run; `Model::code_of(box)` (a
   function where it starts, a store where its name is first written, a file at line 1) and
   `Model::calls_between(fold, asker, answerer)` (sorted by file and line). App: `code_places(target, open)` and
   `open_code(target, open, nth)` take a `CodeTarget` (`box` id, or a `line`'s asker and answerer), never a path;
   `open_code` finds the place again, checks it with `editor::inside` (inside the source folder, no `..`, no link,
   a file) and hands one URL or path to `open` / `xdg-open` / `rundll32` as a single argument. Editors by URL
   scheme (`editor::EDITORS`: vscode, cursor, idea, webstorm, zed, default), chosen in the inspector and kept in
   the store's `settings` table. Webview `CodePlaces` in the inspector for a box or a line. Paths lose Windows'
   verbatim prefix (`editor::plain`). On Windows nothing registers `idea://` or `webstorm://`, so those run the IDE's
   launcher (`idea64.exe --line N <file>`, `editor::find_ide`: the installer's and Toolbox's folders, newest `.exe`,
   no links, never a `.cmd`).
   Hedge `hedge build` (`fixtures/acceptance/hedge-build/`): **done**, Tier 1 from the repository root. Run with
   `FLOWMAP_HEDGE=/tmp/hedge` (clone hedge-lang/hedge, check out `8ebde9f`; nothing to install); it also fails over
   `FLOWMAP_HEDGE_SECONDS` (default 60, CI 180). The walk entered a function once per call path, which is
   exponential on a compiler (the analyzer ran out of memory). Rule 5.1 summaries (`flow/summary.rs`): a call reuses
   an earlier walk when it is the same call, through the same last `summary::CONTEXT` (3) calls, in the same use
   case, with arguments made alike (`summary::ident`: where a datum was made and, recursively, from what; kept in
   `Run::idents` and forgotten, with everything worked out from it, when its deps change). Reuse maps updates and
   deliveries onto this call's arguments (`replay`, `remap`), gives again what the walk journalled below the call
   for its data (`Effect`, `Run::journal` while `recording`; lines by `summary::Line`, once per line), and remaps
   returned closures; the key holds the function's definition and which arguments are one datum, in the order they were made (`summary::aliases`; exchanges/reused-arg-order; a result's made data with a class must still come after given data, `made_after_given` over `Summary::made`, exchanges/reused-made-order, reused-made-order-nested;
   fixtures mutation/replayed-effects, mutation/nested-replays, stores/reused-constructor, identity/reused-closures,
   identity/aliased-arguments); arguments pair by their idents as each call began (`Summary::idents`, `summary::Began`; no
   partner, no reuse), what the walk made gains each reuse's inputs where they would be labelled apart (`Summary::inputs`, `Run::apart`), and walks that make or are given
   data with `fn_fields`, or return closures past `MAX_SHAPE_DEPTH`, are not reused (identity/reused-results,
   identity/reused-getters, identity/getter-arguments, identity/mutated-arguments); parts pair their wholes (`pair_wholes`),
   and parameter types (`Effect::Typed`), nested reuses' inputs (`Effect::Inputs`) and queues named by receiver
   (`Run::receivers`) are given again (actors/reused-reply, mutation/reused-parts, identity/nested-inputs, tests/system.rs); arguments
   must dispatch alike too (`summary::dispatch`: type, class, 2D context; actors/reused-types), and remapped parts keep their
   context and class (mutation/reused-context); what the walk made is one datum for every such path,
   so twins made alike are no longer numbered apart (fixtures identity/made-alike, mutation/reused-summaries;
   hono's `notFoundHandler -> Context.text` line changed). Walks that met a depth or inline limit or handed out
   handlers are not reused, nor are walks where their depth below the call no longer fits (`summary::Reach`; limits/reused-depth), or whose returned made data (closures' captures and nested reuses' results too, `made_carried`) have since learned a sink's type, class or context (`Summary::made`, `made_state`; actors/reused-made-learned, reused-made-class, reused-made-captured, reused-made-nested, reused-made-members, reused-made-member-class, reused-made-parts); props reads count as store reads (react/reused-props), and a box changing or adding to data it created is an effect (`Effect::Deps`; mutation/reused-closure-deps, reused-accumulator); data reused walks below a call made stay below it (`Frame::made_below`, `summary::Spans`; mutation/reused-made-updated); ones that met a recursion cut-off only while that box runs (`needs`), and none while a box it entered runs
   (`Summary::entered`, `Run::entered`; exchanges/reused-cycles) or while a store it read dispatches otherwise
   (`Summary::reads`, with the queue key it holds, `store_state`; actors/reused-store-types), while a store a sink named a queue by
   names another (`Summary::queues`; system/queue-held, system/queue-returned), or while a part it reached of its data, parameter
   destructuring included (`Run::binding`), dispatches otherwise than first found (`Summary::parts_read`, `summary::Found`,
   `counterpart`; actors/reused-part-learned, reused-param-parts, reused-send-then-learn, reused-nested-send-then-learn); remade parts dispatch as the walk left them
   (`Summary::parts`, `Remap`; actors/reused-part-types). Shapes keep their data's order (exchanges/reused-union-order); field paths
   are journalled (`Effect::FieldPath`) and replayed lines keep their queue unless the receiver moved
   (system/queue-rewritten, system/queue-switched; one line per receiver, system/queue-receivers). Node modules' default imports are the module
   (`is_node_module`, actors/node-default-imports). Copying what a
   reused walk made per path was tried and is the exponential again. `FileSystem` and `Terminal` actors in the
   built-in catalog (Rule 6.8, fixture actors/node-cli). Effects, lines and inputs are kept once
   each (`summary::Table`; journals and summaries hold numbers). About 60 s and 8.6 GB.
   Speed: `flowmap_core::analyze_many` loads once and walks many entries, each of up to four threads with its own
   parse of the shared text (the oxc AST is not Sync). 161 use cases of the private monorepo: 45.7 s to 3.7 s on two cores,
   same output. The app caches the system view until a file changes, the project reopens, or a name is given.
   vscode scale benchmark (`tests/scale.rs`, `FLOWMAP_VSCODE=/tmp/vscode cargo test --release --test scale`):
   cold Tier 1 of the whole checkout, 16,572 files in about 4.2 s with 2.0 GB peak (2-core Linux). It fails above
   10 s or 3.5 GB (`FLOWMAP_SCALE_SECONDS`, `FLOWMAP_SCALE_MB`). Memory is the parsed trees kept for the walk;
   parsing only what a use case reaches is the lever if it matters.
   Unknown outside calls (design: Teaching Flowmap, PR 1 of 7): the walk lists calls into outside packages that no
   catalog entry covers where it gives up on them (Rule 1.6), not as gaps: `Model::unknown_calls()` (site, box, candidate
   keys narrowest first: `OpenAI.responses.create`, `OpenAI.responses.*`, `OpenAI.*.*`), `unknown::group` across use
   cases (sites, use cases, calls each key matches), CLI `flowmap unknown <src> --entry …`. `[[ignore]]` catalog entries
   dismiss a call. Globals, workspace modules and methods of the code's own values are not listed, except a method a
   workspace interface declares that nothing runs, named by package and type (`@acme/crm` `Providers.crm.createDeal`,
   `Workspace::declares_method`; Rule 1.20, tests/unknown.rs on actors/crm-delivery). `import * as x` is now
   recorded as an import (`name = "*"`, as `require` was). Fixture fixtures/unknown/project (`use-case.json`),
   tests/unknown.rs. The app watches `.flowmap/` and reads the project again when a `*.toml` there changes
   (`project::is_config`, `Project::same_settings`): only a real change replaces the settings, sends `flowmap://project`
   and re-runs; a file that does not read keeps the old settings and says why.
   Teaching a call (design: Teaching Flowmap, PR 2 of 7): `catalog::Teach` (sink, exchange, callback, fluent, ignore)
   writes one table (`to_toml`, values quoted by the TOML writer, the note one comment line) and reads one back
   (`Teach::parse`, through `Catalog::parse`); `Teach::covers` matches as the walk does. Unknown calls carry `callee`
   and `args` as written (`unknown::one_line`, 400 characters at most). App: `teach::{preview, reach}` (both sides
   Tier 1, compared; whether the starting call is still unknown; calls, files and use cases per key), commands
   `unknown_calls`, `entry_toml`, `preview_entry`, `key_reach` (every use case once, kept in `App.across` beside the
   system view), `save_entry` (`project::append_catalog`, atomic, the whole file must parse). Webview: `model/teach.ts`
   (effects in words, none chosen at first; `entryOf`, `saveBlock`), `TeachPanel` (arguments clicked in the code,
   scopes with their reach, a TOML view), Diagnostics lists the calls with Teach, `useTeaching` shows the preview on the
   canvas with Compare's marks (`Since.commit` is now `Pick<Commit, "short" | "title">`), boxes do not open in it,
   and an update lets it go.
   Catalog panel (design: Teaching Flowmap, PR 3 of 7): the walk records each catalog entry it applies (`catalog::Hit`:
   site, kind, the entry's own key, box; `Model::catalog_hits()`; TS name `CatalogHit`, since search has a `Hit`).
   App: `project::{catalog_rows, builtin_rows, remove_catalog_entry, replace_catalog_entry}` through `toml_edit` (comments
   and order kept, the comment above an entry goes with it; a removal is refused when the entry at that place no longer has
   the key the person saw), `teach::{Facts, uses, provenance}` (`App.across` now holds each use case's unknown calls and
   hits, and whether every use case ran; mutators are not recorded, so they are never stale). Commands `catalog_entries`,
   `remove_entry`, `replace_entry` (one write: the old entry out, the new one at the end), `provenance`. Webview:
   `model/catalog.ts`, `CatalogPanel` (project menu's Catalog: by package, All/Stale/Dismissed, built-ins folded and
   read-only, Remove confirmed), Edit reuses `TeachPanel` (`initial`, `editing`: saved without a preview),
   `FromCatalog` in the inspector, and the `?` mark on a box making unknown calls (`unknownOf`, `holderOf`: the core's
   `view::chain` in TypeScript).
   Find use cases (design: Teaching Flowmap, PR 4 of 7): suggestions carry their workspace package (`Suggestion.package`,
   `Workspace::package_at`) and, in the app, the use case already added for them (`added`). `analyze_each` (core) hands
   each result on as it is walked and skips the walks not started once `stop` is set; `analyze_many` is built on it.
   App `find.rs`: `Rank` (actors, the starter first; queues jobs go to; exchange lines) and `Trying` (a suggestion run
   once at Tier 1 over the whole folder with the project's catalog, kept in `App.trying` so its boxes open). Commands
   `try_suggestion(id, open)`, `stop_trying`, `add_use_cases(ids)` (`project::append_use_cases`, one write, nothing
   written when an id is taken or repeated), `rank_suggestions(onRank: Channel<Ranked>)` (a newer ranking or
   `stop_ranking` stops it; so does a closed channel). Webview: `model/suggest.ts` (groups, ranking order, small flows
   under 3 lines last, `toggled`), `useTrying`, `useRanking` (stops when the panel closes), `SuggestionsPanel`.
   Entry points (design: Teaching Flowmap, PR 5 of 7; Rule 6.15): `[[entry_point]]` catalog entries in three forms,
   `call` (module, function matched on the callee's tail, `handler` and `title` arguments, actor), `file` (`files` glob,
   `exports`) and `jsx` (`props`, DOM events on lowercase elements). `suggest::suggest_with(src, catalog)` reads them
   (the app passes the project's catalog); built-ins cover node-cron, node-schedule, tRPC, Next.js `app/**/route.*` and
   `on*` props. At a file's top level only named handlers are found. A call an entry point names is not an unknown call.
   `Teach::EntryPoint` (call form only); the webview's "Registers a function that runs later" effect (`whoLabel`).
   Catalog rows of the file and jsx forms are named by their pattern (`project::key_of`). Fixture suggest/entry-points.
   Start a use case here (design: Teaching Flowmap, PR 6 of 7; Rule 6.16): `UnknownCall.starts` (core `unknown::Start`:
   the argument, its entry, a key or line site as the walk finds sites). App `start.rs` (`StartFrom` box or call, `Draft`,
   `id_for`, `table` beside the use case on screen); commands `draft_use_case`, `start_use_case` (Rust reads the entry from
   the analysis; the webview sends ids), `rename_use_case`, `remove_use_case` (`project::{rename_use_case,
   remove_use_case}`, toml_edit, comments kept). Webview: `model/start.ts`, `StartPanel`, `UseCasePanel` (the toolbar's ⋯
   beside the picker, a native select), Start in the Inspector for a function box and in Diagnostics per handed function.
   `Suggestion::to_toml` now writes `event`. Fixture start/project, tests/start.rs.
   Upkeep (design: Teaching Flowmap, PR 7 of 7; Rule 6.17): `flowmap_core::check` (a lookup, not a walk: `Health` with
   `problem`, `candidates` from names in the code, `key_site` for a line site a key would keep). App `upkeep.rs`
   (`Repoint`: a candidate by place, a box on screen of the same folder, or the key site; `declined` settings key, so a
   key site is offered once), commands `check_use_cases` (each folder once, kept in `App.health`), `try_repair` (a
   `repair:<case>:<nth>` try, as a suggestion's), `repoint_use_case` (`project::repoint_use_case`), `decline_key_site`.
   Webview: `model/upkeep.ts`, `RepairPanel`, the toolbar's "N use cases need attention" and marks in the picker,
   "Point … here" in the Inspector; checked when the project is read and after each update. Fixture upkeep/project.
   Schedules (Rule 6.18): a `[[sink]]` may name its options argument (`repeat_arg`); an add whose options have `repeat`
   (inline, or in an object a function returns) is a Scheduler use case, site `file:<queue>:schedule`, kept by `finish` from
   the shared setup (`Scheduled`, `keep_schedules`). Built in: bullmq `Queue.add`. `suggest::Schedules` finds them without a
   walk (also check.rs's keys). A `new` value is made for its first argument's name (`made_by`, read by `queue_key`); a sink
   on a workspace interface's method covers the classes that implement it (`Workspace::implemented`, `receiver_sink`), and
   `add` there is a sink, not a mutation. Subpath exports (`@acme/queue/memory`) resolve (`subpath_entries`). Fixture
   actors/schedules, tests/system.rs, tests/suggest.rs. The private monorepo with `repeat_arg = 2`: 21 schedules, 47 of 50
   consumed queues linked (was 33).
8. Tauri app shell (`crates/flowmap-app`): **first version done**.
   - Core: `flow::run` returns a `Model`; `Model::trace(fold)` writes the trace for any set of open boxes
     (levels are folds). `view::{Tree, view, path}` turn it into what the webview draws.
   - Shell: commands `startup`, `open_project` (native picker in Rust), `analyze`, `toggle`, `datum_path`; they take
     use-case and box ids, never paths. Use cases come from `.flowmap/use-cases.toml`; every path in it must stay
     inside the project.
   - Webview (`ui/`): Vite, React, React Flow, ELK in a worker. Each open box is laid out on its own, so long
     chains wrap. One line per asker and answerer (`model/links.ts`), its card an inline ELK label (ELK leaves
     room only for a label with text). A line that leaves an open box goes through a port on its border; each
     piece is routed in its own box and `readLayout` joins them, so lines go round boxes. ELK fails on some
     graphs that wrap and carry labels: those are laid out again without wrapping. `layout.test.ts` runs real ELK
     and checks no line crosses a box and no card covers a box or another card. The SVG export takes the same
     routes and cards (`export::Line`).
   - Types: `ui/src/bindings.ts` is generated from the Rust types with ts-rs (core feature `ts`). A test fails
     when it is stale; `FLOWMAP_BLESS=1 cargo test -p flowmap-app bindings` rewrites it. ts-rs, not tauri-specta:
     tauri-specta is still a release candidate, and the commands are few enough to wrap by hand (`ui/src/backend.ts`).
   - Bundling: `npm run bundle` (in `ui/`) runs `scripts/stage-tsc.mjs`, which copies the pinned compiler folder
     from `sidecar/` to `crates/flowmap-app/tsc/` (git-ignored), then `tauri build --config tauri.bundle.json`
     packs it as a resource. tsc needs the `lib.*.d.ts` beside it, so it is a resource folder, not an
     `externalBin`. The app uses the packed copy, else `sidecar/`'s. On macOS the packed tsc is not signed yet.
   - App icons: `node scripts/make-icons.mjs` (macOS) makes every file in `crates/flowmap-app/icons/` from the SVG
     masters in `icons/source/`: the mark drawn large, and small (heavier strokes) for 32 px and below; macOS's
     padded tile for `icon.icns`, a full tile for the rest. A white F on the dark `--bg`, its datum dot in
     `--select`'s dark blue (`#6ea6ff`). Edit the SVGs, never the PNGs.
   - CI's `bundle` job builds installers on all three platforms on main and by hand (not on pull requests).
   - `ui/package.json`'s `tauri` script runs from `crates/flowmap-app`: the CLI finds `tauri.conf.json` from there.
   - Live updates: `analyze` starts a watcher (notify) on the whole project, since the compiler reads files outside
     the use case's folder. Each folder is watched on its own, skipping `node_modules`, `dist`, `build`, `target`
     and hidden folders (`tsgo::skipped_dir`): a recursive inotify watch would take one watch per dependency
     folder. New folders are watched as they appear. Source changes (`tsgo::is_source`), quiet for
     300 ms, re-run the whole analysis in the background; each run takes a generation number and a stale one is
     dropped. The webview gets `flowmap://updated`, calls `refresh` with its open boxes, and keeps camera,
     selection and trace. A failed run leaves the previous diagram up.
   - Kept compiler: the app keeps one `tsc --api` session (`App.compiler`) between re-analyses and passes it the
     changed, created and deleted files (`Tsgo::update`, `updateSnapshot` with `ensurePrograms: true`; without it
     the snapshot stays stale). Opening tsc is about 750 ms of a fresh run; with it kept, a save on excalidraw
     redraws in about 220 ms in the release app (target: under 500 ms). Opening a project or use case starts a
     fresh compiler. `tests/incremental.rs` and `excalidraw_with_a_kept_compiler` check that the kept compiler's
     trace equals a fresh one. Oxc still re-parses every file (about 70 ms). A changed `tsconfig*.json` or
     `package.json` (`FileChanges::touches_config`) starts a fresh compiler instead.
   - Incremental equals rebuild: `tests/incremental.rs` also runs seeded random sequences of edits, creates,
     deletes, renames and restores on every fixture, comparing with a fresh analysis after each step
     (`FLOWMAP_SEED`, `FLOWMAP_STEPS`). `tests/replay.rs` replays 50 excalidraw commits into a kept compiler:
     prepare with `scripts/replay-prep.sh /tmp/excalidraw /tmp/replay 50` (dev-only; it runs git on the corpus,
     flowmap never does), then `FLOWMAP_REPLAY=/tmp/replay [FLOWMAP_REPLAY_EVERY=1] cargo test --release --test
     replay`. The checkout needs the history (`git fetch --deepen=50`). It passes comparing after every commit;
     7 of the 50 commits change a config and reopen the compiler.
   - An entry whose `site` names no handler is an error (`SiteNotFound`), not an empty diagram: line sites move
     when code above them changes, and the app then keeps the last diagram and shows why.
   - `FLOWMAP_TIMING=1` prints the time of each stage (load, parse, index, tsc open, walk, sources).
   - Diagnostics (`flowmap-model/src/diagnostics.rs`, on every `Model`): files read, files that do not parse (first
     error and line), workspace imports and how many resolve (assets such as `.json` and fonts are not counted),
     outside packages, and each stage's time. The app's Diagnostics button shows them with the view's gaps.
   - A file mid-edit: when a re-analysis finds a syntax error and a diagram is on screen, the app keeps that last
     good diagram, marks it Stale and says which file and line; the next clean save replaces it. This is the
     design's "keep last good facts" at the level of the whole diagram, not per file.
   - The watcher reads every `.gitignore` it meets while listing folders (plain file, at most 1 MB, data only, via
     the `ignore` crate): ignored folders are not watched and ignored files do not trigger a re-analysis. The
     analysis itself still reads every source under the use case's folder.
   - `.flowmap/use-cases.toml` and `.flowmap/catalog.toml` may start with `version = 1` (`project::FORMAT`); a
     newer version is refused with a message to update Flowmap.
   - Change pulse: after a save, `changes` (`ui/src/layout.ts`) compares the old and new view: new boxes, boxes
     whose annotations or gaps changed, and exchanges that are new or carry other data (matched by what they say,
     not their index). Those get a blue halo that fades over 3.5 s; with reduced motion, a plain blue outline.
   - Outline (`ui/src/components/Outline.tsx`): the Diagram/Outline switch shows the same view as a WAI-ARIA tree for
     the keyboard and screen readers. Boxes nest as they do in the diagram (actors first), each followed by the
     exchanges it asks. Up/Down move, Right opens a box or steps in, Left closes it or steps out, Enter selects
     (the inspector follows), Home/End jump.
   - Saved views (`src/store.rs`): personal view state in `views.sqlite` in the app data folder, never in the repo.
     Per project root: last opened, last use case; per use case: open boxes, camera, selection. The webview saves
     400 ms after the view stops changing; `analyze` returns what was saved; `startup` reopens the last project.
   - Chrome: one 48 px toolbar (`TopBar`; menus on `Menu`, a WAI-ARIA menu button), the status strip on the canvas
     (`StatusStrip`, the live regions), zoom controls and a dot grid on the canvas, and a side panel resizable by a
     `role="separator"` handle. The panel's width and whether it is shown are per user, not per project: the
     webview's `localStorage` (`model/panel.ts`, read as untrusted text), not `views.sqlite`.
     The toolbar's controls are quiet (no border or fill at rest): the mark, the project's name as a menu (Open folder,
     Find use cases), the use case, search, Diagram/Outline as a segmented track, Compare (a chip with × once a commit
     is chosen), a hairline, then Diagnostics (its gap count in red), Export, More (updates) and the panel toggle. At
     1100 px the project, Compare and Export show only their icons. At 960 px (`useNarrow`; below it the actions and a
     use case no longer fit beside search: `bars.test.ts`) search becomes a button that opens the field over the
     toolbar (`/`, ⌘K; `isSearchKey`), the modes one toggle, and Export moves into More. The side panel stays
     docked (floating it hid the zoom controls and minimap, and the camera centred boxes behind it). The window's
     minimum width is 660: the canvas keeps its 400 px beside the narrowest panel (`panel.test.ts`).
   - Semantic zoom (`model/zoom.ts`): Overview below 0.45 (glyph and title, a red gap corner, a count pill per
     card, a minimap from 40 boxes), Reading to 0.9 (data only, a condition as a diamond), Detail above. Levels
     only hide (opacity, visibility), so the layout never changes; selected and traced items always show Detail.
     The canvas keeps the zoom in `--zoom` (set in `onMove`, no React render) for what Overview draws at screen size.
   - Motion and hover (`model/motion.ts`): resting 150 ms on a closed box dims what it does not touch to 35%
     (`focusOf`: the box, its lines, the boxes at their other ends and their containers); the pointer on a card
     lights its line. A line flows (moving dashes) while traced, selected or hovered, its arrowhead in the state
     colour (`lineState`; markers in Canvas's `ArrowMarkers`, since a marker takes its colour where it is defined).
     Opening or closing a box glides the boxes for 220 ms with the camera while the lines wait hidden
     (`shouldGlide`). Reduced motion snaps everything (`motionMs`) and a flowing line is a still blue one.
   - Exports (`flowmap-model/src/export.rs`): the current view as Markdown with Mermaid, SVG or JSON. The app's Export
     menu asks where to save in Rust and writes through a temp file and rename; for SVG the webview sends only the
     box and label positions it drew. The CLI writes Mermaid, Markdown or JSON with `--format`. Names are untrusted:
     Mermaid ids are generated and labels entity-escaped, with no `click` or links; the SVG has no script,
     `foreignObject` or links. Tests feed both hostile names.
   - Cold start: a new compiler starts on its own thread while oxc loads, parses and indexes (`analyze_keeping`
     leaves it in the app's slot). Opening excalidraw takes about 1.0–1.2 s in the release app, almost all of it
     tsc. No per-file fact cache and no parallel parse: oxc's trees live in single-threaded arenas and the walk
     reads them directly, so a cache could not skip parsing, and parsing (about 65 ms) already hides inside
     the compiler's start. Revisit if a corpus makes parsing, not tsc, the long pole.
   - After a failed re-analysis the kept compiler stays, unless the compiler itself failed (`AnalyzeError::Tier2`).
   - Releases (from domino): changesets at the root. `npm run release:version` bumps `package.json`, and
     `scripts/sync-version.mjs` copies the version into `Cargo.toml` (workspace and `flowmap-core`'s entry), `Cargo.lock`,
     `tauri.conf.json` and `package-lock.json` as text, running nothing. Merging the bot's "Version Packages" pull
     request tags it (`.github/workflows/changesets.yml`); `release.yml` waits for main's own CI run on the tagged
     commit to pass with its Rust and acceptance jobs run, not skipped (`scripts/ci-passed.mjs`, polling the API),
     instead of running CI again, and waits through retries. GitHub cancels a job no hosted runner takes in about 15
     minutes (macOS arm64 runs short): `ci-retry.yml` runs such a run's failed jobs again, at most 3 attempts, never one
     whose jobs ran and failed (`scripts/ci-retry.mjs`). The gate judges a run by its jobs, not its conclusion: macOS jobs
     no runner took, once retries are done, pass with a warning (`judged`). A new push to a pull request cancels its older CI run.
     It makes one draft release and builds on four runners, macOS arm64 and Intel apart
     because each packs its own native tsc. `check-release` must pass before the draft is published by hand.
     CI gates its costly jobs by the files changed (`scripts/ci-changes.mjs`, a `changes` job): `rust` when crates
     other than the webview, the webview's `src/`, fixtures, `.flowmap/`, Cargo files, the toolchain or `sidecar/` change; `acceptance`
     for `flowmap-core` and acceptance fixtures; `bundle` (main only) for `flowmap-app` and `stage-tsc.mjs`. A
     change to `ci.yml` runs all; the `ui` job builds the webview on every run.
   - In-app updates (`src/updates.rs`, `tauri-plugin-updater`): the updater runs in Rust behind Flowmap's own
     commands (`update_settings`, `set_update_check`, `check_update`, `install_update` with a progress `Channel`), so
     the webview still has only `core:default`. It reads the latest published release's `latest.json` and verifies
     the download against `plugins.updater.pubkey`. Signed only when `TAURI_SIGNING_PRIVATE_KEY` and its password
     are repository secrets (`tauri.release.conf.json`). Webview: `useAppUpdate` (checks 10 s after launch and every
     6 hours unless turned off, never in `tauri dev`), `UpdateBanner` over the stage, and the More menu's "Check for
     updates" and automatic-check items; the setting is `update_check` in the store's `settings` table.
   - `freezePrototype` is off: with it on, the bundle fails to start in WebKitGTK (blank window).
9. Rust frontend (`crates/flowmap-lang-rust`, PRs [#37](https://github.com/stevethedev/flowmap/pull/37) to [#43](https://github.com/stevethedev/flowmap/pull/43)): **done**, Tier 1. Each language has its own built-in
   catalog; the walk covers Rules 1 to 6 (statics as stores, `&mut` as mutation, catalog actors); suggest finds mains,
   axum and actix routes and `tokio::spawn`; check uses the same lookups. Five fixtures under `fixtures/rust/`, compiled by
   `tests/compile.rs`. Acceptance on Flowmap itself, `flowmap analyze` (`fixtures/acceptance/flowmap-analyze/`): run with
   `FLOWMAP_SELF=/path` (a checkout of `d3ab621`; nothing to build), about 0.25 s; it fails over `FLOWMAP_SELF_SECONDS`
   (default 2, CI 10). A site's setup inputs are kept per box (`Parts.setup_given`), so a setup helper's actor reply
   balances (actors/setup-helper-reply). A `fold`'s closure takes its first argument as the
   accumulator, and a derived `Default` (`Type::default()`) is made by the box. Not yet: Rule 2.9's error path for `?`,
   Rule 5.1 summaries.
10. Groups (spec: Rule 10.6; design: Groups): **done**, read-only. `.flowmap/groups.toml` names some of one folder's
   direct children as one box (`[[group]]` name, parent, members globs, note). `flowmap_model::groups::Groups` (parse,
   `for_source` rebases project-rooted parents to a use case's folder, `holder`, `check` for stale members, missing
   parents and overlaps). `Tree::grouped` keeps them; `Tree::chain` puts `group:<parent>|<slug>` between a parent and
   each child it holds, and `fold`, `open`, `close`, `reveal` go through it (`Tree::fold` is a method now), so
   `Model::trace(fold)` and Rule 10 are unchanged. `BoxKind::Group`; `VisibleBox.note`; `View.members` (each group on
   screen and what it holds, for the webview's `holderOf`). CLI `--groups <file>` (parents from the analyzed folder).
   App: `Project.groups`, `Job.groups` and `Job::tree`, command `group_problems` (Diagnostics lists them); a change to
   `groups.toml` alone redraws without running the use case (`Project::analyzes_alike`, `Analysis::regroup`). Dashed in
   the webview (`.box.k-group`) and the SVG export. Fixture fixtures/groups/project (`use-case.json`), tests/groups.rs.
   Made in the app too (`grouping.rs`: `draft`, `written`, `removed`; `project::{append_group, replace_group, remove_group}`
   through toml_edit; commands `group_draft`, `save_group`, `remove_group`): the Inspector's "Group with siblings…", "Edit
   group…", "Remove group", Shift/Cmd/Ctrl-click to pick siblings (`model/groups.ts`), `GroupPanel`. Not yet: groups in the
   system view.

## Code rules

- Formatting: 140 columns on both sides (`rustfmt.toml`, Prettier). A formatting-only commit goes in
  `.git-blame-ignore-revs`.
- Rust lints are domino's, in the root `Cargo.toml` (`[workspace.lints]`): clippy's pedantic, nursery and cargo
  groups plus a restriction list; only `tests_outside_test_module` is left off (each `tests/` file is a crate).
  `clippy.toml` lets tests use `unwrap`, `expect`, `panic`, indexing and printing, but only inside `#[test]`
  functions: a helper elsewhere in a test file allows it with a file-level `#![expect]`.
- A lint suppression has a reason. Prefer `#[expect(lint, reason = "…")]` (it fails once the lint stops firing);
  `#[allow]` only where firing depends on the platform or on a dependency's macro (Tauri's `#[tauri::command]`
  in `flowmap-app/src/commands.rs`, which holds every command for that reason, and its event loop in `run`).
- No panics in app code. Analyzed input (source text, call arguments, tsc's JSON, trace files) is read with
  `get`, `strip_prefix`, `split_once`, `split_at_checked` or slice patterns, and a miss is an error or a gap, never
  silently skipped. An index the code guarantees is iteration, or an `#[expect]` saying why.
- Lists the analysis only adds to are `arena::Arena` (the walk's data, closures and resolved names, the
  workspace's files): `at` and `at_mut` cannot miss an index taken from the arena's length. Source text by an oxc
  span is `File::source(span)`.
- The app's state locks go through `lock()`, which recovers a poisoned lock. Thread joins re-raise the thread's
  own panic (`resume_unwind`).
- Text written to a `String` uses `write!(…)?`: functions that build text return `fmt::Result` or
  `Result<String, fmt::Error>`, and callers handle it with their other errors. Not `let _ =`, `.ok()` or
  `push_str(&format!(…))`.
- The CLI prints its output (its crate allows `print_stdout`); elsewhere output goes through return values, and
  `FLOWMAP_TIMING`'s stage times are the one `eprintln!`.
- UI: `npm run check` (types, type-aware oxlint, Prettier, knip) must pass; `ui/src/bindings.ts` is generated and
  ignored by all three.
- CI actions are pinned to a commit with the release in a comment; Dependabot proposes newer ones monthly
  (`.github/dependabot.yml`, github-actions only). Cargo and npm dependencies are updated by hand.

## Working style

- Test-first: a rule lands with its fixture passing and its line removed from `fixtures/PENDING`.
- UI logic (anything outside a component's JSX, such as `layout.ts`) lands with a vitest test beside it (`*.test.ts`).
- UI colours come only from `ui/src/styles/tokens.css` (kind, state, data; design: Visual design). A new pair of text
  and background, or of a mark and the canvas, goes in `tokens.test.ts`, which checks contrast in both themes.
  The SVG export draws in the light theme from its own copy (`export.rs`, `mod ink`); the same test checks the copy.
- Goldens are canonical; `flowmap fmt-trace <file>` prints the canonical form.
- Keep dependencies few; every new crate must pass `cargo deny check`.
