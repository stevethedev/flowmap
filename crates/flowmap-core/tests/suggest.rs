//! Use cases found by reading the code (spec: Rule 6.13).

use flowmap_core::suggest::suggest;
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
