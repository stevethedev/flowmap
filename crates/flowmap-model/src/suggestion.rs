//! A use case a project probably has, found by reading its code (spec: Rule 6.13).
//!
//! It is an entry the person can add to `.flowmap/use-cases.toml` and then open. Each language finds its own
//! (`Language::suggest`).

use std::fmt::Write as _;

use crate::Entry;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// A key for `use-cases.toml`: letters, digits and `-`.
    pub id: String,
    pub title: String,
    pub entry: Entry,
    /// `file:line` of what was found, for sorting and for the person to look at.
    pub at: String,
    /// The workspace package the entry is in, for grouping (Rule 1.14); none outside one.
    pub package: Option<String>,
}

impl Suggestion {
    /// The suggestion as a `use-cases.toml` table, its source folder `source` relative to
    /// the project.
    ///
    /// # Errors
    ///
    /// `fmt::Error` from writing the text, which writing to a `String` never gives.
    pub fn to_toml(&self, source: &str) -> Result<String, std::fmt::Error> {
        let q = |s: &str| toml::Value::String(s.to_owned()).to_string();
        let mut out = format!(
            "[{}]\ntitle = {}\nsource = {}\nentry = {}\nactor = {}\n",
            q(&self.id),
            q(&self.title),
            q(source),
            q(&self.entry.entry),
            q(&self.entry.actor)
        );
        if let Some(event) = &self.entry.event {
            writeln!(out, "event = {}", q(event))?;
        }
        if let Some(site) = &self.entry.site {
            writeln!(out, "site = {}", q(site))?;
        }
        if let Some(language) = &self.entry.language {
            writeln!(out, "language = {}", q(language))?;
        }
        Ok(out)
    }
}

/// `create-enrichment-review` from `CreateEnrichmentReview`, `SUBMIT_ROUTE` or `/users/:id`.
#[must_use]
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && prev_lower {
                out.push('-');
            }
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            out.push(c.to_ascii_lowercase());
        } else {
            prev_lower = false;
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() { "use-case".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggestion(language: Option<&str>) -> Suggestion {
        let entry = Entry {
            entry: "jobs.rb#Digest.perform".into(),
            actor: "Queue".into(),
            event: None,
            site: None,
            language: language.map(Into::into),
        };
        Suggestion { id: "digest".into(), title: "Digest".into(), entry, at: "jobs.rb:3".into(), package: None }
    }

    #[test]
    fn a_suggestion_writes_the_language_it_names() {
        assert!(suggestion(Some("ruby")).to_toml(".").unwrap().ends_with("\nlanguage = \"ruby\"\n"));
        assert!(!suggestion(None).to_toml(".").unwrap().contains("language"));
    }
}
