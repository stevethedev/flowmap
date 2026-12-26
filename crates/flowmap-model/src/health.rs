//! Upkeep (design: Teaching Flowmap): whether a use case still finds its code, and where a broken one may
//! have gone. Each language checks its own (`Language::check`).

use serde::Serialize;

/// One use case's health.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Health {
    pub id: String,
    /// What the use case says now.
    pub entry: String,
    pub site: Option<String>,
    /// Why its entry or site finds nothing; none when it is fine.
    pub problem: Option<String>,
    /// Where a broken one may have gone, each from a name in the code.
    pub candidates: Vec<Candidate>,
    /// For a line site whose function a keyed call is handed: the key site, which survives
    /// edits above it.
    pub key_site: Option<String>,
}

/// An entry and site a broken use case may be pointed at, and why.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Candidate {
    pub entry: String,
    pub site: Option<String>,
    pub why: String,
}
