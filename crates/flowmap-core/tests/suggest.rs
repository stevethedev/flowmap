//! Use cases found by reading the code (spec: Rule 6.13).

use flowmap_core::catalog::Catalog;
use flowmap_core::suggest::{suggest, suggest_with};
use flowmap_core::{Level, Options, Tier, analyze_model};
use std::path::PathBuf;

#[test]
fn routes_stages_and_stage_events_are_found_and_tests_are_not() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/project/src");
    let found = suggest(&dir).unwrap();
    let rows: Vec<String> = found
        .iter()
        .map(|s| format!("{} | {} | {} | {} | {}", s.id, s.title, s.entry.entry, s.entry.actor, s.entry.site.as_deref().unwrap_or("-")))
        .collect();
    assert_eq!(
        rows,
        [
            "decision-route | POST DECISION_ROUTE | routes/decisions.ts#decisionRoutes | Client | routes/decisions.ts:DECISION_ROUTE",
            "decisions-id | GET /decisions/:id | routes/decisions.ts#decisionRoutes | Client | routes/decisions.ts:/decisions/:id",
            "delivery-stage | DeliveryStage | stages/delivery.ts#DeliveryStage.handle | Queue | -",
            "delivery-completed | delivery completed | worker/main.ts#main | Queue | worker/main.ts:delivery:completed",
            "delivery-failed | delivery failed | worker/main.ts#main | Queue | worker/main.ts:delivery:failed",
        ],
        "{rows:#?}"
    );
    // Each names the workspace package it is in, for grouping; none outside one.
    let packages: Vec<Option<&str>> = found.iter().map(|s| s.package.as_deref()).collect();
    assert_eq!(packages, [Some("@shop/routes"), Some("@shop/routes"), None, None, None]);
    // A suggestion is a use-cases.toml table the app can append as it is.
    let toml = found[0].to_toml("src").unwrap();
    assert!(toml.starts_with("[\"decision-route\"]\n"), "{toml}");
    assert!(toml.contains("site = \"routes/decisions.ts:DECISION_ROUTE\"\n"), "{toml}");
}

#[test]
#[expect(clippy::too_many_lines, reason = "one row and one run per suggestion the fixture offers, read together")]
fn entry_point_detectors_in_the_catalog_find_registrations_files_and_dom_events() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let src = dir.join("src");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let found = suggest_with(&src, &catalog).unwrap();
    let rows: Vec<String> = found
        .iter()
        .map(|s| {
            let e = &s.entry;
            let (event, site) = (e.event.as_deref().unwrap_or("-"), e.site.as_deref().unwrap_or("-"));
            format!("{} | {} | {} | {} | {event} | {site}", s.id, s.title, e.entry, e.actor)
        })
        .collect();
    assert_eq!(
        rows,
        [
            // Two inline procedures on one line: the second would run the first (one line site).
            "query-a | query a | api/pair.ts#makePair | Client | - | api/pair.ts:3",
            "mutation-create-user | mutation createUser | api/router.ts#makeRouter | Client | - | api/router.ts:5",
            "query-users | query users | api/router.ts#makeRouter | Client | - | api/router.ts:6",
            // One function exported under two method names is one use case, titled by both; its
            // type-only exports (`export type { handle as PUT }`) are not routes.
            "get-post-teams | GET, POST /teams | app/teams/route.ts#handle | Client | - | -",
            // A private `PUT` is not a route; `export { remove as DELETE }` is.
            "get-users-id | GET /users/[id] | app/users/[id]/route.ts#GET | Client | - | -",
            "post-users-id | POST /users/[id] | app/users/[id]/route.ts#POST | Client | - | -",
            "delete-users-id | DELETE /users/[id] | app/users/[id]/route.ts#remove | Client | - | -",
            // A local bound to a function the file makes, and React's `useCallback` of one in the attribute.
            "aliased-on-save-click | Aliased onSave Click | components/Aliased.tsx#Aliased | User | Click | components/Aliased.tsx:onSave",
            "aliased-b-click | Aliased b Click | components/Aliased.tsx#Aliased | User | Click | components/Aliased.tsx:14",
            "aliased-cast-on-save-click | AliasedCast onSave Click | components/Aliased.tsx#AliasedCast | User | Click | components/Aliased.tsx:onSave",
            // An inline DOM handler: what it registers runs on the click only, so is not offered.
            "deferred-button-click | Deferred button Click | components/Deferred.tsx#Deferred | User | Click | components/Deferred.tsx:9",
            // Nor a route one registers (`GET /later-click`).
            "deferred-route-button-click | DeferredRoute button Click | components/Deferred.tsx#DeferredRoute | User | Click | components/Deferred.tsx:22",
            // Nor one a function it makes under a name and hands the element registers (`GET /later-named`).
            "deferred-named-later-click | DeferredNamed later Click | components/Deferred.tsx#DeferredNamed | User | Click | components/Deferred.tsx:later",
            "deferred-wrapped-button-click | DeferredWrapped button Click | components/Deferred.tsx#DeferredWrapped | User | Click | components/Deferred.tsx:36",
            "deferred-held-save-click | DeferredHeld save Click | components/Deferred.tsx#DeferredHeld | User | Click | components/Deferred.tsx:save",
            // A React hook's callback runs when React calls it: what it registers is not offered, but
            // `useMemo`'s runs while rendering (not `effect`, `GET /effect` or `layout`).
            "schedule-memo | schedule memo | components/Effect.tsx#Effect | Scheduler | - | components/Effect.tsx:memo",
            // A catalog prop not `on` and a capital, a named handler in parentheses; never one read from a prop (Row.tsx, RowAlias),
            // nor a value that is no function the code makes (RowOther).
            "form-form-action | Form form action | components/Form.tsx#Form | User | action | components/Form.tsx:8",
            "form-save-click | Form save Click | components/Form.tsx#Form | User | Click | components/Form.tsx:save",
            // Not found: an element's inline handler on a line where a component is handed one for the
            // same prop first (components/Covered.tsx), which the line site would run.
            // A named and an inline handler on one line: each its own use case.
            "mixed-save-click | Mixed save Click | components/Mixed.tsx#Mixed | User | Click | components/Mixed.tsx:save",
            "mixed-b-click | Mixed b Click | components/Mixed.tsx#Mixed | User | Click | components/Mixed.tsx:7",
            "pair-a-click | Pair a Click | components/Pair.tsx#Pair | User | Click | components/Pair.tsx:3",
            "opener-open-click | Opener open Click | components/Pair.tsx#Opener | User | Click | components/Pair.tsx:open",
            "review-confirm-double-click | Review confirm DoubleClick | components/Review.tsx#Review | Operator | DoubleClick | components/Review.tsx:confirm",
            "row-remove-click | Row remove Click | components/Row.tsx#Row | User | Click | components/Row.tsx:remove",
            // A function an object the component makes holds (`handlers.save`). Not a class's method or prop (RowClass),
            // a member of an import or a top-level object (RowImported), nor a held name a block or an assignment binds to
            // data (RowShadowed, RowAssigned), nor a class's method by its bare name (RowMethod) or a local assigned
            // the caller's function (RowReassigned).
            "row-held-save-click | RowHeld save Click | components/Row.tsx#RowHeld | User | Click | components/Row.tsx:save",
            "row-paren-save-click | RowParen save Click | components/Row.tsx#RowParen | User | Click | components/Row.tsx:save",
            // One an expression-bodied arrow that is never called would assign data to (RowResetLater, RowHeldReset).
            "row-reset-later-save-click | RowResetLater save Click | components/Row.tsx#RowResetLater | User | Click | components/Row.tsx:save",
            "row-held-reset-save-click | RowHeldReset save Click | components/Row.tsx#RowHeldReset | User | Click | components/Row.tsx:save",
            // A block's function under a parameter's name, not a nested function's parameter inside the block (RowBlockShadowsParam).
            "row-block-shadows-param-save-click | RowBlockShadowsParam save Click | components/Row.tsx#RowBlockShadowsParam | User | Click | components/Row.tsx:save",
            // A local a plain `=` assigns a function after it is declared (RowLetAssigned).
            "row-let-assigned-save-click | RowLetAssigned save Click | components/Row.tsx#RowLetAssigned | User | Click | components/Row.tsx:save",
            // And a block's `let` a plain `=` directly in that block assigns one (RowBlockLetAssigned).
            "row-block-let-assigned-save-click | RowBlockLetAssigned save Click | components/Row.tsx#RowBlockLetAssigned | User | Click | components/Row.tsx:save",
            // A class it only declares does not run a field that assigns the handler, or its holder (RowClassField, RowHeldClassField).
            "row-class-field-save-click | RowClassField save Click | components/Row.tsx#RowClassField | User | Click | components/Row.tsx:save",
            "row-held-class-field-save-click | RowHeldClassField save Click | components/Row.tsx#RowHeldClassField | User | Click | components/Row.tsx:save",
            // One behind a type-only wrapper (RowWrapped).
            "row-wrapped-save-click | RowWrapped save Click | components/Row.tsx#RowWrapped | User | Click | components/Row.tsx:save",
            // A holder behind a type-only wrapper (RowHeldWrapped).
            "row-held-wrapped-save-click | RowHeldWrapped save Click | components/Row.tsx#RowHeldWrapped | User | Click | components/Row.tsx:save",
            "row-named-wrapped-save-click | RowNamedWrapped save Click | components/Row.tsx#RowNamedWrapped | User | Click | components/Row.tsx:211",
            "row-kept-hook-save-click | RowKeptHook save Click | components/Row.tsx#RowKeptHook | User | Click | components/Row.tsx:save",
            "row-default-reset-save-click | RowDefaultReset save Click | components/Row.tsx#RowDefaultReset | User | Click | components/Row.tsx:save",
            "row-held-default-reset-save-click | RowHeldDefaultReset save Click | components/Row.tsx#RowHeldDefaultReset | User | Click | components/Row.tsx:save",
            "row-named-hook-stable-click | RowNamedHook stable Click | components/Row.tsx#RowNamedHook | User | Click | components/Row.tsx:stable",
            "saver-save-all-click | Saver saveAll Click | components/Saver.tsx#Saver | User | Click | components/Saver.tsx:saveAll",
            "saver-save-one-click | Saver saveOne Click | components/Saver.tsx#Saver | User | Click | components/Saver.tsx:saveOne",
            "toolbar-export-drawing-click | Toolbar exportDrawing Click | components/Toolbar.tsx#Toolbar | User | Click | components/Toolbar.tsx:exportDrawing",
            "toolbar-input-change | Toolbar input Change | components/Toolbar.tsx#Toolbar | User | Change | components/Toolbar.tsx:8",
            "save-button-save-click | SaveButton save Click | components/Toolbar.tsx#SaveButton | User | Click | components/Toolbar.tsx:save",
            "save-button-save-change | SaveButton save Change | components/Toolbar.tsx#SaveButton | User | Change | components/Toolbar.tsx:save",
            "save-button-save-blur | SaveButton save Blur | components/Toolbar.tsx#SaveButton | User | Blur | components/Toolbar.tsx:save",
            // Two elements handing one named handler for one event: one use case.
            "twice-save-click | Twice save Click | components/Twice.tsx#Twice | User | Click | components/Twice.tsx:save",
            "register-after-digest | registerAfter digest | jobs/after.ts#startAfter | Queue | - | jobs/after.ts:digest",
            "register-after-inline-digest | registerAfter inline-digest | jobs/after.ts#startInline | Queue | - | jobs/after.ts:inline-digest",
            "register-after-digest-job | registerAfter digest job | jobs/after.ts#startSpaced | Queue | - | jobs/after.ts:25",
            "register-after-wrapped-job | registerAfter wrapped-job | jobs/after.ts#startWrappedJob | Queue | - | jobs/after.ts:wrapped-job",
            "register-after-wrapped-named | registerAfter wrapped-named | jobs/after.ts#startWrappedNamed | Queue | - | jobs/after.ts:wrapped-named",
            // A written type that is a local alias, followed to the import it names.
            "register-after-aliased | registerAfter aliased | jobs/aliased.ts#startAliased | Queue | - | jobs/aliased.ts:aliased",
            // A registration inside the argument that runs first: offered, and the nearest registration decides.
            "register-job-inner | registerJob inner | jobs/before-nested.ts#startBeforeNested | Queue | - | jobs/before-nested.ts:inner",
            "register-after-outer | registerAfter outer | jobs/before-nested.ts#startBeforeNested | Queue | - | jobs/before-nested.ts:outer",
            // One key inside and around: the outer registration, which the walk collects for the site first.
            "register-after-same | registerAfter same | jobs/before-nested.ts#startNestedSameKey | Queue | - | jobs/before-nested.ts:same",
            // A workspace class's method, and a function an object a function returns holds, named by the entry point too.
            "enqueue-after-class-wrapped | enqueueAfter class-wrapped | jobs/class-wrapper.ts#startClassWrapped | Queue | - | jobs/class-wrapper.ts:class-wrapped",
            "enqueue-after-held-wrapped | enqueueAfter held-wrapped | jobs/class-wrapper.ts#startHeldWrapped | Queue | - | jobs/class-wrapper.ts:held-wrapped",
            "schedule-0-9 | schedule 0 9 * * * | jobs/digest.ts#startJobs | Scheduler | - | jobs/digest.ts:7",
            "register-job-rebuild-index | registerJob rebuild-index | jobs/digest.ts#startJobs | Queue | - | jobs/digest.ts:rebuild-index",
            // Kept under a name at the top level too (`task`): the same entry, offered once.
            "schedule-5 | schedule */5 * * * * | jobs/digest.ts#pollInbox | Scheduler | - | -",
            "register-job-local-run | registerJob local-run | jobs/digest.ts#startLocal | Queue | - | jobs/digest.ts:local-run",
            // Two registrations under one key: the first, which the site runs.
            "schedule-daily | schedule DAILY | jobs/digest.ts#startTwice | Scheduler | - | jobs/digest.ts:DAILY",
            // Not in a function the factory returns, an arrow's body makes or an object holds, even one handed to a
            // call (makeReturned, makeArrow, makeHolder, makeObject, `0 17` in startNow): the walk only makes those. One
            // it calls at once or hands a call runs, and is offered; so is a call an object property holds (`held`).
            "schedule-0-15 | schedule 0 15 * * * | jobs/factory.ts#startNow | Scheduler | - | jobs/factory.ts:71",
            "schedule-0-16 | schedule 0 16 * * * | jobs/factory.ts#startNow | Scheduler | - | jobs/factory.ts:76",
            "schedule-0-19 | schedule 0 19 * * * | jobs/factory.ts#startNow | Scheduler | - | jobs/factory.ts:88",
            // One it makes under a name, holds in an object or declares, and calls, runs too (startCalled); not
            // one an object holds that nothing calls (`0 23`).
            "schedule-0-20 | schedule 0 20 * * * | jobs/factory.ts#startCalled | Scheduler | - | jobs/factory.ts:98",
            "schedule-0-21 | schedule 0 21 * * * | jobs/factory.ts#startCalled | Scheduler | - | jobs/factory.ts:104",
            "schedule-0-22 | schedule 0 22 * * * | jobs/factory.ts#startCalled | Scheduler | - | jobs/factory.ts:115",
            // A function it makes and hands a registration runs as that one's use case: not a route it registers
            // (`GET /later`). Nor a top-level registration in a function an arrow's body makes (makeNamedStarter), nor
            // one in a class a function declares or returns (makeWorker).
            "schedule-later-routes | schedule later-routes | jobs/factory.ts#startLater | Scheduler | - | jobs/factory.ts:later-routes",
            // One key in a function it calls later and in a registration before that call: the registration, which
            // the walk collects first. Not a class's method by its bare name (startMethod), nor a local, or a block's,
            // assigned what is no function (startReassigned, startBlockReassigned).
            "register-job-called-same | registerJob called-same | jobs/factory.ts#startCalledSameKey | Queue | - | jobs/factory.ts:called-same",
            // A local a plain `=` assigns a function after it is declared (startAssigned).
            "register-job-assigned | registerJob assigned | jobs/factory.ts#startAssigned | Queue | - | jobs/factory.ts:assigned",
            // One an assignment makes and the function calls (startAssignedCalled); not one nothing calls (makeAssignedStarter).
            "schedule-assigned-run | schedule assigned-run | jobs/factory.ts#startAssignedCalled | Scheduler | - | jobs/factory.ts:assigned-run",
            // And a block's `let` a plain `=` directly in that block assigns one (startBlockAssigned).
            "register-job-block-assigned | registerJob block-assigned | jobs/factory.ts#startBlockAssigned | Queue | - | jobs/factory.ts:block-assigned",
            // A plain `=` assigns one the function hands a registration: not a route it registers (`GET /assigned-later`).
            "register-job-assigned-later | registerJob assigned-later | jobs/factory.ts#startAssignedLater | Queue | - | jobs/factory.ts:assigned-later",
            // Not one under a name defined twice, or held by one (startReplaced, startReplacedHolder); one `useCallback` keeps
            // and the function calls (startCallbackCalled).
            "schedule-called-callback | schedule called-callback | jobs/factory.ts#startCallbackCalled | Scheduler | - | jobs/factory.ts:called-callback",
            // Nor a declared function assigned again, nor one a class field calls (startDeclaredReplaced, startClassField);
            // one `useCallback` keeps, assigned later or held in an object, and the function calls.
            "schedule-assigned-callback | schedule assigned-callback | jobs/factory.ts#startCallbackAssigned | Scheduler | - | jobs/factory.ts:assigned-callback",
            "schedule-held-callback | schedule held-callback | jobs/factory.ts#startCallbackHeld | Scheduler | - | jobs/factory.ts:held-callback",
            // A `useCallback` nothing calls still runs its dependency list (startCallbackDeps).
            "schedule-callback-dep | schedule callback-dep | jobs/factory.ts#startCallbackDeps | Scheduler | - | jobs/factory.ts:callback-dep",
            "schedule-callback-dep-assigned | schedule callback-dep-assigned | jobs/factory.ts#startCallbackDeps | Scheduler | - | jobs/factory.ts:callback-dep-assigned",
            "schedule-callback-dep-held | schedule callback-dep-held | jobs/factory.ts#startCallbackDeps | Scheduler | - | jobs/factory.ts:callback-dep-held",
            "schedule-dep-order | schedule dep-order | jobs/factory.ts#startHookDepsOrder | Scheduler | - | jobs/factory.ts:dep-order",
            "schedule-returned-dep | schedule returned-dep | jobs/factory.ts#startReturnedHookDeps | Scheduler | - | jobs/factory.ts:returned-dep",
            "schedule-arrow-dep | schedule arrow-dep | jobs/factory.ts#startArrowHookDeps | Scheduler | - | jobs/factory.ts:arrow-dep",
            "schedule-wrapped-hook-run | schedule wrapped-hook-run | jobs/factory.ts#startWrappedHookRun | Scheduler | - | jobs/factory.ts:wrapped-hook-run",
            "schedule-wrapped-key | schedule wrapped-key | jobs/factory.ts#startWrappedKey | Scheduler | - | jobs/factory.ts:531",
            "schedule-kept-called | schedule kept-called | jobs/factory.ts#startKeptCalled | Scheduler | - | jobs/factory.ts:kept-called",
            "schedule-kept-assigned | schedule kept-assigned | jobs/factory.ts#startKeptAssigned | Scheduler | - | jobs/factory.ts:kept-assigned",
            "schedule-kept-chained | schedule kept-chained | jobs/factory.ts#startKeptChained | Scheduler | - | jobs/factory.ts:kept-chained",
            // A class expression's own name hides no import outside it (startClassNamed), and a static field runs
            // when the module loads (`Sweeper.nightly`).
            "schedule-class-named | schedule class-named | jobs/factory.ts#startClassNamed | Scheduler | - | jobs/factory.ts:class-named",
            "schedule-static-field | schedule static-field | jobs/factory.ts#sweep | Scheduler | - | -",
            // A local `useCallback` is not React's: what it is handed runs.
            "schedule-0-10 | schedule 0 10 * * * | jobs/local-hook.ts#startLocalHook | Scheduler | - | jobs/local-hook.ts:13",
            // Two registrations under one key for two actors: the first, which the site runs whatever its actor.
            "register-job-daily | registerJob daily | jobs/mixed-actors.ts#startMixedActors | Queue | - | jobs/mixed-actors.ts:daily",
            // node-schedule's named form: the first listed argument that is a function (`handler = [1, 2]`).
            "schedule-job-digest | scheduleJob digest | jobs/named-schedule.ts#startNamed | Scheduler | - | jobs/named-schedule.ts:digest",
            // A `useCallback` that is not React's is any call: what it is handed may run.
            "schedule-0-8 | schedule 0 8 * * * | jobs/namespaced-callback.ts#startWithHooks | Scheduler | - | jobs/namespaced-callback.ts:17",
            // Nor is `React.useCallback` where a parameter named `React` hides the import.
            "schedule-0-6 | schedule 0 6 * * * | jobs/namespaced-callback.ts#startShadowedReact | Scheduler | - | jobs/namespaced-callback.ts:27",
            // Not `inner`: it is inside the outer registration's handler, which runs later (jobs/nested.ts).
            "schedule-outer | schedule outer | jobs/nested.ts#startNested | Scheduler | - | jobs/nested.ts:outer",
            // Nor a route inside a scheduled handler (`GET /later`): only the schedule.
            "schedule-routes | schedule routes | jobs/nested.ts#startRoutesLater | Scheduler | - | jobs/nested.ts:routes",
            "nightly-compact | nightly compact | jobs/nightly.ts#startNightly | Queue | - | jobs/nightly.ts:compact",
            // A private field's written type (`this.#jobs: Jobs`).
            "register-after-private | registerAfter private | jobs/private-field.ts#PrivateWorker.start | Queue | - | jobs/private-field.ts:private",
            // A listed argument an earlier one assigns what is no function is not the job (`handler = [1, 2]`).
            "schedule-job | scheduleJob | jobs/rebound-arg.ts#startRebound | Scheduler | - | jobs/rebound-arg.ts:15",
            "enqueue-after-late | enqueueAfter late | jobs/registry.ts#startRegistry | Queue | - | jobs/registry.ts:late",
            // Routes a catalog handler entry takes; their handlers' registrations run later, never in the setup (route-deferred.ts).
            "start | POST /start | jobs/route-deferred.ts#startRoutes | Client | - | jobs/route-deferred.ts:/start",
            "opt | POST /opt | jobs/route-deferred.ts#startRoutes | Client | - | jobs/route-deferred.ts:/opt",
            "hook-dep | GET /hook-dep | jobs/route-deferred.ts#startHookRoutes | Client | - | jobs/route-deferred.ts:/hook-dep",
            "schedule-hook-handed | schedule hook-handed | jobs/route-deferred.ts#startHookRoutes | Scheduler | - | jobs/route-deferred.ts:hook-handed",
            "hook-dep-assigned | GET /hook-dep-assigned | jobs/route-deferred.ts#startHookRoutes | Client | - | jobs/route-deferred.ts:/hook-dep-assigned",
            "schedule-hook-assigned | schedule hook-assigned | jobs/route-deferred.ts#startHookRoutes | Scheduler | - | jobs/route-deferred.ts:hook-assigned",
            "schedule-hook-wrapped | schedule hook-wrapped | jobs/route-deferred.ts#startWrappedHookRoutes | Scheduler | - | jobs/route-deferred.ts:hook-wrapped",
            "schedule-kept-hook | schedule kept-hook | jobs/route-deferred.ts#startKeptRoutes | Scheduler | - | jobs/route-deferred.ts:kept-hook",
            "schedule-kept-chain | schedule kept-chain | jobs/route-deferred.ts#startKeptChainRoutes | Scheduler | - | jobs/route-deferred.ts:kept-chain",
            // A nested function's parameter or local hides the import only inside it (and startNestedLocal's `go`).
            "schedule-0-4 | schedule 0 4 * * * | jobs/shadowed.ts#startHelper | Scheduler | - | jobs/shadowed.ts:23",
            // And a block's, a loop's or a catch's only inside it.
            "schedule-0-7 | schedule 0 7 * * * | jobs/shadowed.ts#startBlock | Scheduler | - | jobs/shadowed.ts:42",
            // Names in types are not locals: they hide nothing.
            "schedule-0-3 | schedule 0 3 * * * | jobs/shadowed.ts#startTypedName | Scheduler | - | jobs/shadowed.ts:69",
            // A block's function under a parameter's name (startBlockOverParam).
            "register-job-block-over-param | registerJob block-over-param | jobs/shadowed.ts#startBlockOverParam | Queue | - | jobs/shadowed.ts:block-over-param",
            // A parameter's written type names the module (`jobs: Jobs`).
            "register-after-typed-param | registerAfter typed-param | jobs/typed-param.ts#startTyped | Queue | - | jobs/typed-param.ts:typed-param",
            // Not found: a parameter named as an import (jobs/shadowed.ts), a spread before the
            // handler (jobs/spread.ts), registrations in functions the factory only makes
            // (jobs/factory.ts, `useCallback` too, and `React.useCallback` in jobs/namespaced-callback.ts),
            // locals hiding a module function (digest.ts, startShadowed and startData), a local that is
            // data under a name a nested function makes a function (digest.ts, startNestedName), a local that is
            // data under an object's key that names a function (digest.ts, startObjectKey), a block's local
            // that is no function hiding the function's own (shadowed.ts, startNulled), and a nested
            // function's parameter hiding a block's typed local (typed-param.ts, startHidden). Found: a
            // field's written type (`this.jobs: Jobs`).
            "register-after-typed | registerAfter typed | jobs/worker.ts#Worker.start | Queue | - | jobs/worker.ts:typed",
            // A wrapper the workspace defines is named by the entry point too.
            "enqueue-after-wrapped | enqueueAfter wrapped | jobs/wrapped.ts#startWrapped | Queue | - | jobs/wrapped.ts:wrapped",
            // An anonymous `export default function`.
            "default-ping-ts | default /ping.ts | pages/api/ping.ts#default | Client | - | -",
        ],
        "{rows:#?}"
    );
    // Nor a module-level name assigned what is no function, at the top level or inside a function
    // (jobs/module-reassigned.ts, Row.tsx `RowModuleSave`), nor a module-level `let` the walk reads as a store (`RowTopLet`).
    for id in [
        "schedule-module-reassigned",
        "register-job-module-reassigned-keyed",
        "row-module-save-module-save-click",
        "row-top-let-top-let-save-click",
        // Nor a nested function's parameter inside a block that binds the name (`RowBlockShadowsParam`'s `map` callback).
        "row-block-shadows-param-save-blur",
        // Nor a nested callback's parameter inside a block that binds the name (`startBlockOverParam`'s `forEach` callback).
        "register-job-block-over-param-nested",
        // Nor what a function an assignment makes registers when nothing calls it (`makeAssignedStarter`).
        "schedule-assigned-made",
        // Nor what one an object's member or a `||=` is assigned registers, though the function calls it.
        "schedule-member-assigned",
        "schedule-or-assigned",
        // Nor a handler a block's own `useCallback` makes, which hides React's (`RowBlockHook`).
        "row-block-hook-save-click",
        // Nor what a hook's function behind a type-only wrapper registers (`startWrappedHookRoutes`, `startWrappedEffect`).
        "wrapped-kept",
        "schedule-wrapped-effect",
        // Nor what an inline DOM handler behind a type-only wrapper registers, or a held one an element is handed
        // (`DeferredWrapped`, `DeferredHeld`).
        "schedule-daily-2",
        "held-later",
        // Nor what an uncalled function registers: a block's destructured `run` is another binding, and a nested
        // function's parameter default runs only when it is called (`startDestructuredBlock`, `startDefaultParam`).
        "schedule-destructured-ghost",
        "schedule-default-ghost",
        // Nor what one registers when a block's own `let` of its name, given no value there, is what is called
        // (`startUninitShadow`).
        "schedule-uninit-ghost",
        // Nor what a function an array holds registers (`startArrayHeld`): the walk only makes it.
        "schedule-array-ghost",
        // Nor what a function a choice or a logical operand gives registers (`startChosenHeld`).
        "schedule-chosen-ghost",
        "schedule-logical-ghost",
        // Nor what a function registers that the registering function calls only before it has it (`startCalledFirst`).
        "schedule-order-ghost",
        // Nor one called only in the value its name is given (`rerun = useCallback(…, [rerun?.()])`: `startCalledInValue`).
        "schedule-value-ghost",
        // Nor a route a function kept by name registers when the hook is handed out (`startKeptRoutes`), nor a
        // registration or a prop handed a name before its function (`startHandedBeforeValue`, `RowBeforeValue`).
        "kept-route",
        "kept-chain-route",
        "schedule-kept-old",
        "schedule-kept-new",
        "register-job-before-value",
        "row-before-value-save-click",
        // Nor what a function `void` only evaluates registers (`startVoided`), an instance field (`Sweeper.task`), a
        // parameter default, which the walk never evaluates (`unusedDefault`, `startNestedDefault`), or a function a
        // destructuring default makes (`startDestructuredDefault`).
        "schedule-voided-ghost",
        "schedule-field-ghost",
        "schedule-param-ghost",
        "schedule-nested-default-ghost",
        "schedule-default-fn-ghost",
        // Nor a class expression's static field calling the class by its own name (`OwnName`, `startOwnName`).
        "schedule-own-name-ghost",
        "schedule-inner-name-ghost",
    ] {
        assert!(found.iter().all(|s| s.id != id), "{id}: {rows:#?}");
    }
    // A handler the registering function was handed is data, not a function it makes.
    assert!(found.iter().all(|s| s.id != "register-job-given-run"), "{rows:#?}");
    // Without the team's entry, its wrapper is not a registration.
    let plain = suggest_with(&src, &flowmap_core::builtin_catalog()).unwrap();
    assert!(plain.iter().all(|s| !s.title.starts_with("registerJob")));
    // Every suggestion runs: its entry and site name a function the walk finds.
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let mut traces = std::collections::BTreeMap::new();
    for s in &found {
        let m = analyze_model(&src, &s.entry, &opts).unwrap_or_else(|e| panic!("{}: {e}", s.id));
        traces.insert(s.id.clone(), m.trace_at(Level::Function).to_string());
    }
    // Added, a DOM event keeps its event: without it the User would not be clicking.
    let click = found.iter().find(|s| s.id == "toolbar-export-drawing-click").unwrap();
    assert!(click.to_toml(".").unwrap().contains("\nevent = \"Click\"\n"), "{}", click.to_toml(".").unwrap());
    // The handler is the argument the entry point names (`handler = 2`), not the first function handed.
    let after = &traces["register-after-digest"];
    assert!(after.contains("jobs/after.ts#digest") && !after.contains("jobs/after.ts#before"), "{after}");
    // So are inline handlers: the first function made in the call is not the job.
    let inline = &traces["register-after-inline-digest"];
    assert!(inline.contains("jobs/send.ts#sendDigest") && !inline.contains("jobs/after.ts#before"), "{inline}");
    // A line site is held to the argument the entry point names too, when the call has no key.
    let spaced = &traces["register-after-digest-job"];
    assert!(spaced.contains("jobs/send.ts#sendDigest") && !spaced.contains("jobs/after.ts#before"), "{spaced}");
    // Argument 2 behind a type-only wrapper is still the job, inline or named.
    let wrapped = &traces["register-after-wrapped-job"];
    assert!(wrapped.contains("jobs/send.ts#sendDigest") && !wrapped.contains("jobs/after.ts#before"), "{wrapped}");
    let wrapped = &traces["register-after-wrapped-named"];
    assert!(wrapped.contains("jobs/after.ts#digest") && !wrapped.contains("jobs/after.ts#before"), "{wrapped}");
    // A kept function behind a type-only wrapper runs where its name is called.
    let hooked = &traces["schedule-wrapped-hook-run"];
    assert!(hooked.contains("/wrapped-hook-run"), "{hooked}");
    // A nested function's parameter default does not reset the handler.
    for (id, path) in
        [("row-default-reset-save-click", "/default-reset-save"), ("row-held-default-reset-save-click", "/held-default-reset-save")]
    {
        assert!(traces[id].contains(path), "{id}: {}", traces[id]);
    }
    // A hook's dependencies register where they are written, before a later registration of the key.
    let order = &traces["schedule-dep-order"];
    assert!(order.contains("/dep-order-first") && !order.contains("/dep-order-second"), "{order}");
    // A named handler behind a type-only wrapper runs by its line.
    let wrapped = &traces["row-named-wrapped-save-click"];
    assert!(wrapped.contains("/named-wrapped"), "{wrapped}");
    // A function an object in parentheses holds is the one its site runs.
    let paren = &traces["row-paren-save-click"];
    assert!(paren.contains("/paren-save"), "{paren}");
    // A called function's registration is the one its site runs.
    for (id, path) in [("schedule-0-20", "/bound-run"), ("schedule-0-21", "/obj-run"), ("schedule-0-22", "/declared")] {
        let t = &traces[id];
        assert!(t.contains(path) && !t.contains("/idle"), "{id}: {t}");
    }
    // And a receiver the code was handed (`module = "*"`), as discovery matched it.
    let late = &traces["enqueue-after-late"];
    assert!(late.contains("jobs/registry.ts#digest") && !late.contains("jobs/registry.ts#before"), "{late}");
    // Two events with one named handler on one element: each use case runs its own event.
    let blur = &traces["save-button-save-blur"];
    assert!(blur.contains("onBlur") && !blur.contains("onChange") && !blur.contains("onClick"), "{blur}");
    // A DOM event's actor is the entry point's own.
    // Both elements name the one site: its handler runs once, given one event.
    let twice = &traces["twice-save-click"];
    assert_eq!(twice.matches("dom-event").count(), 1, "{twice}");
    let review = &traces["review-confirm-double-click"];
    assert!(review.contains("actor:Operator") && !review.contains("actor:User"), "{review}");
    // The one offered of two on a line runs the first, not the other.
    let pair = &traces["query-a"];
    assert!(pair.contains("/a") && !pair.contains("/b"), "{pair}");
    let pair = &traces["pair-a-click"];
    assert!(pair.contains("/x") && !pair.contains("/y"), "{pair}");
    // A typed field's registration runs argument 2, as the walk reads it.
    let typed = &traces["register-after-typed"];
    assert!(typed.contains("jobs/worker.ts#digest") && !typed.contains("jobs/worker.ts#before"), "{typed}");
    let typed = &traces["register-after-typed-param"];
    assert!(typed.contains("jobs/typed-param.ts#digest") && !typed.contains("jobs/typed-param.ts#before"), "{typed}");
    assert!(traces["schedule-job-digest"].contains("/named"), "{}", traces["schedule-job-digest"]);
    assert!(traces["schedule-0-8"].contains("/hooks"), "{}", traces["schedule-0-8"]);
    assert!(traces["schedule-0-6"].contains("/shadowed-react"), "{}", traces["schedule-0-6"]);
    let twice = &traces["schedule-daily"];
    assert!(twice.contains("jobs/send.ts#sendDigest") && !twice.contains("/second"), "{twice}");
    let block = &traces["schedule-0-7"];
    assert!(block.contains("/block") && !block.contains("/block-local"), "{block}");
    // What an inline DOM handler registers runs later, not on the click.
    let deferred = &traces["deferred-button-click"];
    assert!(!deferred.contains("/deferred"), "{deferred}");
    let memo = &traces["schedule-memo"];
    assert!(memo.contains("/memo-job") && !memo.contains("/effect-job"), "{memo}");
    let daily = &traces["register-job-daily"];
    assert!(daily.contains("/queued") && !daily.contains("/scheduled"), "{daily}");
    // A line site is the inline handler's; the named one on its line is matched by its name only.
    let inline = &traces["mixed-b-click"];
    assert!(inline.contains("/inline") && !inline.contains("/save"), "{inline}");
    let save = &traces["mixed-save-click"];
    assert!(save.contains("/save") && !save.contains("/inline"), "{save}");
    for (id, path) in [("schedule-0-15", "/now"), ("schedule-0-16", "/each"), ("schedule-0-19", "/held-call")] {
        assert!(traces[id].contains(path), "{id}: {}", traces[id]);
    }
    let typed = &traces["schedule-0-3"];
    assert!(typed.contains("/typed-name"), "{typed}");
    // The outer handler runs; the inner registration's handler runs later still.
    let outer = &traces["schedule-outer"];
    assert!(!outer.contains("/later"), "{outer}");
    // A registration in the argument that runs first is held to its own handler, not the outer one's.
    let inner = &traces["register-job-inner"];
    assert!(inner.contains("/inner") && !inner.contains("/outer"), "{inner}");
    let outer = &traces["register-after-outer"];
    assert!(outer.contains("/outer") && !outer.contains("/inner"), "{outer}");
    let one_key = &traces["register-after-same"];
    assert!(one_key.contains("/outer") && !one_key.contains("/same-inner"), "{one_key}");
    let private = &traces["register-after-private"];
    assert!(private.contains("jobs/private-field.ts#digest") && !private.contains("jobs/private-field.ts#before"), "{private}");
    let aliased = &traces["register-after-aliased"];
    assert!(aliased.contains("jobs/send.ts#sendDigest") && !aliased.contains("jobs/aliased.ts#before"), "{aliased}");
    let called = &traces["register-job-called-same"];
    assert!(called.contains("/called-queued") && !called.contains("/called-scheduled"), "{called}");
    // The job a workspace wrapper is handed is the one its site runs.
    let wrapped = &traces["enqueue-after-wrapped"];
    assert!(wrapped.contains("/wrapped-job"), "{wrapped}");
    for (id, path) in [("enqueue-after-class-wrapped", "/class-wrapped-job"), ("enqueue-after-held-wrapped", "/held-wrapped-job")] {
        assert!(traces[id].contains(path), "{id}: {}", traces[id]);
    }
    for (id, path) in [
        ("row-reset-later-save-click", "/reset-save"),
        ("row-held-reset-save-click", "/held-reset-save"),
        ("row-block-shadows-param-save-click", "/block-shadow-save"),
        ("row-let-assigned-save-click", "/let-assigned-save"),
        ("register-job-assigned", "/assigned"),
        ("register-job-block-over-param", "/block-over-param"),
        ("schedule-job", "/rebound-job"),
        ("schedule-assigned-run", "/assigned-run"),
        ("row-block-let-assigned-save-click", "/block-let-assigned-save"),
        ("row-class-field-save-click", "/class-field-save"),
        ("row-held-class-field-save-click", "/held-class-field-save"),
        ("row-wrapped-save-click", "/wrapped-save"),
        ("row-held-wrapped-save-click", "/held-wrapped-save"),
        ("register-job-block-assigned", "/block-assigned"),
        ("register-job-assigned-later", "/assigned-later"),
        ("schedule-called-callback", "/called-callback"),
        ("schedule-assigned-callback", "/assigned-callback"),
        ("schedule-held-callback", "/held-callback"),
    ] {
        assert!(traces[id].contains(path), "{id}: {}", traces[id]);
    }
}

/// Each repeatable job is suggested as a Scheduler use case, found where it is added; a
/// one-off add is not (Rule 6.18).
#[test]
fn repeatable_jobs_are_suggested_as_scheduler_use_cases() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/actors/schedules");
    let src = dir.join("src");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let found = suggest_with(&src, &catalog).unwrap();
    let rows: Vec<String> = found
        .iter()
        .map(|s| format!("{} | {} | {} | {} | {}", s.id, s.title, s.entry.entry, s.entry.actor, s.entry.site.as_deref().unwrap_or("-")))
        .collect();
    assert_eq!(
        rows,
        [
            "archive-schedule | archive schedule | worker/bulk.ts#startBulk | Scheduler | worker/bulk.ts:archive:schedule",
            "digest-schedule | digest schedule | worker/direct.ts#startDirect | Scheduler | worker/direct.ts:digest:schedule",
            "later | POST /later | worker/handled.ts#startHandled | Client | worker/handled.ts:/later",
            "digest-schedule-2 | digest schedule | worker/local.ts#startLocal | Scheduler | worker/local.ts:digest:schedule",
            "coverage-export-schedule | coverage-export schedule | worker/main.ts#main | Scheduler | worker/main.ts:coverage-export:schedule",
            "digest-schedule-3 | digest schedule | worker/main.ts#main | Scheduler | worker/main.ts:digest:schedule",
            "reports-schedule | reports schedule | worker/main.ts#main | Scheduler | worker/main.ts:reports:schedule",
            "coverage-export-stage | CoverageExportStage | worker/stages/coverage-export.ts#CoverageExportStage.handle | Queue | -",
        ],
        "{rows:#?}"
    );
    let opts = Options { catalog: catalog.clone(), ..Options::new(Tier::One, Level::Function) };
    let cases: Vec<(String, flowmap_core::Entry)> = found.iter().map(|s| (s.id.clone(), s.entry.clone())).collect();
    for s in &found {
        analyze_model(&src, &s.entry, &opts).unwrap_or_else(|e| panic!("{}: {e}", s.id));
    }
    // And each checks healthy: the lookup knows the site form.
    for h in flowmap_core::check::check(&src, &cases, &catalog).unwrap() {
        assert_eq!(h.problem, None, "{}", h.id);
    }
}

#[test]
fn an_inline_dom_handler_a_site_names_without_an_event_is_one_handler() {
    let root = PathBuf::from("/project/src");
    let text = "export function App() {\n  return <button onClick={() => fetch(\"/api/save\")}>Save</button>;\n}\n";
    let sources = flowmap_core::Files::new(vec![("App.tsx".into(), text.into())]);
    let entry = flowmap_core::Entry {
        entry: "App.tsx#App".into(),
        actor: "User".into(),
        event: None,
        site: Some("App.tsx:2".into()),
        language: None,
    };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    // Collected once as it is made (Rule 6.10), not again as the element's onClick.
    assert!(trace.contains("actor User : handler App.tsx:2") && !trace.contains("dom-event"), "{trace}");
}

#[test]
fn an_entry_points_handler_is_found_on_a_typed_receiver() {
    let root = PathBuf::from("/project/src");
    let text = "import type { Jobs } from '@acme/jobs'\n\
                \n\
                function before(): Promise<Response> {\n  return fetch('/before')\n}\n\
                \n\
                function digest(): Promise<Response> {\n  return fetch('/digest')\n}\n\
                \n\
                export class Worker {\n  private jobs: Jobs\n\
                \x20 start(): void {\n    this.jobs.registerAfter('typed', before, digest)\n  }\n}\n";
    let sources = flowmap_core::Files::new(vec![("worker.ts".into(), text.into())]);
    let catalog = Catalog::parse(
        "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\ntitle = 0\nactor = \"Queue\"\n",
    )
    .unwrap();
    let entry = flowmap_core::Entry {
        entry: "worker.ts#Worker.start".into(),
        actor: "Queue".into(),
        event: None,
        site: Some("worker.ts:typed".into()),
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    // `this.jobs` is a `Jobs` from `@acme/jobs`: argument 2 is the job, not the first function handed.
    assert!(trace.contains("worker.ts#digest") && !trace.contains("worker.ts#before"), "{trace}");
}

#[test]
fn a_line_sites_handler_is_the_named_argument_even_through_a_nested_call() {
    let root = PathBuf::from("/project/src");
    let text = "import { registerAfter, wrap } from '@acme/jobs'\n\
                \n\
                function before(): Promise<Response> {\n  return fetch('/before')\n}\n\
                \n\
                function digest(): Promise<Response> {\n  return fetch('/digest')\n}\n\
                \n\
                export function start(): void {\n  registerAfter('digest job', wrap(() => before()), () => digest())\n}\n";
    let sources = flowmap_core::Files::new(vec![("jobs.ts".into(), text.into())]);
    let catalog = Catalog::parse(
        "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\ntitle = 0\nactor = \"Queue\"\n",
    )
    .unwrap();
    let entry = flowmap_core::Entry {
        entry: "jobs.ts#start".into(),
        actor: "Queue".into(),
        event: None,
        site: Some("jobs.ts:12".into()),
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    // The function handed to `wrap` is inside another argument of the registration: not the job.
    assert!(trace.contains("jobs.ts#digest") && !trace.contains("jobs.ts#before"), "{trace}");
}

#[test]
fn a_line_site_on_a_call_whose_entry_point_argument_is_no_function_runs_the_function_handed() {
    // `*.query` (handler 0) matches `db.query`, but argument 0 is `sql`: the call registers
    // nothing, so the site names the function on its line, as before entry points (Rule 6.10).
    let root = PathBuf::from("/project/src");
    let text = "export function start(db: { query(sql: string, done: () => void): void }, sql: string): void {\n\
                \x20 db.query(sql, () => {\n    void fetch('/done')\n  })\n}\n";
    let sources = flowmap_core::Files::new(vec![("db.ts".into(), text.into())]);
    let entry = flowmap_core::Entry {
        entry: "db.ts#start".into(),
        actor: "Client".into(),
        event: None,
        site: Some("db.ts:2".into()),
        language: None,
    };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("/done"), "{trace}");
}

#[test]
fn a_keyed_sites_handler_is_never_a_function_inside_another_argument_of_the_registration() {
    // `wrap('digest', …)` has the registration's key too, but it is inside argument 1: what it
    // is handed is not the job, whether made there or named.
    let catalog = "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\ntitle = 0\nactor = \"Queue\"\n";
    for inner in ["() => before()", "before"] {
        let root = PathBuf::from("/project/src");
        let text = format!(
            "import {{ registerAfter, wrap }} from '@acme/jobs'\n\n\
             function before(): Promise<Response> {{\n  return fetch('/before')\n}}\n\n\
             function digest(): Promise<Response> {{\n  return fetch('/digest')\n}}\n\n\
             export function start(): void {{\n  registerAfter('digest', wrap('digest', {inner}), () => digest())\n}}\n"
        );
        let sources = flowmap_core::Files::new(vec![("jobs.ts".into(), text)]);
        let entry = flowmap_core::Entry {
            entry: "jobs.ts#start".into(),
            actor: "Queue".into(),
            event: None,
            site: Some("jobs.ts:digest".into()),
            language: None,
        };
        let opts = Options { catalog: Catalog::parse(catalog).unwrap(), ..Options::new(Tier::One, Level::Function) };
        let m = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains("jobs.ts#digest") && !trace.contains("jobs.ts#before"), "{inner}: {trace}");
    }
}

#[test]
fn a_typed_receivers_entry_point_listed_before_a_wildcard_one_names_the_handler() {
    // Discovery reads `jobs: Jobs` by its type and takes the first entry that matches, the typed
    // one (argument 2); the walk must not stop at the later `*` entry (argument 1).
    let root = PathBuf::from("/project/src");
    let text = "import type { Jobs } from '@acme/jobs'\n\n\
                function before(): Promise<Response> {\n  return fetch('/before')\n}\n\n\
                function digest(): Promise<Response> {\n  return fetch('/digest')\n}\n\n\
                export function start(jobs: Jobs): void {\n  jobs.registerAfter('typed', before, digest)\n}\n";
    let sources = flowmap_core::Files::new(vec![("jobs.ts".into(), text.into())]);
    let catalog = Catalog::parse(
        "[[entry_point]]\nform = \"call\"\nmodule = \"@acme/jobs\"\nfunction = \"registerAfter\"\nhandler = 2\ntitle = 0\nactor = \"Queue\"\n\n\
         [[entry_point]]\nform = \"call\"\nmodule = \"*\"\nfunction = \"registerAfter\"\nhandler = 1\ntitle = 0\nactor = \"Queue\"\n",
    )
    .unwrap();
    let entry = flowmap_core::Entry {
        entry: "jobs.ts#start".into(),
        actor: "Queue".into(),
        event: None,
        site: Some("jobs.ts:typed".into()),
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("jobs.ts#digest") && !trace.contains("jobs.ts#before"), "{trace}");
}

#[test]
fn a_wildcard_entry_points_handler_on_an_untyped_receiver_does_not_run_in_the_registering_use_case() {
    // `registry: any` has no catalog name, but `*.enqueueAfter` names argument 2: the job runs
    // later, as its own use case, so a run of `startRegistry` without the site does not walk it.
    // Argument 1 (`before`) is no handler and still runs.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let entry = flowmap_core::Entry {
        entry: "jobs/registry.ts#startRegistry".into(),
        actor: "Queue".into(),
        event: None,
        site: None,
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("jobs/registry.ts#before") && !trace.contains("jobs/registry.ts#digest"), "{trace}");
    // A tRPC procedure on a parameter (`t: any`, built-in `*.query`) is not run by the router either.
    let root = PathBuf::from("/project/src");
    let text = "export function makeRouter(t: any) {\n  return t.router({ users: t.procedure.query(() => fetch('/users')) })\n}\n";
    let sources = flowmap_core::Files::new(vec![("router.ts".into(), text.into())]);
    let entry =
        flowmap_core::Entry { entry: "router.ts#makeRouter".into(), actor: "Client".into(), event: None, site: None, language: None };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(!trace.contains("/users"), "{trace}");
}

#[test]
fn an_entry_points_handler_handed_to_a_workspace_wrapper_does_not_run_in_the_registering_use_case() {
    // `enqueueAfter` is the workspace's own (jobs/local-wrapper.ts) and `*.enqueueAfter` names
    // argument 2: the wrapper runs, but the job it forwards to an unseen scheduler runs later.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let entry = flowmap_core::Entry {
        entry: "jobs/wrapped.ts#startWrapped".into(),
        actor: "Queue".into(),
        event: None,
        site: None,
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("/wrapped-before") && !trace.contains("/wrapped-job"), "{trace}");
}

#[test]
fn an_entry_points_handler_handed_to_a_workspace_method_or_held_function_does_not_run_in_the_registering_use_case() {
    // `scheduler.enqueueAfter` is a workspace class's method and `jobs.enqueueAfter` a function an
    // object `makeJobs` returns holds (jobs/class-wrapper.ts): each runs, but not the job it forwards.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    for (start, path) in [("startClassWrapped", "/class-wrapped"), ("startHeldWrapped", "/held-wrapped")] {
        let entry = flowmap_core::Entry {
            entry: format!("jobs/class-wrapper.ts#{start}"),
            actor: "Queue".into(),
            event: None,
            site: None,
            language: None,
        };
        let m = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
        let trace = m.trace_at(Level::Function).to_string();
        assert!(trace.contains(&format!("{path}-before")) && !trace.contains(&format!("{path}-job")), "{start}: {trace}");
    }
}

#[test]
fn a_dom_events_actor_without_a_site_is_its_entry_points() {
    // The fixture's catalog names `onDoubleClick`'s actor Operator: run without a site, the
    // component's handler is still the Operator's, as the suggested site use case says.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let entry =
        flowmap_core::Entry { entry: "components/Review.tsx#Review".into(), actor: "User".into(), event: None, site: None, language: None };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(
        trace.contains("actor Operator : dom-event onDoubleClick")
            && trace.contains("actor:Operator -> components/Review.tsx#Review : {DoubleClick}"),
        "{trace}"
    );
    // Not the entry's own actor.
    assert!(
        !trace.contains("actor User : dom-event") && !trace.contains("actor:User -> components/Review.tsx#Review : {DoubleClick}"),
        "{trace}"
    );
}

#[test]
fn a_named_dom_handler_made_at_the_top_level_runs_without_a_site() {
    // `onClick={save}` names a module-level function: run without a site, the component's
    // elements still hand the User their events to it, as a site use case would (Rule 6.15).
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/entry-points");
    let catalog =
        flowmap_core::builtin_catalog().with(Catalog::parse(&std::fs::read_to_string(dir.join("catalog.toml")).unwrap()).unwrap());
    let entry = flowmap_core::Entry {
        entry: "components/Toolbar.tsx#SaveButton".into(),
        actor: "User".into(),
        event: None,
        site: None,
        language: None,
    };
    let opts = Options { catalog, ..Options::new(Tier::One, Level::Function) };
    let m = analyze_model(&dir.join("src"), &entry, &opts).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    for event in ["Click", "Change", "Blur"] {
        assert!(trace.contains(&format!("actor:User -> components/Toolbar.tsx#save : {{{event}}}")), "{event}: {trace}");
    }
}

#[test]
fn two_inline_dom_handlers_on_one_line_are_each_given_their_own_event() {
    // One line, two props: each handler is given its own event, not the first's.
    let root = PathBuf::from("/project/src");
    let text = "export function App() {\n  return <input onClick={() => fetch('/a')} onBlur={() => fetch('/b')} />\n}\n";
    let sources = flowmap_core::Files::new(vec![("App.tsx".into(), text.into())]);
    let entry = flowmap_core::Entry { entry: "App.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("actor:User -> App.tsx#App : {Click}") && trace.contains("actor:User -> App.tsx#App : {Blur}"), "{trace}");
}

#[test]
fn two_named_dom_handlers_on_one_line_each_run_without_a_site() {
    // One line, one prop, two named handlers: run without a site, each is the User's, not only the first.
    let root = PathBuf::from("/project/src");
    let text = "function save() {\n  return fetch('/save')\n}\n\nfunction remove() {\n  return fetch('/remove')\n}\n\n\
                export function App() {\n  return <div><button onClick={save} /><button onClick={remove} /></div>\n}\n";
    let sources = flowmap_core::Files::new(vec![("App.tsx".into(), text.into())]);
    let entry = flowmap_core::Entry { entry: "App.tsx#App".into(), actor: "User".into(), event: None, site: None, language: None };
    let m = flowmap_core::analyze_sources(&sources, &root, &entry, &Options::new(Tier::One, Level::Function)).unwrap();
    let trace = m.trace_at(Level::Function).to_string();
    assert!(trace.contains("actor:User -> App.tsx#save : {Click}") && trace.contains("actor:User -> App.tsx#remove : {Click}"), "{trace}");
}

/// A queue whose name ends in `queue` twice is suggested by the name the walk gives it, and the
/// suggestion analyzes (Rule 6.18).
#[test]
fn a_schedule_on_a_queue_named_with_queue_twice_analyzes() {
    let dir = std::env::temp_dir().join(format!("flowmap-suggest-queue-queue-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    let main = "import { Queue } from 'bullmq'\n\
                export async function main() {\n  await new Queue('digest-queue-queue').add('tick', {}, { repeat: { every: 1000 } })\n}\n";
    std::fs::write(dir.join("main.ts"), main).unwrap();
    let found = suggest(&dir).unwrap();
    let sites: Vec<Option<&str>> = found.iter().map(|s| s.entry.site.as_deref()).collect();
    assert_eq!(sites, [Some("main.ts:digest:schedule")]);
    analyze_model(&dir, &found[0].entry, &Options::new(Tier::One, Level::Function)).unwrap();
    drop(std::fs::remove_dir_all(&dir));
}

// Ruby's: each Rails route to an action the code defines is the Client's, each job's `perform` the Queue's, and
// the spec's job is not offered. Every one analyzes and checks healthy.
#[test]
fn rails_routes_and_jobs_are_found_and_each_analyzes() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/suggest/rails");
    let found = suggest(&src).unwrap();
    let rows: Vec<String> =
        found.iter().map(|s| format!("{} | {} | {} | {} | {}", s.id, s.title, s.entry.entry, s.entry.actor, s.at)).collect();
    assert_eq!(
        rows,
        [
            "post-orders | POST /orders | app/controllers/orders_controller.rb#OrdersController#create | Client | config/routes.rb:2",
            "get-orders-id | GET /orders/:id | app/controllers/orders_controller.rb#OrdersController#show | Client | config/routes.rb:2",
            "receipt-job | ReceiptJob | app/jobs/receipt_job.rb#ReceiptJob#perform | Queue | app/jobs/receipt_job.rb:2",
        ],
        "{rows:#?}"
    );
    let opts = Options::new(Tier::One, Level::Function);
    let create = analyze_model(&src, &found[0].entry, &opts).unwrap().trace_at(Level::Function).to_string();
    // The built-in catalog: `params` is what the Client gives, what `render` is handed goes back to it, and the
    // model asks the Database and hands the Queue its job, keyed by the outside classes the code's own come from.
    for line in [
        "exchange actor:Client -> app/controllers/orders_controller.rb#OrdersController#create : ∅ -> {order, status}",
        "exchange app/controllers/orders_controller.rb#OrdersController#create -> actor:Client : ∅ -> {item}",
        "exchange app/models/order.rb#Order.place -> actor:Database : {item} -> {order}",
        "exchange app/models/order.rb#Order.place -> actor:Queue : {id()} -> ∅",
        "annotate app/controllers/orders_controller.rb#OrdersController#create : delivers {order, status}",
    ] {
        assert!(create.lines().any(|l| l == line), "missing `{line}` in\n{create}");
    }
    for s in &found[1..] {
        analyze_model(&src, &s.entry, &opts).unwrap_or_else(|e| panic!("{}: {e}", s.id));
    }
    let cases: Vec<(String, flowmap_core::Entry)> = found.iter().map(|s| (s.id.clone(), s.entry.clone())).collect();
    for h in flowmap_core::check::check(&src, &cases, &flowmap_core::builtin_catalog()).unwrap() {
        assert_eq!(h.problem, None, "{}", h.id);
    }
}
