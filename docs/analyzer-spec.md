# Analyzer Spec

Dec 5, 2026 · @Steven Jimenez

The rules the analyzer follows to turn TypeScript into the data flow trace, each with a fixture and its expected output, so the analyzer can be built test-first. Companion to the [design doc](https://claude.ai/artifact/QXuXASrbZiBDk37gQz7xHd).

## How to use this spec

Each rule has a statement, a fixture and the trace the analyzer must produce from it. Build test-first: add the fixture, watch it fail, implement the rule.

```
fixtures/
  _stubs/              react.d.ts, browser-fs-access.d.ts, tsconfig.base.json
  <rule>/<name>/
    src/*.ts(x)        code under analysis
    tsconfig.json      extends ../../_stubs/tsconfig.base.json
    entry.json         { "entry": "app.ts#onSave", "actor": "User", "event": "Click" }
    expected.trace     golden trace
```

- **Fixtures are real TypeScript.** Continuous integration (CI) runs `tsc --noEmit` (TypeScript 7.1) on every fixture against the stubs only, with no `node_modules`, before any analyzer test. All fixtures below pass it.
- **Comparison is textual.** The harness sorts the produced trace canonically and diffs it against `expected.trace`; the diff is the failure message.
- **Two runs per fixture.** `--tier 1` uses oxc facts only; `--tier 2` adds the TypeScript sidecar. A line prefixed `tier2:` is expected only in the Tier 2 run; a line prefixed `tier1:` only in the Tier 1 run, and is always the `gap` that stands where Tier 2 resolved something. Unprefixed lines are expected in both. A Tier 1 run may never drop a fact silently.
- **Blessing.** `--bless` rewrites `expected.trace`; the diff is reviewed like code.
- **Scope.** One fixture exercises one rule, though its trace contains every fact the fixture produces. The reference trace under Acceptance exercises all rules together.

In the listings below, a `// file.ts` line names the file and is not part of it; line numbers in traces count from the file's real first line. `entry.json` may also carry `"event"` (the datum an event actor gives), `"site"` (`file:line` of the handler, when the entry box holds several) and `"language"` (the id of the language the code is in, `typescript`; left out, the language that reads the entry’s file).

The Rules describe the TypeScript and JavaScript frontend (`flowmap-lang-ts`). Another language’s frontend writes the same trace format, so everything drawn from a trace is the same for every language (design: Languages); `crates/flowmap-core/tests/languages.rs` checks this with a test-only language. The Rust frontend (flowmap-lang-rust) is the second; Rust frontend, below, says how each Rule reads in Rust.

## Output: the trace format

The analyzer writes one fact per line. The viewer's diagram is built from these lines alone, so anything the diagram shows must appear here.

```
line      := ["tier1: " | "tier2: "] fact
fact      := actor | exchange | annotate | name | part | gap
actor     := "actor " Name " : " reason
exchange  := "exchange " box " -> " box " : " set " -> " set [" when " condition]
annotate  := "annotate " box " : " verb
verb      := "reads " set
           | "creates " set [" from " set]
           | "updates " set " from " set
           | "delivers " set
name      := "name " datum " : " pair {" " pair}
pair      := box "=" local | "at=" file ":" line
part      := "part " datum " of " datum
gap       := "gap " box " : " kind " " detail
set       := "∅" | "{" item {", " item} "}"
item      := datum ["?"]
datum     := label ["#" n]                blob, blob#2 (Rule 2.7)
box       := file "#" function        app.ts#onSave, editor.ts#Editor.save
           | file | folder "/"        closed boxes, --level file|folder
           | "store:" file "#" path  store:editor.ts#Editor.state
           | "actor:" Name           actor:User, actor:Host
```

- **Exchange direction.** Left box asks, right box answers. The first set is given, the second is got back: `exchange A -> B : {x} -> {y}` reads "A exchanges {x} for {y} with B".
- **Paths** are relative to the fixture's `src/`. Methods are `Class.method`; a function bound to a `const` takes the binding's name; an inline closure belongs to the function that encloses it.
- **Canonical order.** Lines sort by kind (actor, exchange, annotate, name, part, gap), then by text, ignoring the tier prefix. Items inside a set sort by code point; the viewer reorders by source position.
- **`name` lines** appear only for data whose local name differs from the datum name somewhere, and then list every box that binds it.
- **`part` lines** record projections (Rule 4) for data that appear in an exchange or annotation.
- **Gap kinds:** `unresolved-call`, `dynamic-dispatch`, `unknown-type`, `unbalanced`, `depth-limit`.
- **Lineage is not written.** It is derived from `creates … from`, `updates … from`, `part` and exchanges, so it cannot disagree with them.
- **Level.** Traces are at function level by default. `--level file` or `--level folder` writes the closed-box trace (Rule 10).

## Rule 1: exchanges

1. A call whose callee resolves to a function in the workspace is one exchange. The box enclosing the call asks; the callee's box answers.
2. **Given** is the set of argument data, named by Rule 2. A function passed as an argument is not data; it is a resolution fact (Rule 7).
3. **Got back** is the returned datum, after `await` unwraps it, plus data the callee updates (Rule 5) or delivers (Rule 6). It is `∅` when the return type is `void`, `undefined`, `never` or `Promise<void>` and nothing is updated or delivered.
4. An item is optional (`x?`) when its parameter or property is optional, or its type includes `undefined` or `null`. Written annotations are enough at Tier 1; inferred types need Tier 2.
5. Identical lines from one asker to one answerer merge. Calls carrying different sets stay separate lines.
6. A call that leaves the workspace is not an exchange. The boundary catalog (Rule 6) or built-in catalog (Rule 5) decides what it means; a call found in neither makes the asker create the result from the arguments. The catalog names it by its package and the path called: a namespace, `require` or default import is the module, so `mime.lookup(p)` is `mime-types` `lookup` and, with `import api from "rest-api"`, `api.get(p)` is `rest-api` `get`; a named import keeps its export's name, so with `import { client as http } from "http-sdk"`, `http.fetch(p)` is `http-sdk` `client.fetch`. An instance `new` makes of a package's imported class has that class as its type, as if written (Rule 1.15), so its calls are named and matched by it: with `import { Store } from "store-sdk"`, `new Store().get(k)` is `store-sdk` `Store.get`; a default or namespace import's class is named by its local name (`new Cache()`, `Cache.read`). A class read as a member of an import is named as that import's member calls are: with `import * as stores from "store-sdk"`, `new stores.Store()` is a `Store` and `s.get(k)` is `store-sdk` `Store.get`; a global (`new globalThis.X()`) or a local's member gives no type. A tagged template is such a call (Rule 6.9). A specifier of a workspace package is never outside, even when its entry does not resolve, and a call a `[[callback]]` entry covers is covered whatever its function returns. Fixture unknown/project, tests/unknown.rs.
7. `new C()` is an exchange only when `C` has an explicit constructor in the workspace; otherwise the asker creates the instance.
8. The entry in `entry.json` is answered by its actor: `exchange actor:<actor> -> <entry> : …`.
9. `import("./x")` with a literal specifier is the workspace module it names, at Tier 1: `const { embed } = await import("./embed")`, `import("./image").then(({ encodePngMetadata }) => …)` and `(await import("./embed")).stamp(x)` call into it as with a static import. A computed specifier is not followed. Fixture `exchanges/dynamic-import`.
10. A function property of an object literal bound to a name is a box named `object.property`: `const backend = { openProject: () => invoke("open_project") }` makes `backend.ts#backend.openProject`, called as `backend.openProject()` in its file or through an import. Method shorthand counts. Fixture `exchanges/object-methods`.
11. Classes. A private method is a box `Class.#name`; a getter `Class.name`; a setter `Class.name=`; a constructor `Class.constructor`, reached by `new` (Rule 1.7) and by `super(…)`. A method found on a superclass is that class's box. An object made by `new C()` knows its class, so `c.m()` is an exchange with `C.m`, reading `c.p` runs a getter, and `c.p = v` runs a setter. Calling a getter's returned function (`c.text("hi")`) is one exchange with the getter. A call through a class field (`this.#notFound(path)`, `this.router.match(path)`) is an exchange with every function, or every class's method, the code puts in that field: its initializer and each `this.field = …` in the class, its superclasses and its subclasses, both sides of `??`, `||` and `? :`. A value from outside (a parameter, `options.router`, `Object.assign(this, …)`) adds a dynamic-dispatch gap at the call. A field given functions holds no data; passed on, it carries those functions, so `onError(error, context)` in a callee resolves the same way. Private fields are stores like others: `store:context.ts#Context.#res`, with data named without the `#`. Fixtures exchanges/class-members and exchanges/field-calls; found on hono.
12. Calls the walk runs. A function expression called where it is written (`(async () => { … })()`) runs in the enclosing box. A function declared in a body exists from the body's first line, so `return dispatch(0)` above `async function dispatch(i)` runs it. A function calling itself is an exchange from its box to itself with what it passes and nothing got back; it is not entered again. A rest parameter (`(request, ...rest)`) is one datum. Calling an element of data (`matchResult[0][0](c)`) is a dynamic-dispatch gap. A function an actor or a store gives is not data (Rule 1.2); a value a box made stays data when it also calls an element of it. Found on hono; fixture exchanges/calls-run.
13. JavaScript and CommonJS. `.js`, `.jsx`, `.mjs` and `.cjs` files are sources, and a relative specifier finds them. `var m = require('./m')` is the module, `require('./m').f` and `const { f } = require('./m')` its export; `exports.f = …` and `module.exports.f = …` export `f`, and `module.exports = x` makes the module x. `require('pkg')` is a package import for the catalog, not a store. A function assigned to a property of a module object (`res.send = function send`) is a box `res.send`, in which `this` is that object: `this.json()` is `res.json`, `this.app` is `store:response.js#res.app`. A chain `res.set = res.header = function header` is one box under the first name. An object made by `Object.create(http.ServerResponse.prototype)` has that class's methods: a method it does not define is looked up in the catalog as `ServerResponse.end` of `node:http`. Fixture exchanges/commonjs; found on express.
14. Workspace packages. Each `package.json` under the source root names its folder; only its `name` is read. A specifier that is a package's name, or starts with it and a slash, is a file in that folder: `@calcom/features/x/y` is `packages/features/x/y.ts`, and `@calcom/dayjs` is that folder's `index.ts`. Other packages stay outside. Fixture actors/database; found on cal.com.

    The package itself starts at the files its manifest names, read as data: `exports["."]`, `types`, `module`, `main`. One under a build folder (`dist/`, `build/`, `lib/`, `out/`) is read as the same path under `src/`, since the build output may not exist; then `src/index.ts`, then `index.ts`. `@acme/llm`, exporting `./dist/index.js`, is `packages/llm/src/index.ts`. Fixture exchanges/injected-clients; found on the private monorepo. A subpath the manifest exports is read the same way before the path itself: `@acme/queue/bullmq`, exported as `./dist/providers/bullmq.js`, is `packages/queue/src/providers/bullmq.ts`. Patterns (`./*`) are left to the path. Fixture actors/schedules (`@acme/queue/memory`).
15. Written types. A parameter or variable typed by an interface or type alias its file declares has that type's members, so destructuring it gives typed parts. A type the file imports keeps its module: `prisma` typed `PrismaClient` from `@calcom/prisma`. A class field's type comes from its annotation or a constructor parameter property (`constructor(private db: PrismaClient)`), which also writes the field. A call on a typed value, through a local or through `this.field`, is looked up in the catalog as the type name and the path called: `PrismaClient.eventType.findUnique` of `@calcom/prisma`. In a catalog `function`, `*` matches one name. Optional chaining (`res?.setHeader(…)`, `req?.cookies?.uid`) is read as the plain call or access. Fixture actors/database; found on cal.com.
16. Injected objects. A field holds a workspace class when the code puts only that class in it with `new` (`this.#providers = new ProvidersContainer(…)`), or when it is given something else and its written type names a workspace class (`#llmClient: LlmClient`, given a constructor parameter). Its methods are then the callees of calls through it, at any depth: `this.#llmClient.send(…)`, `providers.openai.request(…)`. A field given `new` and something else (`router ?? new Simple()`) still goes through every value, with a gap (Rule 1.11). A value read from such a field carries the class into the calls it is given, and a destructured part of it (`send({ openai }: Providers)`) has its field's class. `new Map()` and other classes outside the workspace give no class. Fixture exchanges/injected-clients; found on the private monorepo.
17. Functions handed to unseen callees. When a call has no callee the walk can see (`this.#limit(…)`, a field holding `pLimit(…)`), each function given to it runs, and the call's result is what they return, beside the gap. `this.#limit(() => this.#createResponse(payload))` reaches `#createResponse`. Fixture exchanges/injected-clients; found on the private monorepo.
18. Array destructuring. `const [a, b] = pair` gives each name a part of its parent (Rule 4.4). From `Promise.all([…])` or `Promise.allSettled([…])` with an array literal, each name is that element's own value: `const [summary, topics] = await Promise.all([…])` keeps the two results apart. Fixture exchanges/injected-clients; found on the private monorepo.
19. One call, many callers. When several call paths reach the same call in the code, from the same box to the same box under the same condition, it is one line. Its sets hold what each of those calls gave and got: `request -> getPayload : {model, model#2, …, systemPrompt, …} -> {openaiPayload}` for five commands, not five lines. The line no longer says which caller's data went with which; path tracing still does, from each caller's own line into the box. Different calls stay different lines, even between the same two boxes. Fixture identity/one-site-many-callers; found on the private monorepo (438 lines to 424, and the provider's insides each once). Hono's `notFoundHandler -> Context.text` is now one line, since `#dispatch` and `compose` both reach it.
20. Typed fields, and workspace types by package. A value read from a field takes the field's written type: `const { crmClient } = this.#config`, with `#config: StageConfig` an interface, makes `crmClient` a `CrmClient`, and so a workspace class whose methods are the callees (Rule 1.16). A type imported from a workspace file is named, for the catalog, by that file's package: `Providers` imported as `./providers.js` in packages/crm is `@acme/crm` `Providers`, so a project catalog can name a package's own seam, `Providers.crm.*`, as an actor. Fixture actors/crm-delivery; found on the private monorepo’s CRM delivery stage. A call through such a seam that nothing in the code runs is listed as an unknown call (design: Teaching Flowmap) under that name, until a catalog entry covers it: the first name a class or interface of the package, each middle name a field followed by its written type, the last a method a workspace interface declares (`Providers.crm.createDeal`, keys `Providers.crm.*` and `Providers.*.*`). Methods of values that are not workspace interfaces (`name.localeCompare`, a schema's `parse`) are not listed. A method named by its receiver's type is such a seam whatever the chain starts at, an imported workspace function included: `wrap(provider).createQueue("mail")` types its client as `createQueue` declares it (tests/system.rs `a_seam_called_on_what_an_imported_function_returns_is_named_by_its_type`). A type imported under another name is named by the name its module exports it under, so `import type { QueueProvider as Provider }` makes `provider: Provider` a `QueueProvider`, for seams, the catalog and entry points alike (`Workspace::type_name`; tests/unknown.rs `a_seam_typed_by_an_aliased_import_is_listed_by_its_exported_name`, tests/system.rs `a_seam_typed_by_an_aliased_import_is_named_by_its_export`). An interface's methods and fields include those it inherits (`QueueProvider extends BaseProvider` declares `BaseProvider`'s `createQueue`, which types its result), nearest first; interfaces that extend each other end the lookup (tests/unknown.rs `a_seam_method_an_interface_inherits_is_listed`, tests/system.rs `a_seam_method_an_interface_inherits_types_its_result`). An interface the package exports under another name (`export type { Provider as QueueProvider }`, or so from `./types`, or after importing it from there) is followed to where it is declared, and the call keeps the public name, `QueueProvider.createQueue` (`Workspace::seam_method`; tests/unknown.rs `a_seam_exported_under_another_name_is_listed_by_its_public_name`, tests/system.rs `a_seam_exported_under_another_name_types_its_result`). So is the type a seam method returns: `createQueue(): Client` with `export { Client as QueueClient }` types its result `QueueClient` for the catalog, and a class implementing it is named the same way (`Workspace::public_type_name`, Rule 6.18; tests/system.rs `an_interface_exported_under_another_name_is_named_by_it`). A type imported through a barrel that imports it and exports it again is followed to its declaration, behind an `export * from "./barrel"` too (`Workspace::type_at`, at most 8 steps; tests/system.rs `an_adapter_of_an_interface_a_barrel_imports_and_exports_uses_its_sink`). A type declared with `export interface` or `export type` is exported under its own name, a type only (`File::type_exports`), so the package names it by that name though another file aliases it. A parameter or local of an import's name hides the import: `main(provider: QueueProvider)` beside `import { provider } from "./other"` is named by its type (tests/unknown.rs `a_seam_on_a_parameter_hiding_an_import_is_listed`, tests/system.rs `a_seam_on_a_parameter_hiding_an_import_types_its_result`). Test tests/unknown.rs on this fixture; on the private monorepo it adds 42 keys, among them the CRM, Google Sheets, media storage, the queue client, loggers and metrics.
21. Returned handler objects (1.21). An object literal that a function returns keeps the functions it holds: `handlers.filterCompleted` read from it, or `handlers.parseCompleted(context, result)` called on it, is that function, though the object itself is one datum to the actor (Rule 2.13). A destructuring default that names a function, `{ dispatchCompleted = dispatchAfterParseCompleted }`, applies when the object passed has no such key. Fixture actors/stage-events.

### Fixture `exchanges/basic`

```ts
// app.ts
import { makeCard } from "./cards";

export function onSubmit(name: string, email: string, phone?: string) {
  const card = makeCard(name, email, phone);
  return card;
}

// cards.ts
export interface BusinessCard { name: string; email: string; phone?: string }

export function makeCard(name: string, email: string, phone?: string): BusinessCard {
  return { name, email, phone };
}
```

`entry.json`: `{ "entry": "app.ts#onSubmit", "actor": "Host" }`

```
actor Host : entry app.ts#onSubmit
exchange actor:Host -> app.ts#onSubmit : {email, name, phone?} -> {card}
exchange app.ts#onSubmit -> cards.ts#makeCard : {email, name, phone?} -> {card}
annotate cards.ts#makeCard : creates {card} from {email, name, phone?}
```

The returned object literal has no name in `makeCard`; it takes `card` from the caller's binding (Rule 2).

## Rule 2: datum identity

1. A datum's identity is its origin: the expression that first produces the value. Its name is fixed there and kept through every parameter binding, alias, `return` and `await`.
2. The name is the first binding that holds the value: a `const`, `let` or parameter, or a property key in an object literal.
3. A value with no binding at its origin takes the nearest binding along its flow: for a returned value, the variable the caller stores it in; for an argument expression, the callee's parameter.
4. A literal argument with no binding anywhere is named by its source text: `"png"`, `42`.
5. An object-literal argument expands into one item per property. A value that already has a name keeps it; a new value is named by its key. An object literal nested in one is not expanded: it is one datum named by its key, with a part line for each thing it holds. `exportScene({ type, data: { elements, appState, files }, config: {…} })` is given `{config, data, type}`, and `part exportedElements of data`. The asker made the group, so it balances there; a callee given the group holds what it holds. Fixture `annotations/nested-groups`.
6. A result that is never bound is named `callee()`. Fixtures avoid this; real code produces it.
7. Same names. When two named data meet under one name in some box, they are numbered in the order they were made: `blob`, `blob#2`. Data that meet are numbered together, so numbers stay small; literals and unbound call results are not numbered. A numbered datum's name line says where it was made: `name blob#2 : at=data/image.ts:46 …`. Numbers come from the function-level trace and hold in every view. Fixture `identity/same-name`.
8. Each box's own name for a datum is recorded in a `name` line, so the inspector can show both sides of every exchange in local terms.
9. A value written to a store with no name of its own takes the field's: `this.#routers = [router]` writes datum `routers`. Found on hono; fixture exchanges/calls-run.
10. An object literal the entry returns to its actor has no binding to take a name from, so the actor gets what it holds: `return { uid }` gives `{uid}`. Fixture actors/database; found on cal.com.
11. A datum can be given a name in the app, and that name replaces its code's name on every line, so it still has one name through the system. The name is saved in `.flowmap/names.toml`, one table per use case, as `"box=local" = "name"`. The key is a box and that box's name for the datum, one no other datum in the use case shares, so the name finds the datum again after the code changes; a datum no box names on its own cannot be renamed. Renaming a datum again replaces its older key, and an empty name gives back the code's name. Same-name numbering (Rule 2.7) runs after the names are given. A name holds letters, digits, `_`, `$` and `.`, does not start with a digit or `.`, and is at most 64 characters. Fixture identity/names-from-the-app (with `names.toml`); found on the private monorepo, where `topics` arrives at the Queue as `response#4`, its name in ComputeTopics.
12. One site, many callers. A box reached by several call paths makes one datum per path at each of its expressions, and lineage keeps them apart. They share one label, so the box's work shows once however many callers reach it: `label -> wrap : {trimmed} -> {heading}` and `{trimmed} -> {text}`, not `trimmed` and `trimmed#2`. Lines that become identical are one line. Twins that one line holds together (the same exchange, or what one datum is made from) keep separate labels, numbered as in Rule 2.7: two provider answers that both reach the stage stay `answer` and `answer#2`. Paths that reach the box alike are walked once (Rule 5.1), so they make one datum, not twins. A rename (Rule 2.11) names all twins of a label at once. Fixture identity/one-site-many-callers; found on the private monorepo, where `OpenAIProvider.request` showed its insides once per command (873 lines to 438; excalidraw 1,422 to 549, with the same box-to-box edges).
13. Output fields. When a use case's entry returns object literals and a key holds different values in different returns, the actor gets one datum for that key, the output's field, made from all of them, and named by the key without a number: `return { status: "skipped", reason }` and `return { status: "delivered", dealId }` give `{dealId, reason, status}`. A key with one value gives that value, as before (Rule 2.10). Fixture actors/crm-delivery; found on the private monorepo, where fifteen early returns gave the Queue `{code, code#2, …, status#15, …}`.
14. Returned choices. `return c ? a : b` gives a or b: the test decides which and is not part of what is returned, and a ternary inside it is the same. A function that sometimes returns `null` or `undefined` gives what else it returns, since those carry no data. A choice that is bound (`const name = x ? a : b`) or made only of constants (`theme === "dark" ? "light" : "dark"`) stays one datum made from all of it, as before. Two data that some box returns only from different statements are outcomes of different paths, so they can share a label (Rule 2.12) in any line that holds them: twenty `return … ? profile(…) : null` branches give one `profile`. Fixture identity/returned-choices; found on the private monorepo’s profile-link stage (802 lines to 716), whose profile parser returned twenty profiles under twenty numbers. Hono's `c.text` now reads as either of its two responses.

### Fixture `identity/rename`

```ts
// app.ts
import { save } from "./store";

export async function onSave(draft: string) {
  const confirmation = await save(draft, { tag: "note" });
  return confirmation;
}

// store.ts
export async function save(doc: string, opts: { tag: string }) {
  const receipt = await persist(doc, opts.tag);
  return receipt;
}

async function persist(record: string, tag: string) {
  return { id: record.length, tag };
}
```

`entry.json`: `{ "entry": "app.ts#onSave", "actor": "Host" }`

```
actor Host : entry app.ts#onSave
exchange actor:Host -> app.ts#onSave : {draft} -> {receipt}
exchange app.ts#onSave -> store.ts#save : {draft, tag} -> {receipt}
exchange store.ts#save -> store.ts#persist : {draft, tag} -> {receipt}
annotate app.ts#onSave : creates {tag}
annotate store.ts#persist : creates {receipt} from {draft, tag}
name draft : app.ts#onSave=draft store.ts#persist=record store.ts#save=doc
name receipt : app.ts#onSave=confirmation store.ts#save=receipt
name tag : app.ts#onSave=tag store.ts#persist=tag store.ts#save=opts.tag
```

`persist` returns an unbound object; the first binding along its flow is `receipt` in `save`, so the datum is `receipt` and `onSave` calls it `confirmation`. `record.length` is a projection of `draft` (Rule 4), so `receipt` is made from `draft`, not from a new datum.

## Rule 3: stores

1. A store is state that outlives a call: a class field reached through `this`, a module-level `let` or `var`, a module-level object that is mutated, a React state hook (Rule 7), or `localStorage` and `sessionStorage`.
2. Each store is one box, `store:<file>#<path>`: one per class field, not per instance; one per module binding.
3. **Read.** An access to store data is an exchange `asker -> store : ∅ -> {x}` and adds `reads {x}` to the asker. The datum is named by the last property of the access path (`this.state.name` is `name`), with `part name of state`.
4. **Write.** An assignment, compound assignment or mutating call (Rule 5) on store data is an exchange `asker -> store : {v} -> ∅` and adds `updates {x} from {v}` to the store.
5. Store data keep the store's name when passed on (Rule 2): the store is their origin.
6. Reads and writes inside getters and methods reach their callers through summaries (Rule 5).
7. Class components. `this.setState(patch)` in a class with no `setState` of its own is a write to `store:<file>#<Class>.state`: an exchange `asker -> store : {v} -> ∅`, with `{v}` the data in the patch, and `updates {state} from {v}` on the store. Fixture `stores/class-set-state`. Found in the acceptance run, where `onExportImage`'s `setState({ fileHandle })` was dropped.
8. Initialization. A constructor writing its own class's field sets up the new object; it changes no state the use case had. Such a write stays in the slice only when the use case reads that field. Fixtures exchanges/class-members (kept: `#make` reads `#status`) and actors/database (dropped: nothing reads `SlotRepo.db` as data); found on cal.com, after writes through `this` were fixed (Rule 1.13).

### Fixture `stores/class-fields`

```ts
// editor.ts
import { pack } from "./pack";

export class Editor {
  state = { name: "untitled", zoom: 1 };
  files: string[] = [];

  label() {
    const label = pack(this.state.name, this.files);
    return label;
  }
}

// pack.ts
export function pack(name: string, files: string[]) {
  return `${name} (${files.length})`;
}
```

`entry.json`: `{ "entry": "editor.ts#Editor.label", "actor": "Host" }`

```
actor Host : entry editor.ts#Editor.label
exchange actor:Host -> editor.ts#Editor.label : ∅ -> {label}
exchange editor.ts#Editor.label -> pack.ts#pack : {files, name} -> {label}
exchange editor.ts#Editor.label -> store:editor.ts#Editor.files : ∅ -> {files}
exchange editor.ts#Editor.label -> store:editor.ts#Editor.state : ∅ -> {name}
annotate editor.ts#Editor.label : reads {files, name}
annotate pack.ts#pack : creates {label} from {files, name}
part name of state
```

`zoom` is never read, so it appears nowhere.

### Fixture `stores/module-write`

```ts
// settings.ts
let theme: "light" | "dark" = "light";

export function onToggle() {
  const next = flip(theme);
  theme = next;
}

function flip(current: "light" | "dark") {
  return current === "light" ? "dark" : "light";
}
```

`entry.json`: `{ "entry": "settings.ts#onToggle", "actor": "Host" }`

```
actor Host : entry settings.ts#onToggle
exchange actor:Host -> settings.ts#onToggle : ∅ -> ∅
exchange settings.ts#onToggle -> settings.ts#flip : {theme} -> {next}
exchange settings.ts#onToggle -> store:settings.ts#theme : {next} -> ∅
exchange settings.ts#onToggle -> store:settings.ts#theme : ∅ -> {theme}
annotate settings.ts#flip : creates {next} from {theme}
annotate settings.ts#onToggle : reads {theme}
annotate store:settings.ts#theme : updates {theme} from {next}
name theme : settings.ts#flip=current settings.ts#onToggle=theme
```

The conditional depends on `current`, so `next` is made from `theme` even though both branches are literals. The Host gets back `∅`: a store write is not returned to the caller.

## Rule 4: annotations

Each box's body lists what it does to data, using five verbs.

| Verb | Meaning | Source |
| --- | --- | --- |
| `reads {x}` | got `x` from a store | Rule 3 |
| `creates {x}` | produced `x` from no data: a literal, `new`, `Date.now()` | this rule |
| `creates {x} from {y}` | produced `x` from data `y` | this rule |
| `updates {x} from {y}` | changed `x` in place, which it did not create | Rule 5 |
| `delivers {x}` | handed `x` to an actor | Rule 6 |

1. **Dependencies.** `x` depends on every datum in its value expression: operands, template parts, conditional tests, and arguments of calls that are not exchanges. Locals are traced through to box-level data: given, got back or read.
2. **What is annotated.** Only data that cross an exchange, or are delivered, get a `creates` line. Locals that never leave the box are traced through and not shown.
3. **Accumulators.** A local reassigned inside the box that created it (`sum += item.price`) is one creation, not an update.
4. **Projections.** A projection bound to a name (destructuring, a loop variable) makes a part of its parent, written `part p of x`. A projection is not a creation, so it gets no annotation; lineage reaches the parent through it. An inline access (record.length, item.price) is its parent and makes no part. A loop element that never crosses an exchange is traced through to its collection.
5. One line per created datum, each with its own `from` set.

### Fixture `annotations/projections`

```ts
// order.ts
import { total } from "./sum";

export function summarize(order: { items: { price: number }[]; coupon?: string }) {
  const { items, coupon } = order;
  const t = total(items);
  const summary = { total: t, coupon };
  return summary;
}

// sum.ts
export function total(items: { price: number }[]) {
  let sum = 0;
  for (const item of items) sum += item.price;
  return sum;
}
```

`entry.json`: `{ "entry": "order.ts#summarize", "actor": "Host" }`

```
actor Host : entry order.ts#summarize
exchange actor:Host -> order.ts#summarize : {order} -> {summary}
exchange order.ts#summarize -> sum.ts#total : {items} -> {sum}
annotate order.ts#summarize : creates {summary} from {coupon?, sum}
annotate sum.ts#total : creates {sum} from {items}
name sum : order.ts#summarize=t sum.ts#total=sum
part coupon of order
part items of order
```

`item` and `item.price` never leave `total`, so they get no `part` line; `sum` is traced through them to `items`.

## Rule 5: mutation and summaries

1. **Summaries.** Each function gets a summary: for every parameter and store, whether it is read, updated (and from what) or delivered; and what the return value depends on. Summaries are computed bottom-up over the call graph. Mutually recursive functions iterate to a fixed point; past the depth limit the analyzer writes `gap … : depth-limit`.
   - **Calls made alike share one walk.** The walk enters a function once per call path, so without summaries a function reached by many paths is walked once for each path, and the walks grow exponentially with the depth of the call graph (Hedge’s compiler: `describeType` entered 128,000 times in 20 s, 16 GB). A call reuses an earlier call’s walk when five things hold. Both are the same call in the code, to the same function (the closures of one box share its id, so the function is told by where it is defined). They were reached through the same three calls before it. They are in the same use case. They are given arguments (and, for a closure, captured values) made alike, that dispatch alike (the same learned type, class and 2D context, as the call begins: a datum typed as a reply delivers and its twin does not, fixture `actors/reused-types`; in the data’s order, since the first datum with a class decides a method, fixture `exchanges/reused-union-order`), and the same of them are one datum, in the same order by when they were made: `pick(a, a)` and `pick(b, c)` are not alike, or `return first` would give `c` (fixture `identity/aliased-arguments`), and nor are `(a1, b1)` and `(a2, b2)` when b2 was made before a2, since a union the walk forms lists them by that order and its first datum with a class picks the method (fixture `exchanges/reused-arg-order`). For the same reason a walk is not reused when its result holds a datum it made with a class beside a given datum, and this call’s datum was made after it: the walk made its datum after what it was given, and a reuse gives that same, older datum (fixture `exchanges/reused-made-order`). This holds for what the result carries in closures’ captures, and for a datum a reuse inside the walk gave it, made before the walk (fixture `exchanges/reused-made-order-nested`). Data are made alike when they were made at the same expression from data made alike, back to what an actor gave, a store holds or a literal says, as each call begins: the earlier call’s data are paired with this call’s by how they were made then, so a datum changed after the earlier call (`d.v = extra`) still pairs, and a datum that finds no partner means the call is walked (fixture `identity/mutated-arguments`). A part pairs with its whole, up to the root, so an update the walk gave a destructured part lands on this call’s whole (fixture `mutation/reused-parts`). `trimmed` made from `title` and `trimmed` made from `body` are not alike. The three calls of context keep apart data the walk cannot tell apart by value. On the private monorepo, `record["buyer"]` and `record["seller"]` both read `record`, and two `topicSearch` calls differ only in `dateRange`; with one call of context, `seller` and `narrowHits` became `buyer` and `broadHits`.
   - **What a reuse gives.** The call gets the earlier walk’s result. What that walk updated and delivered lands on this call’s own arguments, and on parts of them (Rule 5.4), so the update reaches every caller that passed the datum in. The parameters are bound again, so this caller’s data get the callee’s local names and declared types. What the walk recorded below the call about the data it was given is given again for this call’s data: the lines it drew (one line where a line holds them alike, Rule 1.19), the names boxes below gave them, store writes and reads, and deliveries. A function the walk returns closes over this call’s data, not the earlier call’s. Fixture `mutation/reused-summaries`: the second `page` reaches `fill` through the same three calls and reuses its walk, and `updates {doc#2}` still lands on its own doc. Fixture `mutation/replayed-effects`: `w4` is reused for `b`, and `b` still reaches `save` and the FileSystem. Fixture `identity/reused-closures`: the getter a reused `getter(b)` returns gives `b`. A reuse inside a walk that may itself be reused hands that walk everything it gave, changed or not, so a later reuse of the outer walk gives it too (fixture `mutation/nested-replays`), and a reused constructor still writes its parameter properties for its own arguments (fixture `stores/reused-constructor`). The declared types parameters and fields gave the data are given again, so a reply typed below the call still reaches the Client (fixture `actors/reused-reply`). A queue named by its receiver’s local name is named again from this call’s receiver (`tests/system.rs`, `fixtures/system/queue-names`). What a reuse inside the walk added to data made before it is given again too (fixture `identity/nested-inputs`). So is what a closure added to data its own box made, by changing them there or adding to them (`text += extra`, Rule 4.3): the doc a second closure writes into, and the text it adds to, are still made from what that closure was given (fixtures `mutation/reused-closure-deps`, `mutation/reused-accumulator`). A part the walk made of an argument is made again of this call’s, and dispatches as the earlier one did once its walk was done: a canvas’s 2D context still draws on this call’s canvas (fixture `mutation/reused-context`), and a type the earlier part was given after that walk is not this call’s (fixture `actors/reused-part-types`). A field the walk wrote from a queue client is named by that client’s key again, and each job keeps the queue it went to when walked (`tests/system.rs`, `fixtures/system/queue-rewritten`, `fixtures/system/queue-switched`).
   - **What it makes is one datum.** Data the reused walk made, such as its result, are one datum for every call path that reached it alike. That datum has one name, from the first binding along the walk (Rule 2.2), and twins made alike are not numbered apart (Rule 2.12). Fixture `identity/made-alike`: `loose` and `strict` (which calls `loose`) both decode the same url, through the same last three calls, so the Host gets `{decoded}`, not `{decoded, decoded#2}`. That datum is made from what each call gave, where it is drawn apart from what the first call gave: fixture `identity/reused-results`, `wrap creates {wrap()} from {a, b}`, where walking each call shows `from {a}` and `from {b}`. A twin of the same name made at the same place shares its label and is not added, since it would only be numbered apart (hono’s `createResponseInstance` would gain `headers#4` and `headers#5`).
   - **When a walk is not reused.** A walk that met the depth limit or the inline limit is not reused, and neither is a walk that handed out handlers (Rule 6.10). A walk is kept with how many calls, and how many inlined functions, it went below its call, and is reused only where those still fit under the limits: deeper in the stack, a walk would stop at the limit (fixture `limits/reused-depth`). Functions over the data a call was given are not looked into everywhere, so a walk is not kept when its result holds a function nested more than four deep, or when it made a datum holding functions (Rule 1.21: `{ get: () => doc }`, fixture `identity/reused-getters`); and a call given such a datum is walked (fixture `identity/getter-arguments`). A walk that met a recursion cut-off (Rule 1.12) at a box running above it is reused only while that box runs, and a walk is not reused while a box it entered runs, since a walk from here would be cut off there (fixture `exchanges/reused-cycles`: a cycle longer than the three calls of context). Nor is it reused when a store it read, or a class’s `this.props`, dispatches otherwise now: a module’s `reply`, typed as a reply after the first walk, delivers (fixture `actors/reused-store-types`; props, fixture `react/reused-props`), and so does one the first walk typed after it sent through it (each store’s dispatch is taken when the walk first reads it, fixture `actors/reused-store-learned`). A store holding another queue client than when the walk first named a queue by it is the same, whether its field was written from a key or from a value a function returned: the job goes to the queue it holds now (`tests/system.rs`, `fixtures/system/queue-held`, `fixtures/system/queue-returned`). Jobs one call sends through different clients are kept apart, even when the clients name the same queue then: given again, each goes to its own client’s queue (fixture `system/queue-receivers`). Nor is a walk reused when a part it reached of what it was given, its parameters’ destructuring included, dispatches otherwise than the walk first found it (a part the walk made, as it was made, or not made yet): a reply typed between the calls, through the holder that stayed the same, delivers (fixtures `actors/reused-part-learned`, `actors/reused-param-parts`), and so does one the first walk typed after it sent through it (fixture `actors/reused-send-then-learn`), also when that walk was given again inside a later one: the later walk keeps the parts as the reused walk found them, not as it left them (fixture `actors/reused-nested-send-then-learn`). What a reused walk made and gives back is one datum for both calls, so a walk is not reused once a datum it returned has learned a type that is a way back to an actor (Rule 6.12), a workspace class by a written type (Rule 1.15), or a class or 2D context, since it was made, also through one of its members (`{ reply: FastifyReply }`, fixture `actors/reused-made-members`; `{ repo: Repo }`, a workspace class, fixture `actors/reused-made-member-class`): the earlier call’s reply, typed after the walk, is not this call’s (fixtures `actors/reused-made-learned`, `actors/reused-made-class`). This holds for data a returned closure captured (fixture `actors/reused-made-captured`) and for data a reuse inside the walk gave it, made before the walk began (fixture `actors/reused-made-nested`); data of what the walk was given are remapped instead. Other types learned from declarations are not checked. Most dispatch alike whichever datum holds them, but a catalog type that is no sink’s (`PrismaClient`) still reaches its actor; checking every named type made `hedge build` take 97 s, not 62 s.
2. **Mutation sites.** A box updates `x` when it
   - assigns to a property of `x` or of a part of `x` (`x.a.b = v`);
   - calls a mutating built-in on `x` or a part of it: `push`, `pop`, `splice`, `sort`, `reverse`, `fill` on arrays; `set`, `add`, `delete`, `clear` on `Map` and `Set`; `Object.assign` on its target;
   - draws on a 2D context obtained from `x` (`fillRect`, `drawImage`, `stroke`, …): the context is a part of its canvas;
   - passes `x` to a callee whose summary updates that parameter.
3. **Not mutation.** `toBlob`, `toDataURL`, `getImageData`; `map`, `filter`, `slice`, `toSorted`; sorting a copy (`[...x].sort()`) creates the copy.
4. **Effect on exchanges.** An update adds `updates {x} from {y}`, `y` being the data written in. `x` joins the got-back set of every exchange that carried it to the updating box, back to the box that created it.
5. **Aliases.** A local bound to a parameter or a part of one is that datum; updating the alias updates it.
6. **Made below.** A caller updates only data it had before the call. A datum made and changed inside a call (`frameRendering`, made by `getFrameRenderingConfig` and changed by `configExportDimension`) is part of what that call made, so no box above the changing box shows the update. Fixture `mutation/made-below`: `configure` shows `updates {config} from ∅`, and `render` and `onExport` show nothing for `config`. A datum a reused walk below the call gives again (Rule 5.1) was made below it too, though an earlier walk made it, unless the caller passed it in (fixture `mutation/reused-made-updated`).

### Fixture `mutation/through-callees`

```ts
// canvas.ts
export class Canvas { lines: string[] = []; }

export function onRender(items: string[]) {
  const canvas = new Canvas();
  paint(canvas, items);
  return canvas;
}

function paint(canvas: Canvas, items: string[]) {
  for (const item of items) addLine(canvas, item);
}

function addLine(canvas: Canvas, item: string) {
  canvas.lines.push(item);
}
```

`entry.json`: `{ "entry": "canvas.ts#onRender", "actor": "Host" }`

```
actor Host : entry canvas.ts#onRender
exchange actor:Host -> canvas.ts#onRender : {items} -> {canvas}
exchange canvas.ts#onRender -> canvas.ts#paint : {canvas, items} -> {canvas}
exchange canvas.ts#paint -> canvas.ts#addLine : {canvas, item} -> {canvas}
annotate canvas.ts#addLine : updates {canvas} from {item}
annotate canvas.ts#onRender : creates {canvas}
annotate canvas.ts#paint : updates {canvas} from {items}
part item of items
```

Neither `paint` nor `addLine` returns anything, yet both exchanges get back `{canvas}`: the mutation two calls deep is the result. This is the `renderStaticScene` case from the spike.

## Rule 6: actors, entries and delivery

1. **Actors** come from `entry.json` and the boundary catalog, a versioned table shipped with the analyzer and extendable in `.flowmap/`.

| Code | Actor | Role |
| --- | --- | --- |
| JSX event props (`onClick`, `onKeyDown`, `onDrop`), `addEventListener` | User | entry; gives the event, `onClick` → `Click` |
| package `exports` / `main` | Host | entry; gives the parameters |
| `fileSave`, `navigator.clipboard.write*`, download links | User | sink; payload argument is delivered |
| `fileOpen`, clipboard reads | User | source; result is given by the actor |
| `fetch`, `WebSocket`, Firebase calls | Server | exchange; request given, response got back |

2. **Entries.** Each entry is an exchange from its actor to the entry box. An event handler is its own use case: its entry is the box that encloses it, its actor is User.

   A `site` is `file:line`, or `file:name` for a handler passed by name (`onClick={openFolder}` is `App.tsx:openFolder`); a name does not move when lines above it change. A line site on an element's prop names only an inline function: a handler passed by name is named by its name (Rule 6.15, components/Mixed.tsx). In a site entry, the setup render is not part of the use case: what the entry's box read from stores while rendering is given to it, like its props, and is not shown as reads. Other calls the render made stay, and slicing keeps those the handler uses (excalidraw's `prepareElementsForExport`). Fixture `actors/named-handler`.

   A site that names no handler the render sets up is an error, not an empty trace: a `file:line` site moves when code above it changes, and the app then keeps the last diagram and says why.
3. **Delivery.** A sink call in box `B` adds `delivers {x}` to `B`, where `x` is the argument the catalog names as payload; option arguments such as `fileName` are not delivered. `x` joins the got-back set of every exchange from the use case's entry down to `B`, the actor's own exchange included.
4. **Rendered output.** A component's returned JSX is a datum named by its root tag in angle brackets: `<button>`.
5. The `actor` line's reason is `entry <box>` or `dom-event <prop> <file>:<line>`.
6. The catalog is data in TOML. The built-in table ships as `catalog.toml` in the analyzer; a project adds entries in `.flowmap/catalog.toml`, which must be a plain file of at most 256 KB. `[[sink]]` names a `module` as imported (a package, or a workspace specifier such as `./download`), its `function` and the `payload` argument index; `[[mutator]]` lists `methods` that change their receiver (Rule 5.2). Unknown keys are refused, and nothing in the file is run. Fixtures carry one as `catalog.toml` beside `entry.json`; fixture `actors/project-sink`.
7. Calls an actor answers. A catalog `[[exchange]]` entry (`module`, `function`, `actor`) makes the call an exchange from the calling box to that actor: `exchange api.ts#upload -> actor:Server : {"/api/import", method, text} -> {response}`. The answer is made from what the actor was given, so slicing keeps the request; nothing in the workspace creates it. Built in: `fetch` (Server), `fileOpen` and clipboard reads (User). A global is named under `module = "globalThis"`, with a dotted `function` such as `navigator.clipboard.readText`; clipboard writes are sinks. The actor line is `actor Server : answers fetch`, written only when one of its exchanges is kept. Fixture `actors/answered-calls`.
8. A sink may name its actor (`actor = "Client"` in `[[sink]]`). The call is then an exchange from the box to that actor, carrying the arguments, and the box delivers the payload; the use case's actor gets nothing back from it. The actor line's reason is `receives <function>`. The built-in catalog has `node:http` `ServerResponse.setHeader` (payload 1), `ServerResponse.write` and `ServerResponse.end` (payload 0), actor Client. Fixture exchanges/commonjs; found on express. A command-line program has two more actors. `FileSystem` takes `writeFile` and `appendFile` (payload 1, from `node:fs/promises` or `fs/promises`, and their `Sync` forms from `node:fs` or `fs`) and answers `readFile` and `readFileSync` (Rule 6.7). `Terminal` takes `stdout.write` and `stderr.write` (payload 0, from `node:process` or `process`, or `process.stdout.write` on the global). A member of a named import from outside the workspace is looked up by the import's name: `stdout.write`, with `stdout` from `import { stdout } from "node:process"`. A Node module's default import is the module: `fs.writeFile`, with `fs` from `import fs from "node:fs/promises"`, is `writeFile` (fixture actors/node-default-imports). Fixture actors/node-cli; found on Hedge, whose `hedge build` showed only the exit code without them, since nothing it computed reached an actor (Rule 8.4).
9. Tagged templates are calls. `` client.$executeRaw`UPDATE … ${patch}`  `` is a call to `client.$executeRaw` given the template's values, so an actor can answer it, and a `[[sink]]` the tag names sends the template's values out as a call's arguments (`` sql`SELECT ${title}` `` with `sql-tag` `sql`). The built-in catalog has `@prisma/client` `PrismaClient.$executeRaw`, `$executeRawUnsafe`, `$queryRaw` and `$queryRawUnsafe` (Database). Fixture exchanges/injected-clients; found on the private monorepo. Every catalog entry a call can take applies to a tag, named as a call is (Rule 1.6): a `[[fluent]]` tag (`` db.sql`…` ``) is its receiver, and a `[[callback]]` tag runs the functions among its values, given a value of its type, and is what they return (`` styled.div`color: ${(p) => p.c}` ``, Rule 6.11); the values are the only arguments a tag is handed. Neither is an unknown call (tests/unknown.rs).
10. Handlers handed to something outside. An entry with a `site` and no `event` names a function made on that line, such as a route handler in `f.route({ handler: async (request, reply) => … })`. The function is the use case: the entry's actor gives its parameters and gets what it returns or delivers, and a returned object literal gives what it holds (Rule 2.10). The function that sets it up runs first, as for a DOM handler (Rule 6.2), and is not part of the use case. The actor line is `actor Client : handler <file:line>`. Fixture actors/route-handler; found on the private monorepo’s Fastify API.
11. Functions a call runs with its receiver. A `[[callback]]` catalog entry (module, `Type.method`) says the method runs the function it is given, with a value of type `Type`, and gives back what that returns. `prisma.$transaction(async (tx) => …)` makes `tx.slot.create(…)` a Database query. Built in: `@prisma/client` `PrismaClient.$transaction`. Fixture actors/transaction; found on the private monorepo, where the review write was missing.
12. Framework types from the catalog. Two more entry kinds, read as data. `[[handler]]` (module, `Type.method`, an optional `option` key, `params`) says the method is handed a function it will call with parameters of those types: Fastify's `FastifyInstance.route` gives its `handler` a `FastifyRequest` and a `FastifyReply`, and `get`, `post` and the other shortcuts give their function argument the same. The function does not run as part of the setup. `[[fluent]]` (module, `Type.method`) says the method returns its receiver: `reply.code(201)` is `reply`, and `fastify.withTypeProvider()` is `fastify`. A `[[fluent]]` entry also covers a method named by its import, `api.get(p)` with `rest-api` `get`: the arguments run and the call gives back what `api` holds, which may be nothing known. Catalog lookups by type also apply when the value comes from another call, as in `reply.code(201).send(result)`, and to `[[exchange]]` and `[[callback]]` entries: `new Store().get(p)`, or `cache.read(k)` on a local made by `new Cache()`, has no boundary name, only the type of its receiver, and an entry for `Store.get` makes it an exchange with its actor (tests/unknown.rs). An entry by type comes before a built-in mutator of the same method name (Rule 5): with an entry for `Store.set`, `new Store().set(k, v)` asks or delivers to its actor instead of updating the store value. A catalog module matches its own paths (`fastify/types/instance.js` is `fastify`). Built in: `FastifyReply.send` is a sink to the use case's actor, and what a sink call returns is not something the actor gets back. Fixture actors/fastify-reply; found on the private monorepo, where the Client got `{code()}` and now gets `{result}`. A handler parameter whose type has a sink method, such as the reply, is the way back to the actor, not something it gives: the Client gives {request}.
13. Finding use cases. Reading the code, without running or analyzing it, finds the use cases a project probably has, for the person to add: a route registration, `x.route({ url, handler })` or `x.get("/path", …, handler)` with a path or a name as its key, is a Client use case whose entry is the innermost function that registers it and whose site is `file:KEY`; a `handle` or `process` method whose first parameter is named `job` or has a type ending in `Job` is a Queue use case. Test files (`*.test.*`, `*.spec.*`, and folders `test`, `tests`, `__tests__`, `e2e`, `testing`) are skipped. A site may name a handler by the key of the call it is handed to, as well as by its line, so `review-queue.ts:SUBMIT_REVIEW_DECISION_ROUTE` holds when lines above it change (Rule 6.10). On the private monorepo: 112 routes and 49 queue stages, all but two of which analyzed at once; those two found literals the trace could not hold, now written with `'` for quotes and parentheses for braces (Rule 2.4, fixture identity/odd-literals). Test: tests/suggest.rs on fixtures/suggest/project; `flowmap suggest <src>` prints them as `use-cases.toml` tables.
14. Stage events and named targets (6.14). A worker's `x.on("<stage>:completed", handler)` or `:failed` is a Queue use case: what runs when that stage's job ends. Finding use cases (6.13) suggests it with the registering function as entry and site `file:<stage>:<event>`; the handler may be made there or elsewhere (`handlers.filterCompleted`, Rule 1.21). The setup runs whole and reads each handler without running anything, so use cases that share an entry and actor share one setup and each reads the same alone as beside the others; what the setup itself sends out, its gaps and its deliveries are not the use case: its exchanges stay only for what they compute for the handler. A catalog `[[sink]]` may name its target argument (`target_arg`), and `module = "*"` matches a method on a value the code was handed: `context.dispatch(QueueName.ImportFilter, job)` delivers job to the Queue, to the queue argument 0 names. A target read as `Enum.Member` is the enum's value, followed through parameters and object properties (`dispatchIfComplete({ ctx, target: QueueName.X })`); a target argument the walk cannot name leaves the queue unknown rather than guessing from the receiver. Fixture actors/stage-events; tests/system.rs links three stage events into a chain. On the private monorepo the 54 stage events take the suggestions to 215 and the linked queues from 15 of 48 to 33 of 53. A parameter's name for its value is per call: a call that names none clears the last one's, and a string argument is its own name. A string names a queue whole, in kebab case: `dispatch("billing.digest", job)` goes to `billing-digest`, as a stage whose `name` is `"billing.digest"` runs from it (earlier the walk split a dotted string as a member path and named its last part, `digest`); only a path read by name (`QueueName.X`, `config.queues.mail`) is split (tests/system.rs `a_dotted_sink_target_is_named_whole`).
15. Entry points (6.15). Finding use cases (6.13) also reads `[[entry_point]]` catalog entries, which name what registers a function to run later, in three forms. `form = "call"`: a call whose callee ends in `function` (dotted, `*` one name, matched against the tail of the callee so `t.procedure.input(s).mutation` is `*.mutation`) on a value imported from `module` (`"*"`: any root, imported or not; a default import called directly is the function `default`, titled by its local name) registers argument `handler` (or, for `handler = [1, 2]`, the first listed argument that is a function: node-schedule’s `scheduleJob(spec, fn)` and `scheduleJob(name, spec, fn)`), and the walk runs that argument only (read as discovery reads the call, so a `"*"` entry on a parameter's method names the same argument, and otherwise by the catalog's name for the call, so a receiver known by its written type, such as `this.jobs` typed `Jobs` from `module` or a parameter `jobs: Jobs`, names it too, and a `"*"` entry names it only when no entry that type matches comes before it in the catalog: tests/suggest.rs; a call the entry point matches that is handed no function there registers nothing, so a line site on it names any function made on its line, as Rule 6.10 does (`db.query(sql, () => …)`); an inline function is the handler only when it is that argument, not the first function made in the call, whether the site names the call by its key or the handler by its line, and a function inside another argument of the registration is never it, by line or by key, however deep: `registerAfter("x", wrap("x", () => before()), job)` or `wrap("x", before)` there; the nearest registration around a function decides, so a registration made in an argument that runs first, `registerAfter('outer', () => { registerJob('inner', job) }, …)`, is held to its own handler and is offered, and upkeep (6.17) finds its site the same way: jobs/before-nested.ts); the use case's actor is `actor` and its title the function's last name and the text of argument `title`, else the key of the object property the call is the value of (`createUser: t.procedure…`), else the name alone. Inside a function, the registering function is the entry: the site is `file:KEY` when argument 0 is a key (a string or a name, no spaces) and the handler is not argument 0 (the handler may then be a function made at the file's top level or in the registering function's own body, such as `const run = async () => …`, but not one of its parameters or a name a nested function's parameter hides there), else `file:line` of an inline handler; a named handler made in the same file is its own entry. At the top level of a file only a named handler made in that file is found (no indexed function holds an inline one), wherever the call is outside a function's body (`export const task = cron.schedule('*/10 * * * *', pollInbox)`; an arrow’s expression body is a function's body too, so `export const make = () => () => cron.schedule(…, pollInbox)` is not offered: jobs/factory.ts `makeNamedStarter`; a class’s static fields and blocks run as the module loads and are read, its instance fields only when it is made and are not: `Sweeper`). `form = "file"`: files whose path from the source folder matches `files` (`*` within a name, `**` across folders; at most 32 `/`-separated parts, `MAX_PATTERN`, else the catalog is refused when read, since matching costs the pattern’s parts times the path’s) and that export one of `exports` (a function the file declares with `export`, or exports under that name with `export { handler as GET }`, whose entry is then `handler`; an unexported `GET` is not one, nor a type-only export, `export type { handle as PUT }` or `export { type handle as PATCH }`; `default` is also an anonymous `export default function () {}`, entry `file#default`, but not a default arrow) give one use case per function, titled with the exports it is under and what the last `**` stood for (`GET /users/[id]`; one function exported as `GET` and `POST` is one use case, `GET, POST /teams`). `form = "jsx"`: props matching `props` (`on*` is `on` and a capital) on lowercase elements that are handed a function are DOM events: the event is the prop without `on`, the site the handler's name or the line of an inline one (a line site names only an inline function, so a named handler on that line, `<a onClick={save} /><b onClick={() => …} />`, runs only under its name: components/Mixed.tsx; one element handing one function to `onChange` and `onBlur` gives two use cases with one site, and each runs only its own event's prop; two inline handlers on one line for two props are each given their own event datum, keyed by site and prop: tests/suggest.rs `two_inline_dom_handlers_on_one_line_are_each_given_their_own_event`), and the actor the entry point's (a project's entry for a prop wins over the built-in `on*`; so too when the component’s entry has no site: its DOM events are each the actor the jsx entry point naming the prop gives, else the User, tests/suggest.rs `a_dom_events_actor_without_a_site_is_its_entry_points`). A named handler may be a function made at the module's top level (`onClick={save}`; with a site or without one, so a run of `SaveButton` with no site still hands the User each event: tests/suggest.rs `a_named_dom_handler_made_at_the_top_level_runs_without_a_site`), one the component makes or holds in an object it makes (`onClick={handlers.save}`, components/Row.tsx `RowHeld`, in parentheses too: `RowParen`, or behind a type-only wrapper, `(() => …) as () => void`: `RowWrapped` (a name behind one, `save as () => void`, runs by the attribute’s line, as the walk finds it: `RowNamedWrapped`), and so is a holder, `{ save: … } as Handlers`: `RowHeldWrapped`; not under a name the component also binds to other data, in any block, `{ const handlers = props.actions }`: `RowShadowed`), or a workspace import’s by its own name (`import { save }`); not a member of an import or of an object made at the top level (`imported.save`, `toolbar.save`: `RowImported`), nor a class’s method or prop (`this.save`, `this.props.onSave`: `RowClass`), nor a class’s method by its bare name (`onClick={focus}` beside `class Controller { focus() {} }`: `RowMethod`; a keyed registration’s handler neither, jobs/factory.ts `startMethod`), nor a name the function assigns what is no function (`let save = () => …` then `save = props.onSave`: `RowReassigned`; a keyed registration’s handler neither, `job = null` in its body or a block: jobs/factory.ts `startReassigned`, `startBlockReassigned`; an assignment in a nested function, an expression-bodied arrow’s too, binds nothing until it is called: `const reset = () => (save = null)` leaves `save`, and `handlers`, a handler, `RowResetLater`, `RowHeldReset`; so does one in a class it only declares, whose fields run when it is made, `class Reset { field = (save = null as never) }`: `RowClassField`, `RowHeldClassField`), nor a name the module assigns what is no function at its top level, whether registered there or in a function (`let job = () => …; job = null`: jobs/module-reassigned.ts; `RowModuleSave`), nor for a DOM event a module-level `let`, which the walk reads as a store (`RowTopLet`), since the walk reads neither as a value it knows; one read from a parameter, a prop (`onClick={onPick}`, `onClick={actions.remove}`) or a nested function's, is not offered, since the walk does not run the caller’s function (a block’s binding of the name hides a parameter outside that block, and a nested function's parameter inside the block hides it again: components/Row.tsx `RowBlockShadowsParam`), nor a value that is no function the code makes (`onClick={undefined}`, a package’s `noop`, a member of a local read from a prop, `const actions = props.actions; onClick={actions.remove}`: components/Row.tsx `RowOther`), from which the walk collects no handler. Built in: node-cron `schedule` and node-schedule `scheduleJob` (Scheduler, titled from argument 0), tRPC `*.mutation`, `*.query`, `*.subscription` (Client), Next.js route handlers `**/app/**/route.*`, and DOM events `on*` (User). A call an entry point names is known when it is handed a function as that argument (the value it is handed when it runs, after its arguments ran: `schedule((cb = null, "x"), cb)` hands null, and `schedule("x", cb, (cb = null))` hands `cb`), so the walk does not list it as unknown (Rule 1.6) and does not run that argument where the call is: the function runs later, as its own use case, so a click whose handler calls `cron.schedule(DAILY, () => fetch('/deferred'))` shows no `/deferred` (components/Deferred.tsx; the other functions it is handed still run, and a site entry still runs the registered function as its handler; which argument that is, is read as above whether or not the call could be listed, so a `"*"` entry on a receiver with no catalog name, `registry.enqueueAfter('late', before, job)` on `registry: any` or a tRPC procedure on `t: any`, does not run its handler there either, and neither does a callee the workspace defines, which runs without it (a team’s own `enqueueAfter` that hands the job to a scheduler nothing describes: jobs/wrapped.ts; a workspace class’s method, a function a field holds or one an object a function returns holds alike: jobs/class-wrapper.ts, so the built-in `*.query` and the like defer a function handed to a workspace method of that name too): tests/suggest.rs); `db.query(sql)` matches `*.query` but registers nothing, and stays listed. Only the call form is taught from a call in the app ("Registers a function that runs later"); the design named two forms (call and file); DOM events need a third, since what registers them is a prop, not a call or a file. A call matches the first entry point it fits, built-ins first, both when finding use cases and when deciding a call is known (tests/unknown.rs). Not offered: a handler at or after a spread argument (`registerJob(...names, job)`: which argument is the job is not known, and the call stays listed as unknown), a registration inside a function the registering function declares or binds to a name, React's `useCallback` included (`useCallback(f)` or `React.useCallback(f)` imported from `react` and not hidden where it is called by a parameter or local of that name; another `useCallback`, such as `const useCallback = (run) => …` inside the function, is any call, and what it is handed is read: jobs/local-hook.ts), returns (`return () => cron.schedule(…)`), makes as an arrow’s body (`() => () => …`), or holds in an object property, even of an object handed to a call (`{ daily: () => cron.schedule(…) }`, `register({ run: () => … })`; a call an object property holds is read, `{ nightly: cron.schedule(…) }`), or puts in a class it declares or returns (`class Worker { start() { cron.schedule(…) } }`: the walk only makes the class; its `extends` is read, its static blocks are not, jobs/factory.ts `makeWorker`) (it runs only if called, and the walk only makes it: jobs/factory.ts `makeReturned`, `makeArrow`, `makeHolder`, `makeObject`, `makeWorker`, `startNow`; a function handed to a call, `xs.forEach(() => …)`, or called at once, `(() => …)()`, is still read, and so is one the registering function calls, outside the functions it makes, by the name it binds it to, declares it under, or holds it at in an object it binds (`const run = () => …; run()`, `function go() { … } go()`, `const jobs = { run: () => … }; jobs.run()`: jobs/factory.ts `startCalled`; an alias, `const r = jobs.run; r()`, is not followed; a name the body gives a value twice, `let run = …; run = …; run()`, a declared `function run` assigned again too, is none of these, nor is a path from one, `jobs.run()` after `jobs = …` twice, since which one the call runs takes a walk: jobs/factory.ts `startReplaced`, `startReplacedHolder`, `startDeclaredReplaced`; nor is a call a class’s field or method makes, `class Worker { task = install() }`, which runs only when the class is made: `startClassField`; a function React's `useCallback` keeps under such a name runs where it is called, `const install = useCallback(…); install()`, also assigned, `install = useCallback(…)`, or held, `{ install: useCallback(…) }` then `jobs.install()`: `startCallbackCalled`, `startCallbackAssigned`, `startCallbackHeld`; one nothing calls still runs its dependency list while rendering, `useCallback(() => {}, [cron.schedule(…)])`: `startCallbackDeps`, where they are written, before the kept function's call (`startHookDepsOrder`), and also when the hook is returned, an arrow’s body, or handed to a registration (`startReturnedHookDeps`, `startArrowHookDeps`, `jobs/route-deferred.ts`’s `/hook-dep`); a block’s own `useCallback` hides React's for the block’s functions (`RowBlockHook`); a hook’s function behind a type-only wrapper is still its function (`startWrappedHookRoutes`, `startWrappedEffect`); a call entry point's handler argument behind a type-only wrapper is what it wraps, in discovery and in the walk (`startWrappedJob`, `startWrappedNamed`), and so is an inline DOM handler (`DeferredWrapped`); a function an object holds and hands an element’s event prop runs on the event, so a route it registers is not offered (`DeferredHeld`); a nested function's parameter defaults run only when it is called, so they neither call nor rebind anything (`startDefaultParam`, `RowDefaultReset`, `RowHeldDefaultReset`); a parameter's default and a destructuring default are never read as running, since the walk never evaluates one, at the top level too (`unusedDefault`, `startNestedDefault`, `startDestructuredDefault`); a function `void` only evaluates is only made (`void (() => cron.schedule(…))`: `startVoided`); a block’s destructured binding is a value of its own (`startDestructuredBlock`); so is a block’s own declaration of the name given no value there (`{ let run; run?.() }`: `startUninitShadow`); a kept function behind a type-only wrapper (`useCallback(…) as () => void`) runs where its name is called (`startWrappedHookRun`); a function an array holds is only made, so what it registers is not offered (`const pending = [() => …]`: `startArrayHeld`); so is one a choice or a logical operand gives (`on ? () => … : () => {}`, `on && (() => …)`: `startChosenHeld`); a call before a declarator or an assignment gives the name its value runs nothing (`let run; run?.(); run = …`: `startCalledFirst`; nor does one in the value given, `rerun = useCallback(…, [rerun?.()])`: `startCalledInValue`), a declared function being hoisted; `useCallback(save, [])` keeps the named function `save` as a made one (`RowNamedHook`); calling or handing what it returns calls or hands `save` (`stable = useCallback(install, []); stable()` runs `install`: `startKeptCalled`; `cron.schedule(x, stable)` defers it, so a route it registers is not offered: `startKeptRoutes`; kept by an assignment too, `stable = useCallback(install, [])`: `startKeptAssigned`; and through hooks of hooks, `z = useCallback(a, [])`: `startKeptChained`, `startKeptChainRoutes`; not a function whose name the body gives a value twice, as which one the hook kept is not read without a walk: `startKeptRedefined`); a registration or a prop handed a name before a declarator or an assignment gives it its function gets nothing (`startHandedBeforeValue`, `RowBeforeValue`); a key is read as written, behind a type-only wrapper too (`'wrapped-key' as const`: `startWrappedKey`); a loop’s or a catch’s own binding of the name is a value of its own, `for (const run of callbacks) run()`, or one a loop head or an assignment destructures, `for (run of callbacks)`, `for ([run] of lists)`, `[run] = …`: `startLoopShadowed`, `startLoopAssigned`, `startLoopDestructured`, `startDestructureAssigned`, `startCatchShadowed`; and a function a catalog `[[handler]]` entry takes, `app.post(url, async () => …)` on a typed `FastifyInstance`, runs when the framework calls it, never in the setup, though the route is offered: jobs/route-deferred.ts), a root a parameter or local of its name hides where the call is (a class expression’s own name hides nothing outside it, `const Worker = class cron {}`: jobs/factory.ts `startClassNamed`; `function f(cron) { cron.schedule(…) }` is not node-cron’s; a nested function's parameter or local hides it only inside that function, a declared one’s too (`function go() { const cron = …; cron.schedule(…) }`: jobs/shadowed.ts `startNestedLocal`), and a block’s `let`, `const`, class or function, a loop head’s or a `catch`’s only inside that block, and within it a nested function's parameter of the name hides that block’s written type: `{ const jobs: Jobs = …; xs.forEach((jobs) => jobs.registerAfter(…)) }` is not `Jobs`’s), a handler named as a function of the file that a local of the registering function hides, a local that is data in the registering function's own body though a function it declares makes a function under that name (`const job = supplied.run; function helper() { const job = async () => … }`: only the registering function's own body makes its handlers, digest.ts `startNestedName`), a local that is data though an object in the body has a function under that key (`const run = supplied.run; const actions = { run: async () => … }`: a key binds no name, digest.ts `startObjectKey`), a registration inside the inline handler of another registration (`cron.schedule('outer', () => cron.schedule('inner', …))`: the walk does not run the outer handler where it is registered, so it never meets the inner site; the outer one is offered, jobs/nested.ts; its callee and other arguments are still read), a route or stage event (6.13) inside a registration’s inline handler, for the same reason (`cron.schedule('routes', () => app.get('/later', …))`: only the schedule, jobs/nested.ts `startRoutesLater`; so too inside a function the registering function makes under a name and hands a registration without calling it by that name, `const later = () => app.get('/later', …); cron.schedule('later-routes', later)`, jobs/factory.ts `startLater`, or that a plain `=` assigns it, `let later; later = () => app.get('/assigned-later', …)`, `startAssignedLater`, matched by name in that function, or hands a lowercase element’s entry-point prop, `const later = () => app.get('/later-named', …); <button onClick={later}>`: components/Deferred.tsx `DeferredNamed`), a registration, route or stage event inside an inline function a lowercase element’s entry-point prop holds (`<button onClick={() => cron.schedule(DAILY, …)}>` runs on the click only, so only the DOM event is offered, components/Deferred.tsx, and so does `<button onClick={() => app.get('/later-click', …)}>`, `DeferredRoute`; a component’s props are still read, since the walk may call them), a registration, route or stage event inside a function handed to a React hook, other than `useMemo` (`useEffect(() => cron.schedule('effect', …))` or `React.useLayoutEffect(…)`, the hook imported from `react` and not hidden, as the walk reads hooks: they run when React calls them, which the walk does not; `useMemo`’s runs while rendering and is offered, components/Effect.tsx), a lowercase element’s inline handler on a line where a component was handed an inline one for the same prop before it (`<Widget onClick={() => …} /><button onClick={() => …} />`: a line site matches an inline handler on any element, as hand-written entries need, and the walk collects the first, components/Covered.tsx), and a suggestion whose entry, event and site one the walk collects first already has, and its actor too unless it has a site and no event (the walk collects a site’s first function whatever the actor: `registerJob('daily', …)` then `scheduleJob('daily', …)` is the Queue’s only, jobs/mixed-actors.ts): a second inline handler on a line, a second registration under one key (`cron.schedule(DAILY, …)` twice), or one named handler registered twice (the walk collects one function per site). First is the walk’s order, by file and then where the registration call starts, not where its handler does: a registration under a key inside the argument that runs first of another under that key, `registerAfter('same', () => { registerJob('same', job) }, digest)`, is not offered, since the walk collects the outer call’s handler for the site before its arguments run (jobs/before-nested.ts `startNestedSameKey`); a registration in a function the registering function makes and calls by name is ordered where it is first called, so `const later = () => cron.schedule('called-same', …)`, then `registerJob('called-same', …)`, then `later()` offers the Queue’s (jobs/factory.ts `startCalledSameKey`). `this.field` (a private `this.#field` too, jobs/private-field.ts) and a parameter or local with a written type are named by that type when finding use cases too (`this.jobs.registerAfter`, `jobs: Jobs`), a local alias followed to the type it names, at most four deep as the walk follows it (`type Registry = Jobs`, jobs/aliased.ts); names in types bind nothing (`const f: (cron: string) => string`, an `interface` or `type` declared in the function: jobs/shadowed.ts `startTypedName`). The app teaches one handler argument; a list is written in the catalog file. A jsx prop the catalog names need not be `on` and a capital (`props = "action"`, event `action`), and a named handler may be in parentheses (`onClick={(save)}`); the walk reads both as discovery does. A suggestion’s table names its event. Fixture suggest/entry-points (tests/suggest.rs), with a project `registerJob` wrapper. A DOM event's handler name counts only when the component itself or the file's top level makes a function under it (`const x = () => …`, `const x = useCallback(…)` with React's hook by the name the file imports it under, `useCallback as useCb` or `React.useCallback`, `function x`; a method or an object's `x: () => …` only as the last name of a member path, `handlers.remove` being `remove`, since the walk reads a bare `remove` as unbound: suggest.rs test `an_object_key_names_a_member_path_handler_only`, and upkeep reads both alike): a prop the component was handed (`onClick={onActivate}`) is made by whoever renders it, so it is not a use case of its own, even when another component in the file makes a function by that name (`Opener` and `Closer` in `components/Pair.tsx`), nor is one a parameter of the component hides (`Button({ save })`’s `save`, though the module makes a `save`). Names bound from a call to a workspace function are read from what the callee’s own body returns: a name is made when a return is a function (`const save = makeSave()` with `return () => …`), and a key an object pattern binds when a returned object holds a function under it, made there or one the callee makes (`const { mark } = useMarker()` with `return { mark }`, run by Rule 1.21); a key holding data (`return { onSave: props.onSave }`) is data, and a return that cannot be read there (another call’s result, a spread) is neither offered nor reported broken in upkeep (`MadeFns::maybe`; suggest.rs `a_handler_bound_from_a_workspace_call_is_read_from_what_it_returns`). The same holds for a member of such an object read through the name the whole is bound to (`const actions = useMarker(); onClick={actions.mark}`, as the walk reads it by `fn_fields`): a key holding a function is a handler, one the object lacks is none, and one whose value cannot be read is unsettled (`MadeFns::maybe_keys`; suggest.rs `a_member_of_an_object_a_workspace_call_returns_names_a_dom_event`). None count from an outside package’s call, which may return only data, nor from a call a parameter or local of the function's name hides (`Page(useMarker)` calls the parameter; the site is broken in upkeep too); a returned object behind a type-only wrapper (`return { mark } as const`) is the object it wraps, and a call behind one is the call (`useMarker() as Actions`, awaited too) (suggest.rs tests `a_handler_destructured_from_a_workspace_call_names_a_dom_event`, `a_parameter_hides_a_handler_of_its_name`). A plain `=` that assigns a function makes the name one, for a registration and a DOM event alike (`let job; job = async () => …`: jobs/factory.ts `startAssigned`, components/Row.tsx `RowLetAssigned`). A registration’s handler named as a parameter of the registering function is the block’s when a block nearer the call binds that name, as for a DOM event (`function start(job) { { const job = …; registerJob('x', job) } }`; a nested function's parameter of the name inside the block hides it again: jobs/shadowed.ts `startBlockOverParam`). Without a site, two named handlers on one line for one prop are each run, told apart by name (`<button onClick={save} /><button onClick={remove} />`: tests/suggest.rs `two_named_dom_handlers_on_one_line_each_run_without_a_site`). For a list (`handler = [1, 2]`), a listed name an earlier argument of the call assigns what is no function is not the handler, for discovery and the walk alike, though the handler is chosen before the arguments run (`scheduleJob((cb = null, 'x'), cb, () => job())` runs argument 2: jobs/rebound-arg.ts). A function an assignment makes inside the registering function is only made, as a bound one is, unless a plain `=` gives it a name the function calls: what it registers is offered only then (`start = () => cron.schedule(…)`, then `return start`, is not: jobs/factory.ts `makeAssignedStarter`; with `run()` after it, it is: `startAssignedCalled`). The walk runs no function an object's member or another operator is assigned (`jobs.run = …`, `run ||= …`), so neither is offered, even when called (`startMemberAssigned`, `startOrAssigned`). A block’s `let` with no value is made a function the same way by a plain `=` of one in a statement directly in that block (`if (ready) { let job; job = async () => …; registerJob('x', job) }`: jobs/factory.ts `startBlockAssigned`, components/Row.tsx `RowBlockLetAssigned`); an assignment nested deeper in the block is not read for it.
16. Starting here (6.16). Each unknown call (Rule 1.6, design: Teaching Flowmap) lists the functions it is handed (`starts`), each as a use case could start from it: a workspace function is its own entry, with no site; a function made in the call starts at the box making the call, with the site the walk finds it by (6.10): `file:KEY` when the call has a key (its first argument a string or a name, no spaces, or an object's `url` or `path`), else `file:line` of the function. An object argument holding one function (`router.route({ url: "/jobs", handler: job => … })`) is that function at that argument, so it starts by the call's key (`file:/jobs`); one holding two functions offers neither. An object kept in a variable first (`const options = { url, handler: job => … }; router.route(options)`) is read the same way, but the call did not make its function, so it starts at the function's own line; one holding two offers neither (tests/start.rs `a_function_in_a_stored_object_argument_starts_at_its_line`). A key does not move when lines above it change, so it is used when it names one function: the call is handed that function alone. A call handed two functions gives each its own line, and of two on one line only the first is offered, since a site finds only the first. That holds across calls: a key or line a function the walk met earlier already has (two `queue.process("digest", …)` in one file, two unkeyed calls on one line) is not offered again, and a key belongs to the first function its call is handed, made there or not (`queue.consume("mail", cb)`, or the first of two), so the later function falls back from its key to its line, and from a claimed line to nothing. A line or key is offered only to the function that owns it, the first the walk makes on that line or is handed by a call with that key, in any call, known or not (`queue.process("ping", a => …); queue.later(b => …)` on one line offers only `a`, by its key). A line finds only what a site walk can find there: of a call an entry point names that is handed a function at its handler, only that argument (Rule 6.15). One handed no function there registers nothing, so a site walk finds any function made on its line: `cron.schedule(() => job(), at)`, still unknown since argument 1 is no function, offers argument 0 by its line. A function made elsewhere and handed by name (`const cb = makeHandler(); queue.process("digest", cb)`) starts at the box that made it, at the function's own line: the key names the call, not where the function is made. Every walk reads a call's key only when the call could hand a function, so a call that hands none (`makeKeyed("digest")`, or ``queue.label("digest", `${…}`)``) never has the key, even when a function is made below it, and the key finds the later call's function in the site walk as in the walk that offered it. A spread argument may always hand one (`queue.process("digest", ...[job => …])`, tests/start.rs `a_function_in_a_spread_argument_runs_by_the_call_key`; upkeep reads it the same way, check.rs `a_key_handed_a_function_in_a_spread_is_found`, and reads a handler behind a type-only wrapper, `(job => job) as Handler`, or spread into a literal the call is handed, `{ path, ...{ handler } }`, `[...[h]]`, as the walk does: `a_key_handed_a_wrapped_or_spread_function_is_found`), and a spread of an array written with one function offers it a start at the spread’s argument. A function made in the box of a DOM event’s or a site’s handler while that handler runs (`onClick={() => queue.process("digest", job => …)}`, or the same call inside an inline Fastify route) offers no start: it runs only inside that handler, and an entry holds one site. One made before it runs (`const cb = job => …` while the component renders, handed in the click handler) or in another function the handler calls is found by its own entry and line, so it is offered. A function made in a closure that runs after its maker returned (`makeRegister` returns `() => queue.process("digest", job => …)`, and `main` calls it) offers no start: walked as an entry, the maker only returns the closure and never makes the function. It offers none even while a later call of the same maker runs it (`const r = make(); make(r)`): liveness belongs to the call that made the closure, not to its box. So does that function when a later call reuses the walk that made it (Rule 5.1) and makes it again for other captures (`a_function_a_reused_walk_makes_again_in_a_returned_closure_offers_no_start`). Nor does a function made while a box calls a closure an earlier call made and handed in (`register(run) { if (run) run(() => queue.process("digest", job => …)); return cb => cb() }`, called as `const run = register(); register(run)`): walked as an entry, `run` is unknown and the function handed to it is never called. While a closure is called in a later run than the one that made it, the runs after that one up to the caller’s make no offer; a closure the same run made (`const go = cb => cb(); go(() => …)`) still does. A box’s closure handed to another box and called there while the box runs (`const k = cb => cb(); register(k)`, or a named `runner` calling back into `register`) is not entered again (Rule 1.12), so it makes nothing to offer (tests/start.rs `a_function_made_while_a_handed_closure_runs_offers_no_start`). One made in a closure run while its maker runs (`[1].forEach(() => queue.process(…))`) is offered. The entry’s own box is live only while its body runs: a closure it made (`const register = () => queue.process("digest", j => …)`, handed as a prop) that another component’s click handler calls makes its function after the entry returned, so it offers no start (`a_function_made_by_a_closure_a_handler_calls_offers_no_start`). A call's key names a site handler only in a walk for a site handler: an entry for a DOM event (`event`, `site = "app.tsx:save"`) runs no function that a call keyed `save` in the same file is handed. The other way round, a key that a named DOM event or entry-point prop handler anywhere in the same file also answers to (`<button onClick={save} />` beside `queue.process("save", job => …)`) is not offered: a site walk by `app.tsx:save` would collect the button’s handler too, so the function starts at its line (`a_key_a_named_jsx_handler_shares_starts_at_its_line`). Upkeep reads the same names (`Places::jsx_names`, every entry prop’s handler however bound, as `flow::JsxHandlers` reads it), so a lost line site there is offered its line, never the key (check.rs `a_key_a_jsx_handler_also_names_is_not_offered`). The file is read as written, so the order the walk meets them in does not matter. A prop whose handler a site walk finds by its line without its being made there (`onClick={save as Handler}`) claims that line too: a function handed to an unknown call on it offers no start (`a_line_a_wrapped_jsx_handler_shares_offers_no_start`). A key names only a function made inside the call with it: a factory handed the key and an object (`const cb = makeHandler("digest", {})`) makes its function outside that call, so it starts at its own line, and a site walk by that key runs the function a later call with it is handed (`makeHandler("digest", {}); queue.process("digest", job => …)`), never the factory’s. A box other than the entry where constants pruned a branch (`register(false)` reaching `if (flag)`) offers its functions by line, never by key: walked as an entry its parameters are unknown, both branches run, and the key would find the other branch’s function. A constant `switch` decides too (`register("b")` reaching `switch (kind)`): its case’s function starts at its line. A method call a caller’s object answers (`register(new Worker())` reaching `w.discard(cb)`) decides its box and the boxes above it as a pruned branch does: walked as an entry, the object's class may be unknown, the call is then an unknown one that runs `cb`, and a key there may find `cb`’s function first (`a_key_a_callers_object_decided_is_not_offered`). So does a call of a function a caller’s object holds (`register(makeWorker())`, its returned `{ discard }` called through the datum, Rule 1.21). So does a test decided true with no `else`, which may have cut short a call that registers the key (`if (flag || helper())` with `register(true)`; `a_true_test_without_an_else_a_caller_decided_starts_at_its_line`). A line holding a call entry point’s other argument, when its handler is a local’s value or a member of one (`registerAfter("daily", () => erase(…), job)`, `jobs.run`), offers no start to another function on it: walked as an entry, `job` may be no function and the other argument runs first (`a_line_an_entry_points_other_argument_shares_offers_no_start`). A box is decided also when a callee it runs pruned a branch (`register(false)` handing `flag` to `helper`, whose `if (flag)` registers under the same key): walked as an entry, the callee runs both branches, so the box’s own functions start at their lines. A line that a pruned branch shares (`if (flag) queue.process("digest", a => …); else queue.process("digest", b => …)`, or `flag ? a => … : b => …`) offers nothing: walked as an entry, the pruned branch’s function is the first made there. A pruned branch that makes no function (`if (flag) erase("skip"); queue.process("digest", b => …)`, a `switch` case or a conditional alike) leaves the line’s own function first, so it starts there (`a_line_a_caller_decided_with_a_pruned_branch_making_no_function_starts_there`). A pruned branch counts only on the lines where its functions start: one that ends on a later line (`if (flag) {` … `a => …` … `} queue.later(b => …)`) leaves that line’s own function first, so `b` starts at its line (`a_line_a_pruned_branch_only_ends_on_starts_there`). A call reached more than once keeps one start per argument, the first function found for it: `register()` then `register(save)` offers `save`. Tests/start.rs covers each. Fixture start/project (lines 42-45), tests/start.rs. The app names an unknown call by its line and its narrowest key, since one line can hold two calls. In the app a use case also starts at a function's box (a search hit reveals one): the box id is the entry. The new use case takes the folder and tsconfig of the one on screen; its title starts as the function's name, or the call's last name and its key, and its actor is named by the person. Fixture start/project (`use-case.json`), tests/start.rs: each start analyzes alone and runs only its function. A method on a named import (`import { queue } from "bullish"; queue.process(…)`) is named by its import (`bullish queue.process`, Rule 1.6), as a namespace import's is, so it is listed and the catalog matches it; the fixture's queue is a namespace import. A walk reused at a later call (Rule 5.1) that pruned a branch decides for the callers then running too (`Summary::decides`; tests/start.rs `a_caller_a_reused_walk_decided_starts_at_its_line`). A box above a recursion cut-off (Rule 1.12) offers its functions by line, never by key: with `main` and `register` calling each other, the walk from `main` cuts `register`’s call to `main`, so `register` hands its function with the key first, but walked as the entry `register` the cut falls at `register` and `main`’s function takes the key (`a_key_a_recursion_cut_decided_starts_at_its_line`). A reused walk that met a cut (`Summary::needs`) cuts the callers then running too (`a_key_above_a_reused_walks_recursion_cut_starts_at_its_line`). A depth cut-off counts like a recursion cut: the boxes above the entry when a call is one too deep (`MAX_DEPTH`) offer their functions by line, since walked as an entry the stack is shorter, the deeper call runs, and its function may take the key first (`a_key_above_a_depth_cut_starts_at_its_line`). Such a box offers a function's line only when no other function starts on that line in the text, since what the cut skipped runs in that walk and may make its function first there (`a_line_a_recursion_cut_shares_offers_no_start`); functions inside the handed one do not count, since they are made only once it runs (`a_function_inside_one_above_a_cut_does_not_take_its_line`). An inline cut-off (`MAX_INLINE`, closures of one box called within each other) counts like a depth cut: the count runs on across boxes, so a box reached under its caller’s closures has fewer levels left than when walked as the entry, and its boxes above the entry offer their functions by line (`a_key_above_an_inline_cut_starts_at_its_line`). A decided box offers a function's line only when no other function starts on that line in the text, as a box above a cut does: walked as an entry, the branch it skipped may call a function written on that line, which then makes its function there first (`function before() { queue.later(a => …) } function register(flag) { if (flag) before(); queue.later(b => …) }` on one line; `a_line_a_caller_decided_with_a_pruned_call_to_a_function_on_it_offers_no_start`).
17. Upkeep (6.17). `check::check(src, cases, catalog)` says whether each use case still finds its code by a lookup in the indexed folder, not a walk: the entry's file and function (as `Workspace::find` names them), and a site's file and place. A line site is fine when a function is made on that line (an arrow or function expression, a JSX attribute's inline handler, read through a type-only wrapper, `onClick={(() => save()) as () => void}`, and a handler name or member behind one, `onClick={save as Handler}`, found by its line as the walk names it, never by the name: check.rs `a_wrapped_handler_name_is_found_by_its_line`; a JSX site is a catalog entry prop’s only, so with no `action` entry `<form action={save}>` names nothing: check.rs `a_jsx_site_without_its_entry_prop_is_broken`; a handler a call outside the file's own names returns, `onClick={makeHandler()}`, is unsettled, never broken: check.rs `a_wrapped_or_called_inline_handler_is_not_broken`, and so is a choice or a sequence, `onClick={ready ? save : undefined}` or `onClick={(track(), save)}`, which hands what the walk works out of it: check.rs `a_chosen_or_sequenced_handler_is_not_broken`, or a function declared by name in a function’s own body, which the walk hoists and finds on its line, but not in a block of it, which the walk never makes, check.rs `a_nested_function_declaration_is_made_on_its_line`; `export const main = () => …` is made at the top level, not inside `main`, and a top-level declaration in no function); any other site when a call with that key that is handed a function is made in the file (the key as Rule 6.10 reads it, `route({ url, handler })` included; handed: a function made in an argument or in an object or array argument (`app.get("/jobs", [async () => 1])` has key site `routes.ts:/jobs`, check.rs `a_function_in_an_array_has_the_key_site`); a key a call in its arguments also has, `queue.process("digest", queue.make("digest", f), g)`, is that call's, made first, so `g`'s line is offered no key site (when that call is handed a function, and not inside a function that is itself an argument, which runs later; one in an IIFE or handed to another call counts, as the walk may run it while reading the arguments) (`a_key_a_nested_argument_call_also_names_is_not_offered`), a name the file makes a function under or a workspace function it imports, a local bound to what a call returns (`const h = make()`), a method of the file through `this` (`this.handle`, or `this.handle.bind(this)`), or a member at any depth some file makes a function under, `handlers.scoreCompleted` or `routes.jobs.handler`, or either branch of a choice or a sequence’s last value that is one (`true ? job => save(job) : undefined`, `(config, named)`), as the walk prunes a test it can decide and keeps a sequence’s last value (check.rs `a_keyed_call_handed_no_function_is_broken`); a call handed none, `console.log("digest")`, gives the walk nothing to run), a JSX attribute in the entry's function is handed a function made under that name in that function or at the file's top level (6.15, as Finding use cases names a DOM event's handler: `Closer`'s `onClick={open}` is not healthy because `Opener` in the same file makes an `open`), or the file has a function of that name. A broken one is offered places only from names in the code: the same function in another file (a key site goes with it when that file has the key; a site that does not carry, a line or a key that file does not hand, gives that function’s own sites there, its props of the event or the functions it makes, never the function without one), the one method its class has left besides the constructor, the same key in another file (in the function its call is made in), or for a line site, the functions made in the entry, each by its call's key when that key is the file's only one of that name and its call is handed no other function (`queue.retry("audit", a, b)` runs both, so neither is named by `audit`) and its call is the first with that key handed a function, made there or not (a second `queue.process("digest", …)`, a `queue.process("audit", …)` after that retry, or a `queue.consume("mail", …)` after `queue.consume("mail", cb)` keeps its line, since the walk finds the first by the key, 6.16), else by line. A line site whose function a keyed call handed only that function, the first made for that key, is offered that key site (`key_site`), since a key does not move when lines above it change. A site with an event is found only by a JSX attribute of that event's prop (`onMouseDown={save}` is no `Click`), with no other place standing in for it, and a parameter that hides the name hides it here too, in an arrow’s expression body as in a block (`({ save }) => <button onClick={save} />`), as does a name the component binds to data, in its body or a block around the attribute (`const save = props.onSave`, by the scopes discovery reads, `suggest::Scopes`), and any name a function the component makes around it binds in its own body (a cell renderer’s `const save = …`, `suggest::bound_by`; check.rs `a_dom_event_site_on_a_local_bound_to_data_is_broken`). A line site with an event is found by an attribute of that event on its line handed an inline function, as the walk finds it: a named handler (`onClick={save}`) is found by its name only, so its line is broken and offered `file:save` (check.rs `a_line_site_with_an_event_is_found_by_its_attribute`; a renamed method’s line site with an event goes with it only so, `a_renamed_method_keeps_a_line_event_site_only_for_an_inline_handler`); a broken one is offered that event's attributes in the entry, by handler name, else by line. An object argument’s one function has its call's key (`route({ url: "/jobs", handler })`); with two (`preHandler` and `handler`) the key names neither. A key with several calls handed a function, one of them in a function made by name inside the indexed one (`function later() {…}` in `main`; also one assigned, `later = () => …`, held in an object, `{ run: () => … }`, or made by `useCallback`; check.rs `a_key_in_an_assigned_held_or_callback_function_run_later_is_not_offered`), names no handler: the walk may meet the other first, so it is neither offered as a key site nor as a place. A key site whose file is gone is offered the files that hand the key now, the entry kept when the walk running it reaches the function the call is made in (by the calls and renders it follows, in its own file or another), or the call is at the top level of its own file or one it imports; else the function the call is made in is the entry, and beside it the entry too when the call is in its own file or one it imports, since the lookup does not follow every way the walk does (`new Worker()` runs its constructor: check.rs `a_key_site_moved_into_a_class_the_entry_makes_offers_both`; check.rs `a_key_site_whose_file_is_gone_names_its_registering_function_when_the_entry_does_not_import_it`, `a_key_site_moved_beside_an_entry_that_never_calls_it_names_its_registering_function`). A call entry point (6.15) hands only its handler argument, the first it lists that is a function: a function in another of its arguments, however deep (`registerAfter("daily", wrap(() => before()), () => job())`), is no line site, nor is a keyed call there a key site (`wrap("inner", () => 1)`), and the call's key is the handler’s; a call on a typed parameter (`jobs: Jobs`) or a typed local of the body or a block around it (`const jobs: Jobs = makeJobs()`) is named by its type, by the one rule discovery names it by (`suggest::Scopes::type_of`: a block’s binding unless a deeper parameter hides it, then the nearest nested parameter, then the body’s; one with no written type hides an outer one’s; check.rs `an_entry_point_on_a_typed_local_runs_only_its_handler`). An object argument’s functions are counted at any depth but not inside another function, so `{ url, checks: { before }, handler }` holds two and its key names neither. A JSX handler read through a parameter, `actions.remove` of a prop (or `actions.get().remove`) as well as a bare name, is the renderer’s and finds nothing, as discovery reads it (6.15). A broken site with an event is offered only props of that name and event in other components, never a call's key of the same text (`queue.process("save", …)`). A method renamed while its site stayed keeps the site when it still finds a function in the class’s one method (its key, line or prop); else that method’s own sites are offered, never the method without one (check.rs tests). Every fixture entry and every suggestion of the suggest fixtures checks healthy (tests/upkeep.rs), and each repair in fixture upkeep/project analyzes. A schedule site (6.18) is checked by the keys discovery finds (`suggest::Schedules`), so the two agree. A repeatable add whose client the lookup cannot name (`function every(q: Queue) { return q.add(…, { repeat }) }`, a client the walk names by `every`'s callers) leaves a missing `<queue>:schedule` key in its file unsettled: no problem and no places offered; a file whose repeatable adds are all named, or that has none, is still broken (`suggest::Schedules::read`; check.rs `a_schedule_on_a_client_the_lookup_cannot_name_is_not_broken`). A repeatable call to an imported function a sink names with no class (`import { add } from "jobs"; add("digest", {}, { repeat: 1 })`, or `jobs.add(…)` through `import * as jobs`) has no client, and schedules the queue its target argument names, as the walk finds it; one whose sink names no target argument leaves the key unsettled (suggest.rs `a_repeatable_call_to_a_sink_function_is_a_schedule_of_the_queue_it_names`, `an_imported_sink_function_names_its_queue_by_its_target_argument`). In the app, what a check found is forgotten whenever the settings change, by hand or by the app’s own writes, and a check under way is not kept; the webview checks again, so a repair is never one found for a use case’s old `source`, `event`, `actor` or catalog (`forget_derived`; lib.rs `new_settings_forget_the_caches_and_the_earlier_commit`). A use case whose folder is no longer the project’s, or does not read, has that as its problem, and the other folders’ use cases are still checked (`upkeep::check_folders`; upkeep.rs `a_broken_folder_marks_its_use_cases_and_the_others_are_still_checked`). A line where functions are made inside two different functions offers no key, since a key names one of them (check.rs `a_line_shared_by_two_functions_offers_no_key`), and a function moved to another file keeps its key only when that file's call with the key is made in that function (check.rs `a_moved_function_carries_only_its_own_key`). A DOM event's handler may be a workspace function the file imports (suggest.rs `an_imported_workspace_function_names_a_dom_event`). A function an unindexed function makes (`const save = () => …` inside an IIFE’s arrow) names a handler as the walk runs it; only that function’s parameters and data hide one (suggest.rs `a_function_an_unindexed_function_makes_is_a_handler_to_the_check`). A DOM event site is any component’s the entry renders, in the site's file, as the walk collects handlers in every component it renders: components rendered by a name that resolves to an indexed function are followed from the entry (`<Child />` imported from `./Child`), so `App.tsx#App` with site `Child.tsx:save` is found; when the entry renders one the lookup cannot name (`<ui.Child />`, a local or a parameter of the name), a miss is unsettled, not broken, and a package’s component is not entered (check.rs `an_event_site_in_a_rendered_component_is_found`, fixture react/rendered-child-site). So are the workspace functions each followed function calls or hands a call by a name that resolves to one (`renderButton()`, `items.map(renderRow)`, behind a type-only wrapper too: `items.map(renderRow as …)`, `Places::calls_named`), and through a namespace import when called (`views.renderRow()`; handed as `items.map(views.renderRow)` it is not, as the walk does not run it; a parameter or local of the root’s name hides it; check.rs `an_event_site_in_a_function_called_through_a_namespace_is_found`; and a method of the entry's class called through `this`, `this.renderButton()` or a private `this.#renderButton()`, as the walk calls the class’s method, inherited too: `an_event_site_in_a_method_called_through_this_is_found`; and a local alias of a workspace function, `const render = renderButton; render()`, also through an alias of an alias, `const second = first`, unless a parameter of its name hides it, `items.map((render) => render())`: `an_event_site_in_a_function_called_through_an_alias_is_found`), as the walk enters them; a call resolving to none (`fetch()`) hides nothing, as a component the lookup cannot name does (check.rs `an_event_site_in_a_function_the_entry_calls_is_found`); a call through a local bound to an object it makes or a module it imports (`const helpers = { renderButton }; helpers.renderButton()`, `const views = await import("./views")`) may reach what the lookup cannot name, so a miss is unsettled (check.rs `an_event_site_behind_a_local_object_or_module_is_unsettled`). A local bound to a function made under a name, the file's or a workspace function no binding hides (`const onClick = save`, behind a type-only wrapper too: `save as () => void`), is that function, as the walk reads the local’s closure; one bound to a parameter or rebound to data is data (check.rs `a_dom_event_site_on_an_alias_of_a_made_function_is_found`). React’s `useCallback` of a function written in the attribute (`onClick={useCallback(() => …, [])}`) is an inline handler, found by its line, by the name the file imports the hook under or through React’s default import, unless a local of the name hides it; discovery offers it too (check.rs `a_line_site_on_an_inline_use_callback_is_found`, fixture suggest/entry-points `components/Aliased.tsx`). An alias made after its name was rebound to data (`save = undefined; const onClick = save`) is that data, as the walk reads the name by then; one made before the rebinding is still the function (check.rs `an_alias_of_a_name_rebound_to_data_is_data`). A block’s alias (`if (ready) { const onClick = save; … }`) is read as the body’s is: a function when it names one the block made before it, one a binding around made, or the file's, and data when it names a block’s data or a parameter (check.rs `a_dom_event_site_on_an_alias_in_a_block_is_found`). A handler a rendered component reads from its props (`onClick={onSave}`, `actions.remove`) may hold a function its renderer hands it (`<Child onSave={save} />`), which the walk runs and a lookup cannot name: a named event site there is unsettled, not broken; the entry's own props are what its actor gives, and stay broken (check.rs `a_rendered_components_prop_handler_is_unsettled`).
18. Schedules (6.18). A repeatable job is the Scheduler's use case: the function that adds it, run once when the process starts, gives the job to a queue on a schedule. A catalog `[[sink]]` may name its options argument (`repeat_arg`); a call to it whose options have a `repeat` key, written there or in an object a function returns (`buildMatchScheduleJobOptions(cron)`), is a schedule with site `file:<queue>:schedule`, the queue named as the sink's target is (6.14). Built in: bullmq `Queue.add` (payload 1, options 2). Finding use cases (6.13) reads them without a walk: a method named by such a sink (the first sink in the catalog's order that fits the call decides, as the walk’s lookup does, and it must name an actor and an options argument: a `QueueClient.*` with neither before `QueueClient.add` makes no schedule; suggest.rs `the_first_matching_sink_decides_a_schedule`), its options an object with a `repeat` key of its own, a `const` local of the function holding one (`const opts = { repeat: { every: 1000 } }; q.add("x", {}, opts)`, as the walk reads the value; a parameter of its name around the add hides it, and a `let` does not count; suggest.rs `options_a_local_const_holds_repeat`; a local function of the function returning such an object counts as a workspace one does, `function options() { return { repeat } }` or a `const` arrow, scoped as those locals are, suggest.rs `options_a_local_function_returns_repeat`), or a call to a workspace function whose returned object has one (`{ metadata: { repeat } }` and a `repeat` the function does not return do not count; a parameter or local of the function’s name hides it, `main(options: () => object)`, and so does a function or class the body declares, hoisted, before the add or after it, or in a block around it: `function options() { return {}; }`; suggest.rs `a_parameter_hides_an_imported_repeat_helper`), on a client made for a queue's name (`provider.createQueue(QueueName.X)`, whose type a lookup cannot know, or a local `const q = new Queue("reports")` whose class is imported from the sink's module, by name or through a `*` or default import, `new bull.Queue("reports")`, which the walk types the same way: a `new Set(…)`'s add is no schedule; a client a function makes is its own, and does not rename one made around it, and a parameter hides a client of its name made around it (`function later(q: Other)` in an expression-bodied arrow too); a parameter or local also hides an imported class of its name, or a namespace import’s root (`main(Queue: Other)`, `main(bull: …)`); a class the file declares, or a workspace class it imports, is a client by the interfaces it implements, as `interface_sink` finds it (`class LocalQueueClient implements QueueClient` in the same file); a `module = "*"` sink named by its method alone that names its queue by `target_arg` is a schedule on any value the function was handed or binds, with no client made for a queue (`context.dispatch("digest", job, { repeat })`, as `Run::sink` finds it), but not on an import or a global, nor on a client made by `new` of a class a sink of the method fits, which decides first (a client a call made fits every sink of the method, of a type the lookup does not know, so the first of them that schedules the add is the one, a project’s `QueueClient.add` with `repeat_arg = 1` after the built-in `Queue.add` included, and else the wildcard is still tried; suggest.rs `the_first_matching_sink_decides_a_schedule`, `an_untyped_client_is_scheduled_by_the_first_sink_that_schedules_it`); a client made at the module’s top level is a store the walk changes, not a sink it calls, so its adds are no schedule; the sink's class and method match with `*` as the catalog's lookup does, `Jobs.*` or `*.add`); when the sink names its target argument (`target_arg`) the queue is named by that argument instead, a string or an enum member as the walk names it; an add in a function made by name inside the entry counts only when the entry’s own body reaches that function by calls by name, directly or through another such function (`function unused() { later(); }` that nothing calls does not), and `const save = useCallback(() => …)` with React’s hook is such a function, by `save`, since the walk’s hook returns it uncalled (the hook read as the walk reads hooks, `workspace::react_hook`: a callee in parentheses, `(useCallback)(…)`, is not it, and a member of any import from React is; suggest.rs `use_callback_is_read_as_the_walk_reads_hooks`); an add in a function the walk does not run in setup is no schedule: an inline function any attribute of a lowercase element holds (an `on*` prop’s or an entry prop’s a catalog names, `action`, runs on its own, and any other, `ref`, is data the walk never calls; suggest.rs `an_add_in_a_dom_elements_attribute_is_no_schedule`), one handed to a `useCallback` bound to no name, or one a call an entry point names is handed at its handler, which runs later as its own use case (Rule 6.15: `cron.schedule(at, () => q.add(…))`; suggest.rs `an_add_in_a_registered_handler_is_no_schedule`), the call named as the walk and upkeep name it, a typed receiver by its written type (`jobs: Jobs` the innermost binding’s, `this.jobs` the field’s in the class around; suggest.rs `an_add_in_a_handler_registered_on_a_typed_receiver_is_no_schedule`) (suggest.rs `an_add_in_a_deferred_function_is_no_schedule`), or one the setup only makes, which the walk of the function holding it never calls: one it returns, an arrow’s body, or a property of an object bound to no name (returned, an arrow’s body or a call’s argument, `register({ run: () => q.add(…) })`); a function an object bound to a name holds counts when the entry reaches it by that name (`const jobs = { run: () => q.add(…) }; jobs.run()`, the call read by its dotted name as finding entry points reads it, Rule 6.15), as the walk calls it, and not otherwise (`register(jobs)` alone; suggest.rs `an_add_in_a_function_the_setup_only_makes_is_no_schedule`); and a function made by name that the entry reaches only through such a deferred function does not run either: the calls by name are read by the same rules (`suggest::Setup`), so `const enqueue = () => q.add(…)` called only from `cron.schedule(at, () => enqueue())`, `onClick={() => enqueue()}` or a `useCallback(() => enqueue())` nothing calls is no schedule, while `enqueue()` or `const save = useCallback(() => enqueue()); save()` is (suggest.rs `an_add_reached_only_through_a_deferred_function_is_no_schedule`); a class imported by default (`import Jobs from "@acme/jobs"`) is named by its local name, as the walk names it; an interface behind `export * from "./types"` is followed as a type, so its adapters keep the sink, and so is one a barrel imports and exports again (`import type { QueueClient } from "./types"; export type { QueueClient }`), behind the entry’s `export * from "./barrel"` too (`Workspace::type_at`, type lookups only), at most 8 steps; an interface the package exports under another name is named by that name (`export { Client as QueueClient }` is `QueueClient`, `Workspace::public_type_name`, the package’s entry looked in first; one the entry also exports under its own name keeps it, `export { QueueClient, QueueClient as LegacyClient }`, and so does one the entry declares as `export interface QueueClient` or reaches by `export *` from a file that exports it, whatever alias another file gives it, tests/system.rs `an_interface_exported_under_its_own_name_and_an_alias_keeps_its_own`), both for the adapters that implement it and for what a seam method returns (Rule 1.20), while lookups stay on the declaration (tests/system.rs `an_adapter_of_an_interface_a_barrel_imports_and_exports_uses_its_sink`, `an_interface_exported_under_another_name_is_named_by_it`); the entry is the innermost function that adds it, the actor Scheduler, the title `<queue> schedule`. The setup runs whole, as for a stage event, and only that add is kept, with what the setup computes for it, and the setup’s requests to actors whose answers the add is given (`const settings = await fetch("/settings")` with `settings` in the job; a `fetch("/health")` beside it stays out, fixture actors/schedule-fetch), and its store writes whose datum the add is given; what feeds the add is followed through updates and store writes too, as lineage follows them (`job.settings = settings` keeps the Server’s request, `payload = input` keeps the write and its line from `input`, a status write beside them stays out, fixture actors/schedule-feeds); the Scheduler gives the entry what an actor gives a function it starts, and the add without `repeat` beside it is not part of it. A value made with `new` is made for its first argument's name (a string, an enum member, or what a parameter was given), which names the queue a sink on it goes to. A string is the queue's whole name in kebab case, in the walk and in discovery alike: `new Queue("billing.digest")` and `new Queue("marketing.digest")` are `billing-digest` and `marketing-digest`, two schedules, not one `digest` (tests/system.rs `dotted_queue_names_are_kept_whole`, suggest.rs `dotted_queue_names_are_two_schedules`). A sink on a workspace interface's method (`@acme/queue` `QueueClient.add`) also covers the classes that implement that interface, or whose superclasses do, or an interface that extends it (`class Mem implements ExtendedClient` with `ExtendedClient extends QueueClient`, after the interfaces named directly, nearest first, at most 16; `Workspace::implemented`, tests/system.rs `an_adapter_of_an_interface_extending_the_catalogs_uses_its_sink`): the class is the seam's adapter, and the call is the catalog's, not the class's code. `bullmq`'s `upsertJobScheduler` is not built in: its options are the repeat options themselves, with no `repeat` key, which `repeat_arg` cannot say. Fixture actors/schedules (tests/system.rs links four schedules, one through a namespace import, and an adapter's to their queues; tests/suggest.rs suggests them and checks each healthy). On the private monorepo, with `repeat_arg = 2` on its `QueueClient.add` entry, all 21 schedules analyze and 47 of 50 consumed queues have a producer (was 33). A function handed inline to a React hook other than `useMemo`, `useCallback`, `memo` or `forwardRef` (`useEffect(() => q.add(…, { repeat }))`, `useLayoutEffect`) runs when React calls it, so what it adds is no schedule, directly or through a function made by name it calls; its other arguments are still read (suggest.rs `an_add_in_a_deferred_function_is_no_schedule`). Options an awaited call returns repeat as the call’s do, inline or through a `const` (`q.add("x", {}, await options())`; suggest.rs `awaited_repeating_options_are_a_schedule`). Only the keys an options object was written with count, in the walk as in discovery: a helper’s `{ jobId: "x" }` read for a `repeat` it lacks (`const { repeat } = opts`) is a one-off add, not part of the schedule (tests/system.rs `options_read_for_a_repeat_they_lack_do_not_repeat`). A string with spaces names its client’s queue whole, in kebab case, by `new` and by a seam alike: `new Queue("daily digest")` and `createQueue("daily digest")` are `daily-digest` (tests/system.rs `a_queue_named_with_spaces_is_named_in_kebab_case`). A name loses every trailing `queue`, so reading it again changes nothing: `new Queue("digest-queue-queue")` is `digest` in the walk and in discovery, where a single strip once made discovery offer `digest-queue` and the walk, which normalises a literal and then its path, `digest` (tests/system.rs `a_queue_name_ending_in_queue_twice_is_named_once`, suggest.rs `a_schedule_on_a_queue_named_with_queue_twice_analyzes`). A class implementing several interfaces takes the first sink in the catalog's order among them, as discovery does (`class Mem implements A, B` with `B.add` listed first is `B.add`; `Catalog::first_sink`, tests/system.rs `an_adapter_of_two_interfaces_takes_the_catalogs_first_sink`). A walk that met a repeating add, for a wanted site or not, is not reused (Rule 5.1), since a later call’s add may name a site the first did not (`Run::repeating_adds`; tests/system.rs `a_walk_that_made_a_schedule_is_not_reused`). The setup’s gaps are not the schedule’s, except an `unresolved-call` or `dynamic-dispatch` whose result feeds the add, as its requests are kept: `q.add("tick", build(), { repeat })` with `build` a parameter keeps `unresolved-call build` beside the payload’s `unbalanced`, which it explains, while an `other()` beside it stays out (`Run::gap_data`, each such gap by the opaque datum its call returns; tests/system.rs `a_schedule_keeps_the_gap_of_an_unresolved_call_its_add_is_given`). So is the gap of a call through a field it cannot follow (`this.build()` with `this.build = opts.build`): the opaque result keeps it, and when the call is partly followed each datum it returns keeps it unless an inner call’s gap already explains that datum (`call_one_of`, `member_call`; tests/system.rs `a_schedule_keeps_the_gap_of_a_field_call_its_add_is_given`). What feeds the add is followed into a nested literal’s members too: `q.add("send", { data: { settings } }, { repeat })` keeps the request that answered `settings` (tests/system.rs `a_schedule_keeps_a_request_its_add_is_given_inside_a_nested_literal`). In discovery a block’s own `let`, `const`, function or class hides the options and the client of its name only until the block ends, and those of its names around it are back after it (`const opts = { repeat }; { const opts = {} } q.add("x", {}, opts)` is a schedule; suggest.rs `a_block_hides_options_and_clients_only_inside_it`). A local assigned again (`q = new Queue("beta")`, in a block or not, or by destructuring, `[q] = …` or `({ q } = …)`) names no client and no repeating options after it, since the lookup does not follow control flow: its add is one the lookup cannot name, so a `beta:schedule` site is unsettled, not broken, and no `alpha` schedule is suggested (suggest.rs `a_client_assigned_again_names_no_queue`). A type alias that names one type is followed to it, within the same 8 steps and with a cycle ending the search, for what a class implements and what a seam method returns (`type Client = QueueClient; class Mem implements Client`; suggest.rs `an_adapter_implementing_an_alias_makes_a_schedule`, tests/system.rs `a_seam_returning_an_alias_types_its_result`). A value of a class that implements an interface takes that interface's sink before a wildcard sink of the method (`module = "*"`), as discovery does; a sink the call’s own boundary names still wins (suggest.rs `an_implemented_interface_sink_decides_before_a_wildcard_of_the_method`). A function handed to a sink call (`q.add("once", () => …)`, or a sink the catalog names by an import: `writeFile(…)`, `fs.writeFile(…)`, fixture actors/schedules `worker/sinked.ts`) is made, not run, so an add inside it is no schedule; so is one a `[[handler]]` entry takes on a receiver of its type (`app.post(url, () => …)`, `app: FastifyInstance`, `worker/handled.ts`), which the framework calls later; an IIFE in the arguments still runs (suggest.rs `a_function_handed_to_a_sink_does_not_run`). A helper’s options repeat through a `const` of its own body’s statements that holds them and that no other binding in the body shadows (`const opts = { repeat }; return opts`); a `let`, or a `const` of a function made in it, is not followed (suggest.rs `options_a_helper_returns_through_its_own_const_repeat`). A class made inside a function is not indexed, so the walk never runs its methods: an add in one, or in a function only such a method calls, is no schedule and its site is broken, while a top-level class's method is an entry of its own (suggest.rs `an_add_in_a_nested_class_is_no_schedule`). A client made by `new` of a class no sink of the method fits takes a `module = "*"` sink named by the method alone, as the walk falls back to it, for its queue and for what it is handed (`new Client("all")` from an outside module with only the wildcard `add`, `target_arg = 0`; suggest.rs `a_wildcard_sink_names_the_queue_of_a_client_no_class_sink_fits`). A name bound with a written type (`main(q: Queue)` of bullmq) takes its type’s sink before a `module = "*"` sink of the method, as the walk’s lookup does: bullmq’s `Queue.add` adds to the queue the callers made the client for, so the add is unsettled, not offered under the wildcard’s target; untyped, or of a type no sink fits, the wildcard names it (suggest.rs `a_typed_parameter_takes_its_class_sink_before_the_wildcard`). Options behind a type-only wrapper repeat as the walk reads them (`{ repeat } as const`, `satisfies`, `opts!`; suggest.rs `options_behind_a_type_assertion_repeat`). A helper returning options spread from repeating ones repeats, a `const` of its own or a nested literal (`return { ...base, jobId }`; `a_helper_returning_spread_options_repeats`). A helper returning another helper’s call repeats when that one does, followed up to four helpers deep and never round a cycle, and never into a parameter, local, catch parameter, declared function or class, or name the helper assigns (`defaults = () => ({})`, destructuring too) of the helper’s own (`function options(defaults) { return defaults() }`) (`return defaults()`, `async () => await defaults()`; `a_helper_returning_a_helpers_options_repeats`). A queue client behind a type-only wrapper is the client it wraps (`new Queue("mail") as Queue`; `a_wrapped_queue_client_schedules`). A function setup only makes is no schedule behind a type-only wrapper too (`(() => q.add(…)) as F`), nor one an array holds, handed to a call or bound to a name (`register([() => q.add(…)])`, `const tasks = [() => q.add(…)]`), nor one an object holds behind a type-only wrapper, the object’s or the function’s (`{ run: () => q.add(…) } as const`, returned or handed too), nor one an object holds or spreads inside a loose one (`register({ nested: { run: () => q.add(…) } })`), nor one a wrapped assignment makes (`later = (() => q.add(…)) as F`) unless its name is called; an unnamed `useCallback`'s dependencies run while rendering (`useCallback(() => {}, [q.add(…)])`): `a_wrapped_or_stored_function_is_no_schedule_and_a_hooks_dependencies_are`. A local helper returning a helper’s call (`function options() { return defaults() }`) repeats when that one does, the file’s or a local declared before it, as the walk calls through them; a parameter of the called name hides the file’s: `a_helper_returning_a_helpers_options_repeats`. An add in a function under a name the setup gives a value twice (`let run = …; run = () => {}; run()`) is not found, as the walk calls the replacement (`a_schedule_in_a_replaced_function_is_not_found`); nor under a path from one (`jobs.run()` after `jobs = …` twice), nor one called only before its name has the function (`let run; run?.(); run = () => …`). A function a choice or a logical operand makes (`on ? () => … : () => {}`, `on && (() => …)`) or an object an array holds (`[{ run: () => … }]`) is only made; a parameter default (`(x = (q = …)) => x`) runs only when its function is called, so it leaves the clients around it, and a block’s own binding of the name (`{ let run; run?.() }`) is another function (`a_wrapped_or_stored_function_is_no_schedule_and_a_hooks_dependencies_are`). A helper’s return in a branch whose test literals alone decide (`if (false)`, `!true || 1 === 2`) is read as the walk prunes it, directly or through a returned helper (`a_helper_returning_a_helpers_options_repeats`); a test by a constant’s name is not decided. A return after one that always ends the helper, outside any branch its literals do not decide, is never reached (`if (true) return {}; return { repeat }`), as the walk stops there; a choice (`true ? undefined : q.add(…)`) and an `if` decided by literals are pruned in the add’s function too, and in what it calls (`what_the_walk_prunes_or_never_evaluates_is_no_schedule`), the decided choice’s test too, which the walk never evaluates (`(q.add(…) || true) ? 1 : 0`). What follows a statement that always ends the function is never read (`return; q.add(…)`), save the functions declared after it, which are hoisted, nor is a closure `void` only evaluates (`void (() => q.add(…))`). A parameter’s default is never read, as the walk never evaluates one, and an object a choice or a logical operand gives is loose, so its functions are only made. A name a kept hook holds runs what it keeps, `const stable = useCallback(install, []); stable()`, unless the body gives a name on the way a value twice or calls it before it has one (`a_function_kept_by_use_callback_runs_where_its_hook_is_called`). A field written with a client made from a name keeps that name: `this.queue = new Queue("digest")` is `digest` (tests/system.rs `a_field_written_with_a_made_queue_is_named_by_it`). Options that spread repeating options repeat (`{ ...opts }`, also stored in a `const` and spread again), in discovery and in the walk, which reads a spread it cannot flatten as the spread value’s keys; a spread of options that do not repeat, or of a `let` assigned again, does not (suggest.rs `options_spread_from_a_repeating_const_repeat`). A function an assignment makes in the entry counts only when a plain `=` gives it a name the entry reaches by calls by name, as for entry points (6.15) and as the walk runs it (`let start; start = () => q.add(…); start()`); never called, a member’s (`jobs.run = …`) or by another operator (`run ||= …`), its add is no schedule (suggest.rs `an_assigned_function_schedules_only_when_called_by_its_name`). A `new` of a workspace class is a client by the interfaces it implements only, as the walk types it (`interface_sink`): a sink of the class's own method (`Adapter.add` with `repeat_arg`) makes no schedule when its interface's sink has none (suggest.rs `a_workspace_class_is_a_client_by_its_interfaces_only`). A seam method is read from the type the package’s entry exports under the call’s first name, as `public_type_name` reads the package; a package with no root entry, or whose entry does not name it, by what one of its files exports, never a private namesake in another file (suggest.rs `a_seam_is_read_from_the_package_entry_before_a_private_namesake`).

### Fixture `actors/delivery`

```tsx
// ExportButton.tsx
import React from "react";
import { fileSave } from "browser-fs-access";

export function ExportButton({ drawing }: { drawing: Blob }) {
  return (
    <button onClick={() => fileSave(drawing, { fileName: "drawing.png" })}>Export</button>
  );
}
```

`entry.json`: `{ "entry": "ExportButton.tsx#ExportButton", "actor": "Host" }`

```
actor Host : entry ExportButton.tsx#ExportButton
actor User : dom-event onClick ExportButton.tsx:6
exchange actor:Host -> ExportButton.tsx#ExportButton : {drawing} -> {<button>}
exchange actor:User -> ExportButton.tsx#ExportButton : {Click} -> {drawing}
annotate ExportButton.tsx#ExportButton : creates {<button>}
annotate ExportButton.tsx#ExportButton : delivers {drawing}
```

Two use cases share one box: the Host renders the button; the User clicks it and gets the drawing as a file. This is the top line of the Export as PNG diagram, `Exchange {Click} For {blob}`, in miniature.

## Rule 7: React

1. **Wrappers.** `memo`, `forwardRef` and their `React.` forms are unwrapped: the box is the inner function, named by the outer binding.
2. **Derived values.** `useMemo(f, deps)` is a creation in the component: its result is `f`'s return datum. `useCallback(f, deps)` yields a function, which is a resolution fact, not data.
3. **State.** `const [s, setS] = useState(init)` is a store `store:<file>#<Component>.s`. Reading `s` is a store read; calling `setS(v)` is a store write (Rule 3). `useReducer` is the same, with `dispatch(action)` writing `action`.
4. **Elements.** `<C a={x} />`, with `C` a workspace component, is an exchange from the enclosing box to `C`. Attributes expand like an object literal (Rule 2.5), `children` included; function-valued attributes are resolution facts. Got back is `C`'s rendered datum (Rule 6.4). Intrinsic tags such as `<li>` are not boxes.
5. **Callback props.** A call to a function prop (`onPick(item)`) resolves to each function passed for that prop at the component's JSX sites. Each is an exchange from the component to the box enclosing the passed function. The use case that rendered the component supplies the function, so the Tier 1 walk resolves it. When the use case starts inside the component, with no rendering site in it, Tier 2 resolves the prop through its declared type, and Tier 1 writes `gap … : unresolved-call`.
6. Class props. `this.props` in a class component is data its renderer gave it at render, not a store. A method that reads `this.props.x` gets `{x}` from the Host: `exchange actor:Host -> App.tsx#App.getName : {name#2} -> ∅`, with `actor Host : render App.tsx#App`. Fixture `react/class-props`.

### Fixture `react/callback-prop`

```tsx
// List.tsx
import React, { memo, useMemo } from "react";

type Props = { items: string[]; onPick: (item: string) => void };

export const List = memo(function List({ items, onPick }: Props) {
  const sorted = useMemo(() => [...items].sort(), [items]);
  return <ul>{sorted.map((item) => <li onClick={() => onPick(item)}>{item}</li>)}</ul>;
});

// Page.tsx
import React, { useState } from "react";
import { List } from "./List";

export function Page({ items }: { items: string[] }) {
  const [picked, setPicked] = useState<string | null>(null);
  return <List items={items} onPick={(item) => setPicked(item)} />;
}
```

`entry.json`: `{ "entry": "Page.tsx#Page", "actor": "Host" }`

```
actor Host : entry Page.tsx#Page
actor User : dom-event onClick List.tsx:7
tier2: exchange List.tsx#List -> Page.tsx#Page : {item} -> ∅
exchange Page.tsx#Page -> List.tsx#List : {items} -> {<ul>}
exchange Page.tsx#Page -> store:Page.tsx#Page.picked : {item} -> ∅
exchange actor:Host -> Page.tsx#Page : {items} -> {<ul>}
exchange actor:User -> List.tsx#List : {Click} -> ∅
annotate List.tsx#List : creates {<ul>} from {sorted}
annotate List.tsx#List : creates {sorted} from {items}
annotate store:Page.tsx#Page.picked : updates {picked} from {item}
part item of sorted
tier1: gap List.tsx#List : unresolved-call onPick List.tsx:7
```

`Page` returns `<List …/>`, which is the exchange with `List`, so the Host gets `List`'s `<ul>`. The click gets back `∅`: picking writes state and delivers nothing.

### Fixture `tier2/typed-callback-prop`

The use case starts inside the component, so no rendering site supplies `onExport`. Its declared type, `App["onExport"]`, leads the checker to the method.

```tsx
// App.ts
export class App {
  onExport(doc: string) {
    return new Blob([doc]);
  }
}

// Modal.tsx
import React from "react";
import { fileSave } from "browser-fs-access";
import type { App } from "./App";

// Größe 🙂: non-ASCII before the call site checks UTF-8 to UTF-16 positions.
type Props = { doc: string; onExport: App["onExport"] };

export function Modal({ doc, onExport }: Props) {
  return (
    <button
      onClick={() => {
        const blob = onExport(doc);
        fileSave(blob);
      }}
    >
      Export
    </button>
  );
}
```

`entry.json`: `{ "entry": "Modal.tsx#Modal", "actor": "Host" }`

```
actor Host : entry Modal.tsx#Modal
actor User : dom-event onClick Modal.tsx:11
tier2: exchange Modal.tsx#Modal -> App.ts#App.onExport : {doc} -> {blob}
exchange actor:Host -> Modal.tsx#Modal : {doc} -> {<button>}
exchange actor:User -> Modal.tsx#Modal : {Click} -> {blob}
tier2: annotate App.ts#App.onExport : creates {blob} from {doc}
annotate Modal.tsx#Modal : creates {<button>}
annotate Modal.tsx#Modal : delivers {blob}
tier1: gap Modal.tsx#Modal : unbalanced {blob}
tier1: gap Modal.tsx#Modal : unresolved-call onExport Modal.tsx:12
```

`onExport` is called, so it is a function, not data, and the Host gives only `{doc}` (Rule 1.2). At Tier 1 the call's result is still `blob`, but nothing made it, so the User still gets it and `Modal` is unbalanced (Rule 9.3).

## Rule 8: use-case slicing

The unsliced trace of Export as PNG includes the SVG and clipboard exports, the dialog preview and about fifty store reads in `App.render`. Slicing removes them.

1. **Use case.** One entry with its actor. Every rule above runs per use case.
2. **Forward pass.** From the entry, propagate constant arguments (literals, enum members, `as const` values) into callees, one context per distinct set of constants. Prune branches whose condition is decided by them: `===`, `!==`, `switch`, and literal booleans.
3. **Reachability.** Keep calls on surviving branches only.
4. **Backward pass.** From the use case's outputs (delivered data, the entry's got-back set, and store writes) keep only exchanges and annotations on their lineage. Everything else is dropped, however reachable. A call that leads to a box doing kept work is kept with it.
5. Slicing never removes a `gap` on a surviving path: an unknown there may be an output's source.
6. Conditions. An exchange inside a branch the forward pass could not decide ends with `when <source text>`: the condition of the asker's own branches, joined with `&&`, on one line and cut to 80 characters. The else side is `!cond`; `a && f()` runs f `when a`, `a || f()` `when !a`, `a ?? f()` `when a == null`; an undecided switch case is `when d === v`. Conditions of a caller's branches are not repeated on its callee's lines. After an undecided if, a local holds what either branch left in it. The diagram draws these lines dashed. Fixture `slicing/conditional`.
7. Errors. A `catch` block runs `when throws`, a `.catch(f)` callback `when rejected`, and a `finally` block or callback always. The caught error is made by the box that catches it. Fixture exchanges/calls-run. Found on hono, whose `#dispatch` hands errors to `#handleError`.
8. Requests to actors are outputs. What a box gives an actor (a Database query, a header to the Client) is an output like a store write, whatever its answer is used for. A call to a box whose kept work reaches outside (asks an actor, writes a store, or calls a box that does) is kept, whatever it gets back. Fixture actors/database; found on cal.com, whose `findUnique` result only decides branches.

### Fixture `slicing/constant-branch`

```ts
// export.ts
import { fileSave } from "browser-fs-access";

const scene = { doc: "" };

export function setDoc(doc: string) {
  scene.doc = doc;
}

export async function onExportPng() {
  await exportAs("png", scene.doc);
}

async function exportAs(type: "png" | "svg", doc: string) {
  if (type === "svg") {
    const svg = toSvg(doc);
    await fileSave(svg, { fileName: "doc.svg" });
  } else {
    const png = toPng(doc);
    await fileSave(png, { fileName: "doc.png" });
  }
}

function toSvg(doc: string): Blob {
  return new Blob([doc], { type: "image/svg+xml" });
}

function toPng(doc: string): Blob {
  return new Blob([doc], { type: "image/png" });
}
```

`entry.json`: `{ "entry": "export.ts#onExportPng", "actor": "User", "event": "Click" }`

```
actor User : entry export.ts#onExportPng
exchange actor:User -> export.ts#onExportPng : {Click} -> {png}
exchange export.ts#exportAs -> export.ts#toPng : {doc} -> {png}
exchange export.ts#onExportPng -> export.ts#exportAs : {"png", doc} -> {png}
exchange export.ts#onExportPng -> store:export.ts#scene : ∅ -> {doc}
annotate export.ts#exportAs : delivers {png}
annotate export.ts#onExportPng : reads {doc}
annotate export.ts#toPng : creates {png} from {doc}
part doc of scene
```

`"png"` decides `type === "svg"`, so `toSvg` and the SVG `fileSave` are pruned. `setDoc` is not reachable from the entry. `scene` is a store because `setDoc` mutates it, even though this use case only reads it. `Blob` is a built-in outside both catalogs, so `toPng` creates `png` from its data argument; the MIME string is a constant, not a datum.

## Rule 9: balance and gaps

1. **Balance.** For each box, Out ⊆ In ∪ Reads ∪ Creates ∪ Updates.
   - In: data given to the box, and data it got back from its own exchanges.
   - Out: data it gives, data it answers with, and data it delivers.
2. Each datum in Out that the right side does not cover is written `gap <box> : unbalanced {x}`.
3. **Gaps are never filled.** The analyzer does not invent a creation, a name or a callee to make a box balance. The result of an unresolved or dynamic call is still a datum, named by its binding, that no box creates: it travels on, and the first box to pass it on is unbalanced.
4. **Gap sites.** Every gap other than `unbalanced` names `file:line` and the source text of the call:
   - `unresolved-call`: the callee is a name no tier can resolve.
   - `dynamic-dispatch`: the callee is chosen at run time (computed key, `any` receiver). Unlike an external call (Rule 1.6), it creates nothing.
   - `unknown-type`: a datum's type, needed for `?` or for a catalog match, is unknown.
   - `depth-limit`: summary iteration stopped (Rule 5).

### Fixture `gaps/dynamic-dispatch`

```ts
// dyn.ts
export function run(id: string) {
  const record = (globalThis as any)[id]();
  return record;
}
```

`entry.json`: `{ "entry": "dyn.ts#run", "actor": "Host" }`

```
actor Host : entry dyn.ts#run
exchange actor:Host -> dyn.ts#run : {id} -> {record}
gap dyn.ts#run : dynamic-dispatch dyn.ts:2 (globalThis as any)[id]()
gap dyn.ts#run : unbalanced {record}
```

The diagram still shows the Host getting `record` back, with the gap marked on `run`, rather than hiding the exchange or guessing its source.

## Rule 10: closed boxes

A closed box is computed from the function-level trace, never by re-analysis, so every level agrees with the one below it.

1. **Containment.** A folder contains its files and subfolders; a file contains its functions and its stores.
2. **Exchanges.** An exchange between two boxes inside closed box `B` disappears. One that crosses `B`'s edge is redrawn from or to `B` with its sets unchanged. Identical redrawn lines merge; lines with different sets stay separate.
3. **Annotations.** `B`'s annotations are the union of its children's, restricted to data that cross `B`'s edge (Rule 4.2 at `B`'s boundary). `from` sets are traced through internal exchanges back to data entering `B`.
4. **Create then update.** A datum created inside `B` and updated inside `B` becomes one `creates {x} from {…}`, joining both sets.
5. `name` lines are written at function level only; `part` lines survive only for data still shown.
6. **Groups.** A person may name some of a folder's direct children (or the system's) as one box, in
   `.flowmap/groups.toml`: `[[group]]` tables with `name`, `parent` (a folder id such as `crates/`, or `.`), `members`
   (globs matched against each child's own name, `flowmap-lang-*`) and an optional `note`. A group is a box between its
   parent and the children it matches: `parent ⊃ group ⊃ member`. Its id is `group:<parent>|<slug>`, the slug being the
   name in lowercase with every run of other characters as one `-`. Rules 10.2 to 10.4 hold at its edge unchanged, since
   a group only changes which box a function folds to. Groups are claims, not facts from the code: a child in two
   groups belongs to the first, and a group that matches nothing, a member pattern that matches nothing, a missing
   parent and a child in two groups are reported, never fixed. Groups do not nest, and the system view has none. With
   no groups the boxes are the folders'. Fixture `groups/project` (with `groups.toml`, read by `tests/groups.rs`).

### Fixture `identity/rename`, `--level file`

```
actor Host : entry app.ts#onSave
exchange actor:Host -> app.ts : {draft} -> {receipt}
exchange app.ts -> store.ts : {draft, tag} -> {receipt}
annotate app.ts : creates {tag}
annotate store.ts : creates {receipt} from {draft, tag}
```

The `save` → `persist` exchange is inside `store.ts`, so it disappears; `persist`'s creation becomes the file's.

### Fixture `mutation/through-callees`, `--level file`

```
actor Host : entry canvas.ts#onRender
exchange actor:Host -> canvas.ts : {items} -> {canvas}
annotate canvas.ts : creates {canvas} from {items}
```

`onRender` creates `canvas`, `paint` and `addLine` update it, all inside `canvas.ts`: the closed file shows a single creation. `item` no longer crosses any edge, so `part item of items` is gone.

## Acceptance: Export as PNG

Milestone one is met when the analyzer, run on excalidraw at commit `4372494d` with the entry below, passes three checks. Paths are relative to `packages/excalidraw/`.

`entry.json`: `{ "entry": "components/ImageExportDialog.tsx#ImageExportModal", "actor": "User", "event": "Click", "site": "components/ImageExportDialog.tsx:438" }`

The hand-built prototype trace is not the golden. Reading the source against Rules 1–10 shows it skipped helper exchanges and named some data loosely (see Reconciliations). So the checks are structural; the full trace is blessed only after they pass and its diff against the prototype has been reviewed.

**Status, 2026-12-07: met at Tier 2.** The checks live in `fixtures/acceptance/excalidraw-export-png/checks.txt` and run in `tests/acceptance.rs` when `FLOWMAP_EXCALIDRAW` points at a checkout. Tier 2 needs excalidraw's dependencies, installed with `pnpm install --ignore-scripts`: without them the literal type of `EXPORT_IMAGE_TYPES.png` is unknown, the slice cannot decide `exportCanvas`'s branches, and the SVG branch stays. The run takes about a second and yields about 360 lines. The checks stay line by line rather than a full golden trace, so harmless changes elsewhere in the trace don't fail the run.

### Check 1: required edges and annotations

```
exchange actor:User -> components/ImageExportDialog.tsx#ImageExportModal : {Click} -> {blob}
edge components/ImageExportDialog.tsx#ImageExportModal -> data/index.ts#prepareElementsForExport
tier2: edge components/ImageExportDialog.tsx#ImageExportModal -> components/App.tsx#App.onExportImage
edge components/App.tsx#App.onExportImage -> components/App.tsx#App.getName
edge components/App.tsx#App.onExportImage -> data/index.ts#exportCanvas
edge data/index.ts#exportCanvas -> scene/export.ts#exportScene
edge scene/export.ts#exportScene -> scene/export.ts#exportToCanvas
edge scene/export.ts#exportToCanvas -> renderer/staticScene.ts#renderStaticScene
edge data/index.ts#exportCanvas -> data/blob.ts#canvasToBlob
tier2: edge data/index.ts#exportCanvas -> data/image.ts#encodePngMetadata
edge data/index.ts#exportCanvas -> data/filesystem.ts#fileSave
annotate data/blob.ts#canvasToBlob : creates {blob} from {canvas}
annotate data/filesystem.ts#fileSave : delivers {blob}
annotate renderer/staticScene.ts#renderStaticScene : updates {canvas} from *
```

`edge A -> B` matches any exchange from `A` to `B`; `from *` matches any set. Each `tier2:` line is a `gap` in the Tier 1 run: the callback prop `onExportImage` and the dynamic `import("./image")`.

The Tier 1 run is shorter than these lines suggest. With `onExportImage` unresolved, no result of `prepareElementsForExport` reaches the actor, so the slice keeps only `actor:User -> ImageExportModal : {Click} -> ∅` and the `unresolved-call onExportImage` gap at `components/ImageExportDialog.tsx:439`. Its checks are that line, that gap, and Check 2.

### Check 2: nothing off the slice

No box from the SVG export, clipboard export, blob export or dialog preview appears, and `App.render` has no store reads in this use case. Concretely, none of these boxes may appear: `scene/export.ts#exportToSvg`, `scene/export.ts#exportToBlob`, `clipboard.ts#copyBlobToClipboardAsPng`, and any box reached only from the preview's render path.

### Check 3: balance

Every box kept by the slice balances, or carries a gap that names a site. No `unbalanced` gap without a second gap explaining it.

At Tier 2 no box is unbalanced. The one gap is `dynamic-dispatch` at `data/restore.ts:1321`, a call through `LegacyAppStateMigrations[legacyKey]`.

### Reconciliations with the prototype

The blessed trace will differ from the prototype in these places. Each follows from a rule above, so the prototype changes, not the rule.

1. `this.state` passed whole is datum `state` (Rule 3.3); `appState` becomes its local name in `exportCanvas`.
2. `this.getName()` is an exchange with `App.getName`, which reads `name` from `state`, not a store read by `onExportImage` (Rule 5).
3. The “App instance” store splits into `store:…#App.fonts` and `store:…#App.renderEnvironment` (Rule 3.2).
4. `"Export to PNG"` is datum `description`, named by its key (Rule 2.5).
5. `fileSave`'s result is datum `fileHandle?`, named by `onExportImage`'s binding; “fileSave result” goes away. It shares its name with `exportCanvas`'s `fileHandle` option, a different datum (Rule 2.7).
6. Helpers the prototype skipped become exchanges: `configExportDimension`, `updateImageCache`, `getExportRenderEnvironment`, the `Scene` methods behind `getNonDeletedElements`.
7. `transforms` annotations become `creates … from` (Rule 4); `JSX` becomes `<Dialog>` and `<div>` in the render use case (Rule 6.4).
8. `encodePngMetadata` and the `setState({ fileHandle })` write depend on `this.state.exportEmbedScene`, which is not a constant, so both stay in the slice (Rule 8.2).
9. The `type` argument is datum `EXPORT_IMAGE_TYPES.png`, named by its source text (Rule 2.4). Tier 2 reads its literal type `"png"`, which decides `exportCanvas`'s branches (Rule 8.2).
10. fileSave's result is named `fileHandle`, without the `?`. `fileSave` now shows `creates {fileHandle}`, and the `setState({ fileHandle })` write is in the slice (Rule 3.7).
11. `getName`'s `name` comes from `store:…#App.props` and `store:…#App.state`, because `this.props` is still treated as a store (see the open question).
12. Each call site makes its own data, so the results of `t()` at different sites are different data and leave the slice when nothing uses them.
13. `canvas` reaches `canvasToBlob` through `new Promise(executor)` and `.then`. `getContext` makes the context a part of the canvas, so drawing through the context updates `{canvas}`.
14. `name` stays in the slice as an argument to the sink `fileSave`, though `fileSave` does not deliver it.

## Acceptance: hono app.fetch

The second corpus use case, hand-traced from the source before the analyzer ran on it. Hono is a library: a request comes in through `app.fetch` and a Response goes out, and the route handler is whatever the app registered, so it is an expected gap. Status, 2026-12-09: met at Tier 1 and Tier 2 (the traces are the same), in about half a second, with about 300 lines. The checks run in tests/acceptance.rs when FLOWMAP\_HONO points at a checkout.

Corpus: hono 5.0.0 at commit `f2d1868`, dependencies installed with `pnpm install --ignore-scripts`. Paths are relative to `src/`; Tier 2 uses `tsconfig.build.json`.

`entry.json`: `{ "entry": "hono-base.ts#Hono.fetch", "actor": "Host" }`

### Hand trace

1. `actor:Host -> hono-base.ts#Hono.fetch : {request, rest} -> {res}`. `fetch` is an arrow function in a class property (hono-base.ts:415); `rest` is its `...rest` parameter, read as `rest[0]` and `rest[1]`, which are `rest` itself (Rule 4).
2. `Hono.fetch -> Hono.#dispatch` (hono-base.ts:420), given `request` and `rest`, with `request.method` passed inline. `#dispatch` is a private method (hono-base.ts:341).
3. `Hono.#dispatch -> Hono.#dispatch` with `"GET"`, when `method === 'HEAD'` (hono-base.ts:350); the outer call wraps the result in `new Response(null, …)`.
4. `this.getPath(request, { env })` (hono-base.ts:353): `getPath` is a field set in the constructor to `options.getPath ?? getPath` or `getPathNoStrict` (hono-base.ts:181). Proposed: exchanges with `utils/url.ts#getPath` and `utils/url.ts#getPathNoStrict`, plus a dynamic-dispatch gap for `options.getPath`. `path` is created by getPath from request.
5. `this.router.match(method, path)` (hono-base.ts:354): `router` is a store, the route table (`store:hono-base.ts#Hono.router`), read by #dispatch. Its value is set by the subclass constructor (hono.ts:26) to `options.router ?? new SmartRouter(…)`. Proposed: an exchange with `router/smart-router/router.ts#SmartRouter.match`, plus a dynamic-dispatch gap.
6. `#dispatch -> context.ts#Context.constructor` (hono-base.ts:356), given `{env, executionCtx, matchResult, path, request}`; the handlers in the options are functions, not data (Rule 1.2). The constructor writes its fields: `store:context.ts#Context.#rawRequest`, `#path`, `#matchResult`, `env`, `#executionCtx`.
7. The route handler, `matchResult[0][0][0][0](c, …)` (hono-base.ts:369) and `handler(context, …)` in compose (compose.ts:54): dynamic-dispatch gaps. Expected; they are the app's code.
8. Not found: `#dispatch -> hono-base.ts#notFoundHandler` when no handler answers (hono-base.ts:380, 383), and `compose -> notFoundHandler` (compose.ts:70). Proposed, as in 4: the `#notFoundHandler` field's initializer (hono-base.ts:195) is a callee, and `app.notFound(handler)` assigning a parameter adds a dynamic-dispatch gap. `notFoundHandler -> context.ts#Context.text` with `{"404 Not Found", 404}` (hono-base.ts:32): `text` is a getter that returns the function called.
9. `Context.text -> Context.#newResponse` (context.ts:777) and `Context.text -> setDefaultContentType` (context.ts:780); `#newResponse -> createResponseInstance` (context.ts:718), which creates the Response with `new Response` (context.ts:336). `text` and `#newResponse` read `#preparedHeaders`, `#status`, `#res` and `finalized`.
10. Several handlers: `#dispatch -> compose.ts#compose` (hono-base.ts:386), given `matchResult`, then `await composed(c)` (hono-base.ts:390) calls the closure compose returned, which is compose's box again, given `c`. Compose writes `context.res = res` through the `res` setter: `compose -> Context.res`, which writes `store:context.ts#Context.#res`.
11. Errors: `#dispatch -> Hono.#handleError` (hono-base.ts:373, 382, 399), given `{c, err}`, which calls `toError` (compose.ts:4), writes `c.error`, and calls the `errorHandler` field, proposed as in 4: `hono-base.ts#errorHandler`, plus a gap for `app.onError(handler)`. Compose calls the same handler as `onError` (compose.ts:62). errorHandler calls `err.getResponse()` (hono-base.ts:37), a dynamic-dispatch gap (the error's class is not known), then `c.newResponse` or `c.text`.

### Checks

`fixtures/acceptance/hono-fetch/checks.txt` holds the edges in 1–11, forbids boxes from `jsx/`, `middleware/`, `helper/`, `client/`, `validator/` and `adapter/`, and allows only these gaps: dynamic-dispatch at hono-base.ts:353 (getPath), 354 (router), 369 (the route handler), 380 and 383 (notFound), 338 (errorHandler), compose.ts:62 (onError) and 70 (onNotFound); unresolved-call `handler` at compose.ts:54; and compose's unbalanced result of that handler (`gaps-only unbalanced <box>` is new for this).

### What the run found

Each new rule has a fixture; the numbers below are the hand trace's items.

- Rules 1.11 (classes and calls through fields, with your choice: the code's values plus a gap), 1.12 (calls the walk runs), 2.9 (store writes name their value) and 8.7 (errors) came from this trace. The call to `#dispatch` that was dropped without a gap now resolves.
- 3\. The HEAD re-dispatch is an exchange from `#dispatch` to itself, but nothing comes back through it, so slicing drops it.
- 5\. The router field has three classes: `SmartRouter` from `Hono` and the quick preset, `PatternRouter` from the tiny preset.
- 11\. `err.getResponse()` is a method of an error whose class is not known, so it is a call outside the workspace (Rule 1.6), not a gap.
- Each call site makes its own data, so the 404 and 500 responses appear once per site (`text()`, `createResponseInstance()`: hono returns them unbound, Rule 2.6).
- Reused walks (Rule 5.1, 2026-12-13): `#dispatch` and `compose` reach `Context.text` through the same last three calls, so a response that some paths left unbound (`createResponseInstance()`) is one datum with a path that binds it, and takes that name: `notFoundHandler -> Context.text : {'404 Not Found', 404} -> {res#10, res#6, text()}`. No line between two boxes was lost, and the trace is otherwise the same at both tiers.
- Getters now run in excalidraw too: `this.renderEnvironment` is an exchange with `App.renderEnvironment`, which reads `store:…#App.host`, and exportCanvas is given `renderEnvironment`. The trace grows to about 530 lines, with the link-icon cache the export's render fills.

## Acceptance: express res.json

The third corpus use case, and the first in plain JavaScript with CommonJS `require`. App code calls `res.json(obj)`; the headers and the body go to the HTTP client through Node's `ServerResponse`. Status, 2026-12-09: met at Tier 1, with about 90 lines. The checks run in tests/acceptance.rs when FLOWMAP\_EXPRESS points at a checkout.

Corpus: express 5.3.0 at commit `43fca52`. Paths are relative to `lib/`. No tsconfig, so Tier 1 only.

`entry.json`: `{ "entry": "response.js#res.json", "actor": "Host" }`

### Hand trace

1. `actor:Host -> response.js#res.json : {obj} -> ∅`. `res` is a module object made by `Object.create(http.ServerResponse.prototype)` (response.js:42), and `res.json = function json(obj)` (response.js:236) makes the box `res.json`, as an object literal's function property would (Rule 1.10). It returns `this`, the response object, which is not data, so the Host gets nothing back: what the call produces goes to the Client.
2. `this.app` (response.js:238) reads `store:response.js#res.app`; `app.get('json escape')` and the two settings after it are calls on the app object, outside the codebase here (Rule 1.6), so res.json creates `escape`, `replacer` and `spaces` from `app`.
3. `res.json -> response.js#stringify : {escape, obj, replacer, spaces} -> {json}` (response.js:242). `body` is the caller's name for it.
4. `res.json -> res.get` (response.js:245), then `res.json -> res.set : {"Content-Type", "application/json"} -> ∅ when !this.get('Content-Type')` (response.js:246). `res.set = res.header = function header` (response.js:671) is one function under two names; its box is `res.set`, the first name.
5. `res.set -> actor:Client : {field, value} -> ∅` (response.js:685): `this.setHeader` is Node's ServerResponse method, a sink whose actor is the Client; res.set delivers `value`, made from `val` by `mime.contentType` when the field is Content-Type.
6. `res.json -> res.send : {json} -> ∅` (response.js:249). In send, `typeof chunk` is not a constant, so each `case` is a branch: `res.send -> res.set` for Content-Type with `setCharset` (utils.js:225) when it is a string, `res.send -> res.type` for `'html'`, which calls `res.set`, and `res.send -> res.json` for an object, back to the box that called it (Rule 1.12: not entered again).
7. `res.send -> res.set` for Content-Length (response.js:183) and ETag (response.js:191); `etagFn(chunk, encoding)` (response.js:190) calls a setting's value: an unresolved-call gap. `res.send -> res.status : {304}` when `req.fresh` (response.js:196), which writes `store:response.js#res.statusCode`.
8. `res.send -> actor:Client : {chunk, encoding} -> ∅` (response.js:218): `this.end` delivers the body; `this.end()` for HEAD delivers nothing (response.js:215).

### Checks

The edges in 1–8; the lines `res.set -> actor:Client` and `res.send -> actor:Client` with what they deliver; forbidden boxes from `application.js`, `request.js` and `view.js`, and `res.sendFile`, `res.jsonp` and `res.redirect`; and the one gap at response.js:190.

### What the run found

- Rules 1.13 (JavaScript, CommonJS, module objects, prototypes) and 6.8 (a sink's own actor) came from this trace, with fixture exchanges/commonjs. Rule 1.12 now covers any box reached again while it runs, not only a function calling itself: `res.send -> res.json` is such a line.
- `this.statusCode = code` was not written to its store before: a write to a public field through `this` was dropped. It now is (Rule 3.2), so `res.status -> store:response.js#res.statusCode` appears.
- 4, 6. `res.contentType = res.type = function contentType` makes the box `res.contentType`, its first name; `this.type('html')` is an exchange with it.
- `res.set`'s value is `String(val)`, or `mime.contentType` of it for Content-Type: after the undecided `if`, both, so each header line to the Client carries two data (`value`, `value#2`).
- `len = chunk.length` is an inline access, so `len` is `chunk` (Rule 4.4) and the Content-Length header carries the body's data.
- The unbalanced `etag` in res.send is the result of the unresolved `etagFn` call, which the one gap explains.

## Acceptance: cal.com reserveSlot

The fourth corpus use case, and the first in a monorepo: the handler imports workspace packages by name (`@calcom/features/…`, `@calcom/lib/…`), and the source root is the whole repository, about 5,000 files. A booker reserves a time slot while filling in the booking form; Prisma calls are exchanges with a Database actor, and the cookie goes to the Client. Status, 2026-12-09: met at Tier 1, from the repository root, in about 0.7 s for about 5,000 files. The checks run in tests/acceptance.rs when FLOWMAP\_CALCOM points at a checkout.

Corpus: cal.com at commit `ae027bb`. Paths are relative to the repository root. Tier 1: Tier 2 needs cal.com's dependencies and its generated Prisma client, too large to install here. The fixture carries a `catalog.toml` naming `@calcom/prisma`'s `PrismaClient`, as a project would in `.flowmap/catalog.toml`.

`entry.json`: `{ "entry": "packages/trpc/server/routers/viewer/slots/reserveSlot.handler.ts#reserveSlotHandler", "actor": "Host" }`

The handler file is `reserveSlot.handler.ts` below, in `packages/trpc/server/routers/viewer/slots/`.

### Hand trace

1. `actor:Host -> reserveSlotHandler : {ctx, input} -> {uid}`. tRPC calls the handler with `{ ctx, input }` (line 24), typed `ReserveSlotOptions` in the same file: ctx holds `prisma`, `req` and `res`. It returns `{ uid }` (line 122).
2. `uid` is the request's cookie or `uuid()` (line 26), made from `req`; `releaseAt` is made by dayjs from `MINUTES_TO_BOOK` (line 29).
3. `reserveSlotHandler -> actor:Database : {select, where} -> {eventType}` (line 30): `prisma` is a `PrismaClient` from `@calcom/prisma`, so `prisma.eventType.findUnique(…)` is a Database exchange. Its object argument expands by key; `where` holds `eventTypeId` (Rule 2.5).
4. `reserveSlotHandler -> actor:Database : {select, where} -> {bookingWithAttendees} when eventType.seatsPerTimeSlot` (line 47).
5. `new PrismaSelectedSlotRepository(prisma)` (line 67): `@calcom/features/selectedSlots/repositories/PrismaSelectedSlotRepository` is a file in `packages/features`. Its constructor's parameter property `private prismaClient: PrismaClient` writes `store:…#PrismaSelectedSlotRepository.prismaClient`.
6. `reserveSlotHandler -> PrismaSelectedSlotRepository.findReservedByOthers : {eventTypeId, slot, uid} -> {reservedBySomeoneElse}` (line 68); it calls its private `findFirst` with `{where}`, which asks `actor:Database` through `this.prismaClient.selectedSlots.findFirst` (PrismaSelectedSlotRepository.ts:11), typed by the field.
7. `reserveSlotHandler -> actor:Database : {create, update, where} -> … when eventType && shouldReserveSlot && !reservedBySomeoneElse && !_isDryRun` (line 83), once per user of the event type, in `eventType.users.map(…)`.
8. `reserveSlotHandler -> actor:Client : {"Set-Cookie", …}` (line 114): `res` is a `NextApiResponse` from `next`, and `res?.setHeader` a sink to the Client, through optional chaining. The value is `serialize("uid", uid, …)` from the `cookie` package, made from `uid`.

### Checks

The edges and lines in 1–8, nothing from `apps/`, `packages/app-store/` or `packages/ui/`, and no gaps.

### What the run found

- Rules 1.14 (workspace packages), 1.15 (written types and typed catalog lookups), 2.10 (a returned object gives what it holds), 3.8 (initialization) and 8.8 (requests to actors are outputs) came from this trace, with fixture actors/database. The built-in catalog gains `@prisma/client` `PrismaClient.*.*` (Database) and `next` `NextApiResponse.setHeader` (a sink to the Client).
- 3–4. Without 8.8 the `findUnique` and `findFirst` queries were sliced away: their answers only decide branches.
- 5\. The constructor's write of `prismaClient` is initialization (Rule 3.8) and nothing reads that field as data, so it and the call to the constructor leave the slice. `findFirst` still reaches the Database through the field's type.
- 7\. The upsert's answer is unbound, `upsert()` (Rule 2.6); its `where` is `where#4`, numbered with the three other `where` objects the Database is given.
- Fixing writes through `this` (Rule 1.13) and 3.8 together change excalidraw: constructor writes that something reads, such as `Fonts.fontResolvers`, are now in the trace, about 570 lines.

## Acceptance: hedge build

A compiler’s command line: `hedge build <file>` reads Hedge source, compiles it to JavaScript and declarations, and writes both next to it. Status, 2026-12-15: met at Tier 1, in about 60 s and 8.6 GB, with about 67,000 lines. The checks run in tests/acceptance.rs when FLOWMAP\_HEDGE points at a checkout, and the test fails when the run takes over FLOWMAP\_HEDGE\_SECONDS (default 60).

Corpus: [hedge](https://github.com/hedge-lang/hedge) at commit `8ebde9f`, the repository root, nothing installed. The compiler is about 90,000 lines of TypeScript in `toolchain/`.

`entry.json`: `{ "entry": "toolchain/cli/src/command/build.ts#build", "actor": "User" }`

### Hand trace

1. The User gives `file` (and `options`) and gets back the exit code, `0` or `1`.
2. `build -> actor:FileSystem : {"utf8", file} -> {source}`: `readFile(file, "utf8")` (Rule 6.8).
3. `build -> driver.ts#compile`, which runs the stages in order: `assembleProgram` (which calls `tokenize` and `parse`), `analyze`, `checkBorrows`, `analyzeOwnership`, `optimize`, `toJsim`, `generate`.
4. When the code is there, `writeFile` gives the JavaScript and the declarations to the FileSystem, and `stdout.write` tells the Terminal; when there are diagnostics, `renderDiagnostics` renders them and `stderr.write` gives them to the Terminal.

### Checks

`fixtures/acceptance/hedge-build/checks.txt` holds the actors, the read, the stages in 3 and the writes in 4. It allows only the gaps of the functions the compiler hands in as parameters, which Tier 1 cannot name (`continuation` in `jsim.ts`, `parseDeclaration` in `item.ts`, `resolveTraitName` in `analyzer.ts`), and the unbalanced boxes they leave.

### What the run found

- The walk entered a function once per call path. The semantic analyzer (16,500 lines) ran out of memory: in 20 s it had entered `describeType` 128,000 times and made 3.2 million data. Rule 5.1 now reuses walks of calls made alike, through the same last three calls. `toJsim` went from 41 s to 0.3 s, the parser from 7.3 s to 1.3 s, and `hedge build` finishes.
- A reuse first gave only the result, updates and deliveries. The lines, names and deliveries the walk drew below the call stayed with the first caller’s data, so a second caller’s datum stopped at the reused call; a returned closure kept the first caller’s data; and a call given one datum twice was reused for one given two. With those given again (Rule 5.1), `hedge build` draws 7,630 exchanges, not 4,892, and every trace of the private monorepo equals the one from before summaries. Effects are kept once per line, in the order the walk made them, with box and local names numbered. Keeping in an outer walk what reuses inside it gave took the run from 26 s and 5 GB to 39 s and 7.5 GB.
- Reused walks then gave their result and the data they made the first call’s alone: a second caller’s datum was missing from what the result was made from, a returned object’s getter gave the first caller’s datum, and a call given such an object, or given data changed since the first call, reused a walk made for other data. With what a reuse is given added where it is drawn apart, and those walks walked again (Rule 5.1), `hedge build` draws 8,282 exchanges, not 7,630, in about 43 s and 8.2 GB; every trace of the private monorepo still equals the one from before summaries.
- The third review found what reuses still kept from the first call: the types parameters gave its data, the whole a destructured part belongs to, a queue named by a local, and inputs added by reuses inside a reused walk. With those given again, `hedge build` draws 9,346 exchanges, not 8,282, in about 58 s and 10.3 GB (pairing wholes adds about 1,080 exchanges, nested inputs about 590 and 5 s); every trace of the private monorepo still equals the one from before summaries.
- The fourth review found reuses that a walk from the call would not match: a walk replayed past a box it entered that now runs above the call, where a walk would stop (Rule 1.12), a part remade without its 2D context or class, and arguments made alike that dispatch apart. With those walked or kept, `hedge build` draws 9,353 exchanges in about 54 s and 9.2 GB (the recursion check saves about 10 s and 1.4 GB); two box-to-box edges under `checkSupertraitCompleteness` go, which a walk with no reuse does not draw either.
- The fifth review found state a reuse still took from the first call or missed: the key a stored queue client was read by, the queue each job went to when the walk set it twice, the types of stores the walk read, and the order of an argument’s data. With those given again or checked, `hedge build` draws 9,368 exchanges in about 54 s and 10.8 GB on a busy machine (the previous build measured 56 s and 10.3 GB next to it); every trace of the private monorepo still equals the one from before summaries.
- The sixth review found what a reuse still did not check or took as it was at replay: the queue a stored client held when a sink named it, the dispatch of parts the walk reached of its data, and how a part it remakes dispatched once its walk was done (not as it does after a later call typed it). With those, `hedge build` draws 9,532 exchanges in about 58 s and 11.8 GB, against 52 s and 10.4 GB for the previous build on the same machine, with every box-to-box edge kept; every trace of the private monorepo is unchanged.
- Summaries kept a copy of every effect a reuse inside them gave again: 30 million effects, 1.7 million of them different, most of the run’s 12.2 GB. The run now keeps each effect, line and input once (`summary::Table`), and journals and summaries hold their numbers: the same trace in about the same time, in 7.4 GB.
- Keeping the order of a call’s data in its key (`summary::aliases`) walks again calls whose data were made in another order: `hedge build` draws 11,248 exchanges, not 10,878, with the same 2,693 box-to-box edges, in about the same time and 8.6 GB, not 6.9 GB.
- One call of context was not enough: on the private monorepo, data the walk cannot tell apart by value (`record["buyer"]` and `record["seller"]`) were kept apart only by their call paths.
- Two costs that grew with the trace’s size: finding the line of each place counted lines from the top of its file each time, and Rule 9’s balance looked through every group a box was given for each datum. Each file’s lines are now found once, and each box’s held members once.
- Tier 1 asked for literal types it cannot know, scanning the text up to each literal first. It now asks nothing.
- Without `FileSystem` and `Terminal` (Rule 6.8), slicing (Rule 8.4) kept nothing but the exit code.
- Still wrong: the written JavaScript is `result, result#2, result#3`, not `javascript` and `typedef`, because Hedge’s `some()` and `ok()` wrap every value (an `Option` and a `Result` of its own) and the wrapped value is named inside them. Memory is about 3.5 GB, most of it the run’s 1.4 million data and 500,000 exchanges.

## Acceptance: flowmap analyze

The first Rust corpus: Flowmap’s own `flowmap` command, read by the Rust frontend. Status, 2026-12-29: met at Tier 1 (Rust has no Tier 2), in about 0.25 s. The checks run in tests/acceptance.rs when FLOWMAP\_SELF points at a checkout, and the test fails when the run takes over FLOWMAP\_SELF\_SECONDS (default 2; CI 10).

Corpus: Flowmap at commit `d3ab621`, the repository root, nothing built.

`entry.json`: `{ "entry": "crates/flowmap-cli/src/main.rs#main", "actor": "User" }`

### Hand trace

1. The User gives the arguments (`env::args`); `main` hands them to `run` and gets back an exit code.
2. `run` reads the files the arguments name from the FileSystem (`fs::read_to_string`), calls `flowmap_core::analyze`, `Model::trace_at` and `export::mermaid`, and prints what it found to the Terminal (`println!`, `print!`).
3. Errors go to the Terminal from `main` (`eprintln!`).

### Checks

`fixtures/acceptance/flowmap-analyze/checks.txt` holds the actors, the exchanges in 1 and 3, the read and the print in 2, and the edges from `run`. It allows only the gaps of calls Tier 1 cannot follow: each language is a `Box<dyn Language>` and the history’s filter a `&dyn Fn`, so `Languages`’ dispatch and `sources_at` are `dynamic-dispatch` gaps, and two boxes that pass on what those calls hand back are unbalanced (Rule 9.3).

### What the run found

- Found while building the frontend: a site handler’s setup credited only the entry box with what it was given, so a setup helper’s reply from an actor (a file read in `load()` that the handler captures) showed a false `unbalanced` gap. The setup’s inputs are now kept per box, in both frontends (fixture actors/setup-helper-reply).
- A closure parameter with no written type in a `fold` took no type from the fold’s first argument, so a method called on the accumulator was a false `dynamic-dispatch` gap, and a derived `Type::default()` had no type at all. A fold’s closure now takes its first argument as the accumulator, and a derived `Default` is made by the box (Rule 1.7). This use case’s trace is unchanged: the gap was elsewhere in Flowmap.

## Acceptance: Lobsters submit story

The first Ruby corpus: [Lobsters](https://github.com/lobsters/lobsters), a Rails app, read by the Ruby frontend. Status, 2026-12-31: met at Tier 1 (Ruby has no Tier 2), in about 35 ms. The checks run in tests/acceptance.rs when FLOWMAP\_LOBSTERS points at a checkout, and the test fails when the run takes over FLOWMAP\_LOBSTERS\_SECONDS (default 2; CI 10). Nothing is installed: no `ruby`, no Bundler.

Corpus: lobsters/lobsters at commit `063b69dc`, the repository root.

`entry.json`: `{ "entry": "app/controllers/stories_controller.rb#StoriesController#create", "actor": "Client" }`

### Hand trace

1. The Client posts the story (`params`); with `preview` set the action renders the preview instead.
2. Before the action, the `Authenticatable` concern’s filters find the user by the session’s token (`authenticate_user`, the Database) and keep it in `@user`; `require_logged_in_user` and `verify_user_can_submit_stories` redirect a visitor who may not post.
3. `create` makes a `Story` for the logged-in user and sets its attributes from `story_params`, which looks the posted tags up in the Database (`Tag.where`).
4. It asks whether a story with the same URL was posted recently (`already_posted_recently?`, `similar_stories`, `Story.find_similar_by_url`: the Database).
5. In a transaction it saves the story (the Database), which runs the model’s callbacks: its `after_commit` enqueues `SyncStoryTextJob` with the story. It redirects the Client to the story’s page (`Routes.title_path`), and enqueues two jobs with the story: `CreateStoryCardJob` and, after five minutes, `SendWebmentionJob` (`set(wait:).perform_later`).
6. A new user who may not post yet is redirected to mod mail; an invalid story renders the form again.

### Checks

`fixtures/acceptance/lobsters-submit-story/checks.txt` holds the actors, the Client’s exchange (only what the action and its filters render or redirect to), the user found by the concern’s filter, the story made from the user, the tag lookup, the similar-story query, the save, the jobs and the callback’s job. It forbids other actions (`#show`), views and specs, and allows only `dynamic-dispatch` gaps: calls on what a model’s columns, associations, cookies and session hand back, of names the code defines (`similar_stories.first`, `title.parameterize…`), whose classes Tier 1 does not know. A second test, `lobsters_every_suggestion`, analyzes every use case `suggest` finds (189: routes and jobs) and checks that the system view joins the story’s three jobs to the use cases that run them.

### What the run found

- The Client got back what the action returned (`Story.transaction`’s result, `@title = "…"`). Rails sends what an action renders or redirects to and ignores its return, so an entry on an instance method of a class that comes from `ActionController::Base` or `ActionController::API` gets back only what it delivers and what it changed of what it was given.
- `SendWebmentionJob.set(wait: 5.minutes).perform_later(@story)` reached no queue: `set` handed back nothing the walk knew was the job’s class. A fluent catalog entry on a class’s own method (ActiveJob’s `Base.set`, Sidekiq’s `Job.set`) now hands back the class itself, so the call on it is the class’s own.
- Callbacks did not run: `@user` was read but never written (a `before_action` in the `Authenticatable` concern sets it), and the job a model enqueues from a callback (`after_commit :enqueue_sync_story_text`, `SyncStoryTextJob`) was not reached. An action now runs its class’s filters around it, in its own frame (`before_action`, `around_action` as a before, `after_action`, from the class and its ancestors, with `only:`, `except:`, `skip_` and `prepend_`), and saving, creating, updating, destroying or validating a model’s object runs its callbacks in Rails’ order, `on:` deciding which. Each callback is an exchange at its name in the declaration and gets back nothing it returns. The filters added the redirects to the login and front pages to what the Client gets back. A callback the walk does not run (a model’s block or lambda, a block filter declared in another file) is an `unresolved-call` gap: here, `Moderation`’s `after_create -> { … }`, which `log_moderation` reaches. Not yet: `if:` and `unless:` (the callback always runs), a filter that halts the action, callback objects.
- An action that does not call `render` renders its template with its instance variables, and views are not read, so such an action delivered nothing. An action whose body sends nothing to the Client (no `render`, `redirect_to`, `head`, `send_data` or `send_file`, there or in what it calls) now renders its view: just before the after filters, it reads every instance variable of its controller written so far, by it, its filters or what they called, and delivers each to the Client. A field counts whether the template shows it or not, and a before filter’s redirect (the login check) does not stand in for the action’s own render. `lobsters_every_suggestion` checks `HatsController#index`, which gets its hat groups, its title and the filters’ fields. Not yet: `respond_to`’s formats are not followed.
- Filters did not halt: a `before_action` that redirects ran the action after it anyway, and `if:` and `unless:` were ignored, so the callback always ran. The walk now knows whether every path through a body sends a response (a `render`, `redirect_to`, `head`, `send_data` or `send_file`, a helper that always sends, or `raise`). A before filter that always sends halts the chain, so the later filters, the action and its after filters do not run. A callback’s `if:` and `unless:` methods run before it, and it may then not run, so it halts nothing; a lambda there is an `unresolved-call` gap. A `skip_before_action` with `if:` or `unless:` keeps the filter, after the skip’s conditions, as one that may not run. A send the walk does not place on a path (inside a block, a loop, a `case … in`, a lambda) may not happen, so it halts nothing. An action that may send nothing, on any path, renders its view. Lobsters’ login checks redirect only without a user, so they halt nothing. `StoriesController#create` now also gets its instance variables: its redirect is inside `Story.transaction do`, whose other path raises `ActiveRecord::Rollback`, which the transaction swallows, so Rails renders the view. A block an outside method always runs once (`transaction`, `with_lock`, `synchronize`, `tap`, `then`, `yield_self`) now sends on its path, so an action whose only send is a redirect in `Model.transaction do` renders no view; a `raise ActiveRecord::Rollback` in it (or in a method it calls) is a path that sends nothing, so `StoriesController#create` still renders its view. `with_lock` runs its block in a transaction too; a `rescue` that catches the rollback (a bare one, a modifier one, `StandardError`, `ActiveRecord::Rollback`) keeps it inside the block unless it raises it again (a bare `raise`, or `raise e` for `=> e`), an `ensure` that sends, with no exit of its own before, sends on every path out of its `begin` (a rollback's, a `return`'s, a `next`'s) while its own exits count only where nothing was sent before it; a `next` or `break` before a send leaves the block having sent nothing, and a rollback no transaction swallows ends the action, as any `raise` does. Not yet: a rollback raised in a method the block calls does not end the block, so a send after that call counts; and a `raise` counts as a send, so a `next` or `return` in an `ensure` that swallows a raised exception (`begin; raise "x"; ensure; next; end`) is not an exit that sent nothing.
- Each box that read `params` asked the Client for them (`story_params -> actor:Client : ∅ -> {params()}`), and the Client gave the action nothing. A request’s `params` are now one datum the Client gives the action: `params` in the action, its filters and its helpers reads it, and each box that reads it is handed it by the box that calls it (`update_story_attributes -> story_params : {params} -> {ps}`), so no box asks the Client. The Client gives it only when something reads it. A key read inline is that key's part, named by the key: `params[:id]` is `id?` and `params.fetch(:item)` is `item`, so `Post.find(params[:id])` asks the Database with `{id?}`. Only code running on a controller reads it: a mailer an action reaches has `params` of its own. Outside an action (a controller's own `def self.x`), `params` is still asked of the Client.
- Every model's call went to one `Database`, so the system view could not show which use cases share a table. An Active Record call now names the class it is made on (its own, `Story.where`; one of its objects, `story.save`; or a call with no receiver in the model's own methods) as the exchange's model, and the system view draws `Database.Story`, `Database.Tag` and the rest, one box per model. `post-stories` writes `Database.Story` and looks up `Database.Tag`; `sync-story-text-job` writes `Database.StoryText`. No Lobsters use case reaches a bare `Database`.
- A key of a key of `params` was the outer key's part: `params[:post][:title]` was `post?`, and `story_params`, written with strong parameters (`params.require(:story).permit(:title, …, tags: [])`), made one `permit()` from all of `params`. A key of a part of `params` is now that part's (`params[:post][:title]`, `params.dig(:post, :title)`), `require(:story)` and `expect(story: […])` are part `story`, and `permit` makes a copy, as Rails does: its keys are still the request's parts, and a change to it (`ps[:tags] = Tag.where(…)`) changes no request. The tags `story_params` looks up are now the ones the Client posted (`{active, tag, tags?}`), and `ps` is no longer created from all of `params`.
- What the Client posted never reached the story: `update_story_attributes` runs `@story.attributes = story_params`, an outside writer on a model, which was a call asking the Database for `attributes=()`, so the story `create` saves carried nothing posted. A model's attribute writers (`title=`, `attributes=`, `assign_attributes`, `write_attribute`, `story[:k] = v`) now change its object in place, on an object of the model or on `self` in its methods, unless the code defines the writer (Lobsters' `Story#title=` still runs as its own method). `update_story_attributes` now writes `@story` from `{except(), ps}`, the story `create` saves is that object, and `Story#assign_initial_attributes` writes `@story` through its `self.x =` calls. No Database exchange is named `attributes=()` any more.
- Two of Lobsters' routes were never offered. `match "/login/set_new_password" => "login#set_new_password", :via => [:get, :post]` was not read, and `post "/stories/fetch_url_attributes", format: "json"` names no target, which Rails takes from the path (`using_match_shorthand?`: a path of words with a `/` is `controller#action`, a dash an underscore). Suggest now reads `match` once for each method its `via:` names (`:all` is `ANY`, and with no `via:` Rails draws no route) and a path of that shape as its action. Suggest finds 189 use cases, 2 more, and each analyzes; every route in `config/routes.rb` to an action the code defines is now offered, or shares its action with one that is.
- A relation was not an object: `Order.where(open: true).each { |o| o.pay }` handed its block nothing of the model's, so `o.pay` was a `dynamic-dispatch` gap, and a query chained on a relation (`.order(:id).first`) was an unknown call. A model's query that hands back a relation (`where`, `all`, the catalog's fluent `order`, `limit`, `includes`, `joins` and the rest, a scope the code defines) is now the model's relation: a call on it is the model's own (a scope, or a query asked of the Database with the relation, named for the model), and `each`, `map`, `select`, `find` and their kin yield its block one of the model's objects (a method named as the block, `each(&:save)`, is called on one as `o.save` is: the model's method, the catalog's query, the model's callbacks), then hand back the relation (`each`), the object found (`find`), or a new Array (`select`, `map`), Ruby's own, made from the records kept and what the block decided with, which is not a relation, so its `first` asks no one, a change to it changes no field, and a method the code adds to `Array` runs on it. A field only ever written such Arrays holds one: read, it is Ruby's own Array again, so its methods and mutators are Ruby's (or the code's additions to `Array`), also through a local holding it, until something else is written to it. `Order.select { … }` on the class asks for every record, then hands back such an Array. `tap` and `dup` keep the relation. Only an Active Record model's query hands back a relation, and a fluent query that starts one (`Order.order(params[:sort])`) asks the Database for its records, as `Order.all` does. A field keeps the relation it holds while nothing else is written to it, and a scope that may hand back `nil` still hands back its relation. Across the 189 suggested use cases the exchanges grow from 8,913 to 9,928 as the model methods these loops call now run. Not yet: `scope :x, -> { }`, the class of an Array's elements (`select { … }.each { |o| o.pay }` is a `dynamic-dispatch` gap), a field's relation known from every write rather than the writes walked before a read, and a relation's value answers (`count`, `pluck`), which are still of the model's class.
- An association was a method of no one: `story.comments.each { |c| c.flag }` and `story.user.notify` were `dynamic-dispatch` gaps, since `has_many` and `belongs_to` make their methods when Rails runs. An association declared in a model's body (`has_many`, `has_and_belongs_to_many`, `belongs_to`, `has_one`) now names its model, by `class_name:` or by Active Support's default inflections from its name (`comments` is `Comment`, `categories` `Category`, `people` `Person`, `author_profile` `AuthorProfile`), looked up from the class that declares it (a concern's from the model that includes or prepends it), and reading it on one of an Active Record model's objects, inside the model too (`comments.each`) or as a symbol block (`map(&:user)`), asks the Database for that model's records, as `Comment.all` does, given the record it is read on: `has_many` hands back a relation of the model, `belongs_to` and `has_one` one of its objects. It comes before a superclass's methods, as Rails places it, after the modules its class prepends and includes, so a `def` or `attr_*` of the same name in the class or one of those answers instead, and its `super` reads the association; a polymorphic `belongs_to`, or a `class_name:` the code does not define, names no model, and the association still answers, with what it makes from the record, of no known class. Across the 189 suggested use cases the exchanges grow from 9,931 to 11,098, as the methods of the associated models now run; the story's submission reaches the Comment, Topic and Link models (`topic&.bust_comment_redirect_cache`). Not yet: an app's own inflections (`config/initializers/inflections.rb` is not read), an association a concern declares again (Rails keeps the last declaration), `through:` and `source:` naming another model than the association's name, writing an association (`story.user = u`), and the Database telling which records belong to the one it is given (the join is not modelled).

## Trial: a private monorepo, a queue stage

The first run on a codebase Flowmap was not built against: a private pnpm monorepo, its names left out here. The use case is a queue stage’s `handle`, a job that asks OpenAI for four results about a record and saves them to the database. Tier 1, with a project catalog naming the workspace’s Prisma client `PrismaClient.*.*` and `PrismaClient.$executeRaw` (Database) and `openai` `OpenAI.*.*` (OpenAI). 3,240 files, about 0.5 s.

### What the first run showed

Only `Queue -> handle : {job} -> {…}`. Every path below the stage was missing, for five reasons:

1. The four compute classes are `export default class`, which was not indexed as an export.
2. The workspace packages export `./dist/index.js`; with no build, nothing resolved.
3. The clients are injected: `#llmClient: LlmClient` is given a constructor parameter, so only its written type says which class it is.
4. `const [score, topics, summary, places] = await Promise.all([…])` bound nothing.
5. The OpenAI call runs inside `this.#limit(() => …)`, and the merge is `` client.$executeRaw`…`  ``, a tagged template.

### What the trace shows now

- `Queue -> handle : {job} -> {…}`, with each of the four results.
- `handle` gives the record to each of the four compute classes, and gets back one result each.
- Each compute makes a command and gives it to `LlmClient.send`, which calls that command’s `send` with the providers; all five commands reach `OpenAIProvider.request`, then `#send`, `#createResponse` and `actor:OpenAI` (`OpenAI.responses.create`).
- One compute also asks the Database through `Repository.send` and a list command (`findMany`).
- `handle -> Repository.send` with an exists command (`findUnique`) and a merge command, whose `invoke` gives `{id, stringify()}` to the Database through `$executeRaw`.
- Seven gaps, all real: three calls to an injected `random`, and four calls through fields holding functions from outside (`#limit`, `#onRetry`, `#onComplete`, `#isRetryable`).

### Still wrong

- Two of the results show as `response#4` and `response#6` in the Queue’s line: each is named where it was made, in the compute class (Rule 2), not by the name the stage gives it. The `name` line holds both. Rule 2.11 now lets you name them in the app, on every line from the command that makes them to the Queue.
- `OpenAIProvider.request` appears once per command, numbered (`openaiPayload#2`, …), because each call site walks it again. Correct, but five near-identical copies.
- The merge’s payload reads `stringify()`, made from `patch`; the line does not say that patch is the four results, though lineage does.

### What the run found

Rules 1.16 (injected objects), 1.17 (functions handed to unseen callees), 1.18 (array destructuring and `Promise.all`), 6.9 (tagged templates are calls) and the manifest entries in 1.14 came from this trace, with fixture exchanges/injected-clients, plus `export default` as an export. The built-in catalog gains `@prisma/client` raw queries. Excalidraw changes: `this.host.renderEnvironment` now runs AppHost’s getter, and the font cache is reached through `this.fonts`, with two more real gaps.

## Trial: a private monorepo, an API route

The second flow from the same monorepo, and the first HTTP route: a `POST` route in a Fastify app, which a reviewer’s request reaches. The entry is the function that registers the routes, with `"actor": "Client"` and a `site` naming the handler’s line, Tier 1. The project catalog adds the workspace’s queue client `QueueClient.add` (a sink to the Queue, payload 1) and `PrismaClient.$transaction` (a callback). About 130 lines.

### What the first run showed

Nothing: the handler is an arrow in an object passed to `f.route`, and an entry could only be a named function or a DOM event handler.

### What the trace shows now

- `Client -> handler : {reply, request} -> …`, then a controller’s `control`, a class of steps (whether delivery is on, a precheck, a check that the record can be sent, recording the decision, enqueueing delivery) and the repository commands.
- The Database answers a feature flag, the record lookups, and a raw `sql()` query; the review is written in a transaction (a `create`, another `create` and a `createMany`).
- `enqueueDelivery -> actor:Queue : {"deliver", …}`: the delivery job.
- One gap, real: a function the route passes in.

### Still wrong

- The Client gets `{code()}`: the handler returns `reply.code(201).send(result)`, and at Tier 1 nothing says `reply` is a Fastify reply, so the chain is an outside call made from `result` and `reply`. Tier 2, or a type on the handler’s parameter, would make `send` a sink to the Client. Fixed by Rule 6.12: the Client now gets {result}.
- The job’s `{ reviewId }` shows as the name the transaction gives the new review’s id; renaming it in the app fixes it (Rule 2.11).

### What the run found

Rules 6.10 (handlers handed to something outside) and 6.11 (`[[callback]]` entries), with fixtures actors/route-handler and actors/transaction. A tagged template that no actor answers is named like an unbound call, `Prisma.sql`…\`\` as `sql()` (Rule 2.6).

## Trial: a private monorepo, CRM delivery

The third flow: the queue stage the API route enqueues, which sends an approved record to a CRM as a contact and a deal. Tier 1. The project catalog names the workspace CRM package’s `Providers.crm.*` (the CRM). About 435 lines.

### What the first run showed

Only the Queue’s line. The stage takes its clients from `this.#config`, a field typed by an interface, so `crmClient`, `llmClient` and `repository` had no type and every call through them was outside the workspace. The CRM’s seam, `providers.crm`, is an object of wrapper functions built at run time, imported by commands as `../providers.js`, a path no catalog entry could name.

### What the trace shows now

- `Queue -> handle : {job} -> {dealId, reason, status}`.
- The Database answers the review, the contact link and a feature flag, and the review is updated as delivery goes.
- OpenAI writes the email copy, through the same provider as the first trial.
- The CRM answers `findContactByEmail`, `createContact`, `updateContact`, `listContactDeals` and `createDeal`.
- The Queue receives a stop job when the contact has replied.
- The gaps are the provider’s, as in the first trial.

### Still wrong

- `creates {status}` names no inputs: the statuses are literals, which are constants, not data.

### What the run found

Rules 1.20 (typed fields, workspace types by package) and 2.13 (output fields), with fixture actors/crm-delivery.

## Rust frontend

`flowmap-lang-rust` reads Rust crates at Tier 1 only and writes the same trace, so the Rules hold as written; the table says how each reads in Rust. It parses with syn and runs nothing in the analyzed repo: no cargo, build scripts, proc macros or rustc, and macros are never expanded.

| Rule | In Rust |
| --- | --- |
| 1. Exchanges | A call resolves by its path, through `use` and the module tree (`mod x;` is `x.rs` or `x/mod.rs`, `#[path]` read). A method resolves by its receiver’s written type: a parameter, `let x: T`, a field’s type, a constructor’s `-> Self`. A tuple struct’s constructor and a unit struct are made by the box (1.7). A closure called where it is written runs there (1.12); one handed to a call outside the workspace runs with an element of the receiver (1.17). A call into another crate that no catalog entry covers makes its result from what it is given (1.6) and is listed for teaching. |
| 2. Identity | A `let` names a datum that has no name yet (2.2). A struct literal handed straight to a call is what it holds, each value named by its field (2.5). `match` and `if let` arms start from what the names held before them (2.14). Methods that hand back their receiver (`clone`, `as_ref`, `into`, `unwrap`, `lock`) and wrappers (`Some`, `Ok`, `Box::new`) keep the datum (2.1). `?` hands on the success; its error path (2.9) is not drawn yet. |
| 3. Stores | A `static`, `static mut`, `thread_local!`, `OnceLock` or `LazyLock` is a store, one datum per use case named by the static (3.2). A field read from one is a part named by the field (3.3). A guard taken from its lock, an atomic’s `store` or `fetch_add`, and a `thread_local!` written through `with` write it (3.4). |
| 4. Projections | Destructuring makes parts. A field read is a part of its base, typed by the field. A loop’s element is a part of its collection (4.4). |
| 5. Mutation | A value handed by `&mut`, a `&mut self` method, `*x = v`, and the standard library’s methods that change their receiver (`push`, `insert`, `extend`) update it from what they are given (5.2). Each caller that passed it in gets the update back (5.4); data made and changed below a call is part of what the call made (5.6). Walks are not summarized (5.1): calls deeper than the limit end in a `depth-limit` gap. |
| 6. Actors | The built-in catalog is `crates/flowmap-lang-rust/src/catalog.toml`, keyed by crate, then the path dotted (`fs.File.write_all`) or the macro’s name with `!` (`println!`). std and tokio `fs` → FileSystem; the print macros and stdout or stderr writes → Terminal; `env::args` and stdin → User; `env::var` → Host; reqwest → Server; rusqlite → Database; `sync::mpsc` → Queue. A macro whose body reads as expressions makes its result from them and from the names its format string captures; the catalog decides the rest. |
| 6.13, 6.17. Finding use cases | `fn main` (User); axum `.route("/x", get(h))` and actix `#[get("/x")]` (Client, the named handler its own entry); `tokio::spawn` (Host). A closure or async block is found by its line site, and runs after its setup (6.10). Check uses the same lookups. |
| 9.3. Dynamic dispatch | A call through a trait object, `impl Trait` or a type parameter is a `dynamic-dispatch` gap, and what it hands back is made by no box. |

A Rust fixture is a crate: `Cargo.toml` and `entry.json` side by side, code in `src/`, under `fixtures/rust/<rule>/<name>/`. The five so far mirror `exchanges/basic`, `identity/rename`, `annotations/projections` and `mutation/through-callee`, plus `actors/axum-route`. `crates/flowmap-lang-rust/tests/compile.rs` compiles each with rustc (edition 2024, metadata only) against the stubs in `fixtures/_stubs/rust/`. These are Flowmap’s own files; no analyzed code is compiled.

## Open questions

Each is decided by running the analyzer on excalidraw and reading the result, then recorded here as a rule change with its fixture.

1. **Conditional exchanges.** Resolved 2026-12-08 by Rule 8.6: an exchange in an undecided branch ends with `when <source text>`. `encodePngMetadata` is asked `when appState.exportEmbedScene`.
2. **Nested literals.** Resolved 2026-12-08 by Rule 2.5: a nested object literal is one datum named by its key, with part lines. `exportScene` is given `{config#2, data, type}`.
3. **`this.props` in class components.** Resolved 2026-12-08 by Rule 7.6: data the Host gave at render, not a store. The acceptance trace has `actor:Host -> App.getName : {name#2} -> ∅`.
4. **Same-name data in one box.** Resolved 2026-12-08 by Rule 2.7: they are numbered (`blob`, `blob#2`), and a numbered datum's name line says where it was made.
5. **Position units.** Resolved 2026-12-07: the TypeScript API counts UTF-16 code units, so the analyzer converts oxc's UTF-8 byte offsets. The tier2/typed-callback-prop fixture puts non-ASCII text before its call site to keep it that way.
6. **Tier 1 baseline.** Measured 2026-12-08 with oxc. Started at `App.onExportImage` (Host), Tier 1 and Tier 2 traces are the same: 108 exchanges between 73 pairs of boxes, the same one gap. Their lines differ only in how two `type` data are numbered. On Export as PNG, Tier 2 adds two things: it resolves the `onExportImage` callback prop from inside the dialog (without it, Tier 1 stops at that call), and it reads `EXPORT_IMAGE_TYPES.png` as `"png"`, which prunes the SVG and clipboard branches.
7. **Dynamic imports.** Resolved 2026-12-08 by Rule 1.9: a literal `import()` specifier is followed at Tier 1.
8. **Catalog format.** Resolved 2026-12-08 by Rule 6.6: TOML, `[[sink]]` and `[[mutator]]` tables, in `.flowmap/catalog.toml`. Sources and Server exchanges followed the same day as \[\[exchange\]\] entries (Rule 6.7).
9. **Ancestor updates.** Resolved 2026-12-08 by Rule 5.6: `updates {frameRendering} from ∅` no longer shows on `exportScene`, `exportToCanvas`, `exportCanvas`, `onExportImage` or `ImageExportModal`, only on `configExportDimension`, which changes it. The acceptance checks say so.
