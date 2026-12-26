//! Flowmap core: reads a codebase without executing anything in it and produces the data flow trace
//! defined in `docs/analyzer-spec.md`. The analysis is a language's (`flowmap-lang-ts`); what it found,
//! and everything drawn from it, is `flowmap-model`'s.

pub use flowmap_lang_ts::*;
pub use flowmap_model::{arena, catalog, compare, diagnostics, export, model, system, trace, unknown, view};
