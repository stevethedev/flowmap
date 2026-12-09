//! What a run can say about itself (design: Edge cases, "Trust" and "Broken file mid-edit"):
//! files read, files that do not parse, how many imports resolved, and how long each stage
//! took. The app shows it in its diagnostics panel; a broken file keeps the last good
//! diagram on screen.

use serde::Serialize;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    /// Source files read.
    pub files: u32,
    /// Files with a syntax error: the diagram is not trusted while any is listed.
    pub broken: Vec<Broken>,
    /// Imports of workspace files (relative, or a workspace package by name).
    pub imports: u32,
    /// Of those, the ones that name a file the workspace has.
    pub resolved: u32,
    /// The ones that do not, at most 50.
    pub unresolved: Vec<Unresolved>,
    /// Distinct packages imported from outside the workspace.
    pub packages: u32,
    /// Milliseconds per stage, in order.
    pub stages: Vec<Stage>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub file: String,
    pub line: u32,
    pub message: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Unresolved {
    pub file: String,
    pub specifier: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    pub name: String,
    pub millis: u32,
}
