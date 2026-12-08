//! The trace: one fact per line, as defined in the Analyzer Spec, "Output: the trace format".
//!
//! The viewer builds the diagram from these lines alone, and every fixture's
//! `expected.trace` is compared against them, so this module owns the canonical form:
//! sets sorted by code point, lines sorted by kind then text, tier prefix ignored for order.

use std::fmt;

/// Which analysis tier a line is restricted to. Unprefixed lines hold in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    One,
    Two,
}

impl Tier {
    pub fn prefix(self) -> &'static str {
        match self {
            Tier::One => "tier1: ",
            Tier::Two => "tier2: ",
        }
    }
}

/// Fact kinds, in canonical order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Actor,
    Exchange,
    Annotate,
    Name,
    Part,
    Gap,
}

impl Kind {
    fn from_keyword(word: &str) -> Option<Kind> {
        Some(match word {
            "actor" => Kind::Actor,
            "exchange" => Kind::Exchange,
            "annotate" => Kind::Annotate,
            "name" => Kind::Name,
            "part" => Kind::Part,
            "gap" => Kind::Gap,
            _ => return None,
        })
    }
}

pub const EMPTY_SET: &str = "\u{2205}";
const VERBS: [&str; 4] = ["reads", "creates", "updates", "delivers"];
pub const GAP_KINDS: [&str; 5] = [
    "unresolved-call",
    "dynamic-dispatch",
    "unknown-type",
    "unbalanced",
    "depth-limit",
];

/// One line of a trace. `fact` is the canonical text without the tier prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Line {
    pub only: Option<Tier>,
    pub kind: Kind,
    pub fact: String,
}

impl Line {
    fn sort_key(&self) -> (Kind, &str, Option<Tier>) {
        (self.kind, &self.fact, self.only)
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(tier) = self.only {
            f.write_str(tier.prefix())?;
        }
        f.write_str(&self.fact)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Trace {
    pub lines: Vec<Line>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

impl Trace {
    /// Parses trace text. Blank lines are ignored. Sets are canonicalized; line order is kept.
    pub fn parse(text: &str) -> Result<Trace, ParseError> {
        let mut lines = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            if raw.trim().is_empty() {
                continue;
            }
            let line = parse_line(raw).map_err(|message| ParseError {
                line: i + 1,
                message,
            })?;
            lines.push(line);
        }
        Ok(Trace { lines })
    }

    /// Sorts lines canonically and removes exact duplicates.
    pub fn canonical(mut self) -> Trace {
        self.lines.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        self.lines.dedup();
        self
    }

    pub fn is_canonical(&self) -> bool {
        self.lines
            .windows(2)
            .all(|w| w[0].sort_key() < w[1].sort_key())
    }

    /// The lines expected in a run at `tier`, prefixes stripped, in canonical order.
    pub fn for_tier(&self, tier: Tier) -> Trace {
        let lines = self
            .lines
            .iter()
            .filter(|l| l.only.is_none_or(|t| t == tier))
            .map(|l| Line {
                only: None,
                ..l.clone()
            })
            .collect();
        Trace { lines }.canonical()
    }

    /// Merges the traces of a Tier 1 and a Tier 2 run into one golden:
    /// lines in both are unprefixed, the rest carry their tier's prefix.
    pub fn merge_tiers(tier1: &Trace, tier2: &Trace) -> Trace {
        let t1 = tier1.for_tier(Tier::One);
        let t2 = tier2.for_tier(Tier::Two);
        let mut lines = Vec::new();
        for l in &t1.lines {
            let only = if t2.lines.contains(l) {
                None
            } else {
                Some(Tier::One)
            };
            lines.push(Line { only, ..l.clone() });
        }
        for l in &t2.lines {
            if !t1.lines.contains(l) {
                lines.push(Line {
                    only: Some(Tier::Two),
                    ..l.clone()
                });
            }
        }
        Trace { lines }.canonical()
    }
}

impl fmt::Display for Trace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for line in &self.lines {
            writeln!(f, "{line}")?;
        }
        Ok(())
    }
}

fn parse_line(raw: &str) -> Result<Line, String> {
    let (only, rest) = if let Some(r) = raw.strip_prefix(Tier::One.prefix()) {
        (Some(Tier::One), r)
    } else if let Some(r) = raw.strip_prefix(Tier::Two.prefix()) {
        (Some(Tier::Two), r)
    } else {
        (None, raw)
    };
    let keyword = rest.split(' ').next().unwrap_or("");
    let kind = Kind::from_keyword(keyword).ok_or_else(|| format!("unknown fact `{keyword}`"))?;
    let body = &rest[keyword.len()..];
    let body = body
        .strip_prefix(' ')
        .ok_or_else(|| format!("`{keyword}` needs a body"))?;
    let fact = match kind {
        Kind::Actor => {
            let (name, reason) = split_colon(body)?;
            word(name, "actor name")?;
            nonempty(reason, "actor reason")?;
            format!("actor {name} : {reason}")
        }
        Kind::Exchange => {
            let (boxes, sets) = split_colon(body)?;
            let (asker, answerer) = boxes
                .split_once(" -> ")
                .ok_or("exchange needs `asker -> answerer`")?;
            word(asker, "asker")?;
            word(answerer, "answerer")?;
            let (given, rest) = split_sets(sets)?;
            // An exchange in a branch the slice could not decide says when (Rule 8.5).
            let end = set_end(rest)?;
            let (got, when) = rest.split_at(end);
            let when = match when.strip_prefix(" when ") {
                Some(w) => {
                    nonempty(w.trim(), "condition")?;
                    format!(" when {}", w.trim())
                }
                None if when.is_empty() => String::new(),
                None => return Err(format!("unexpected `{when}` after the sets")),
            };
            format!(
                "exchange {asker} -> {answerer} : {} -> {}{when}",
                canonical_set(given)?,
                canonical_set(got)?
            )
        }
        Kind::Annotate => {
            let (bx, verb_part) = split_colon(body)?;
            word(bx, "box")?;
            let verb = verb_part.split(' ').next().unwrap_or("");
            if !VERBS.contains(&verb) {
                return Err(format!("unknown verb `{verb}`"));
            }
            let args = verb_part[verb.len()..]
                .strip_prefix(' ')
                .ok_or("verb needs a set")?;
            let (set, from) = match args.split_once(" from ") {
                Some((s, f)) => (s, Some(f)),
                None => (args, None),
            };
            let mut out = format!("annotate {bx} : {verb} {}", canonical_set(set)?);
            match (verb, from) {
                ("updates", None) => return Err("`updates` needs `from`".into()),
                ("reads" | "delivers", Some(_)) => {
                    return Err(format!("`{verb}` takes no `from`"));
                }
                (_, Some(f)) => {
                    out.push_str(" from ");
                    out.push_str(&canonical_from(f)?);
                }
                _ => {}
            }
            out
        }
        Kind::Name => {
            let (datum, locals) = split_colon(body)?;
            word(datum, "datum")?;
            let mut pairs: Vec<&str> = locals.split(' ').collect();
            for p in &pairs {
                let (b, l) = p
                    .split_once('=')
                    .ok_or_else(|| format!("`{p}` is not box=local"))?;
                word(b, "box")?;
                nonempty(l, "local name")?;
            }
            pairs.sort_unstable();
            format!("name {datum} : {}", pairs.join(" "))
        }
        Kind::Part => {
            let (p, whole) = body.split_once(" of ").ok_or("part needs `p of whole`")?;
            word(p, "part")?;
            word(whole, "whole")?;
            format!("part {p} of {whole}")
        }
        Kind::Gap => {
            let (bx, rest) = split_colon(body)?;
            word(bx, "box")?;
            let gap_kind = rest.split(' ').next().unwrap_or("");
            if !GAP_KINDS.contains(&gap_kind) {
                return Err(format!("unknown gap kind `{gap_kind}`"));
            }
            let detail = rest[gap_kind.len()..]
                .strip_prefix(' ')
                .ok_or("gap needs a detail")?;
            let detail = if gap_kind == "unbalanced" {
                canonical_set(detail)?
            } else {
                detail.to_string()
            };
            format!("gap {bx} : {gap_kind} {detail}")
        }
    };
    Ok(Line { only, kind, fact })
}

fn split_colon(s: &str) -> Result<(&str, &str), String> {
    s.split_once(" : ")
        .ok_or_else(|| format!("missing ` : ` in `{s}`"))
}

fn split_sets(s: &str) -> Result<(&str, &str), String> {
    // The given set never contains " -> " outside braces, so split at the first one after it closes.
    let end = set_end(s)?;
    let rest = s[end..]
        .strip_prefix(" -> ")
        .ok_or_else(|| format!("missing ` -> ` between sets in `{s}`"))?;
    Ok((&s[..end], rest))
}

fn set_end(s: &str) -> Result<usize, String> {
    if s.starts_with(EMPTY_SET) {
        return Ok(EMPTY_SET.len());
    }
    if !s.starts_with('{') {
        return Err(format!("expected a set in `{s}`"));
    }
    let mut in_quote = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => in_quote = !in_quote,
            '}' if !in_quote => return Ok(i + 1),
            _ => {}
        }
    }
    Err(format!("unclosed set in `{s}`"))
}

/// Reads the set at the start of `s`: its items (none for `∅`) and the text after it.
pub fn split_set(s: &str) -> Option<(Vec<String>, &str)> {
    let end = set_end(s).ok()?;
    let set = &s[..end];
    let it = if set == EMPTY_SET {
        Vec::new()
    } else {
        items(&set[1..set.len() - 1])
            .into_iter()
            .map(String::from)
            .collect()
    };
    Some((it, &s[end..]))
}

/// Splits set items on ", " outside double quotes.
fn items(inner: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quote = false;
    let mut start = 0;
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_quote = !in_quote,
            b',' if !in_quote && bytes.get(i + 1) == Some(&b' ') => {
                out.push(&inner[start..i]);
                start = i + 2;
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&inner[start..]);
    out
}

/// A set in canonical form: `∅`, or items sorted by code point.
pub fn canonical_set(s: &str) -> Result<String, String> {
    if s == EMPTY_SET {
        return Ok(s.to_string());
    }
    if set_end(s)? != s.len() {
        return Err(format!("trailing text after set `{s}`"));
    }
    let inner = &s[1..s.len() - 1];
    if inner.is_empty() {
        return Err(format!("write an empty set as {EMPTY_SET}, not {{}}"));
    }
    let mut it = items(inner);
    for item in &it {
        nonempty(item, "set item")?;
        if item.starts_with(' ') || item.ends_with(' ') {
            return Err(format!("stray space in set item `{item}`"));
        }
    }
    it.sort_unstable();
    Ok(format!("{{{}}}", it.join(", ")))
}

/// `from` sets also accept `*` (matches any set; used by acceptance checks).
fn canonical_from(s: &str) -> Result<String, String> {
    if s == "*" {
        Ok(s.to_string())
    } else {
        canonical_set(s)
    }
}

fn word(s: &str, what: &str) -> Result<(), String> {
    if s.is_empty() || s.contains(' ') {
        Err(format!("{what} `{s}` must be one word"))
    } else {
        Ok(())
    }
}

fn nonempty(s: &str, what: &str) -> Result<(), String> {
    if s.is_empty() {
        Err(format!("empty {what}"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_sort_by_code_point() {
        assert_eq!(
            canonical_set("{name, email, phone?}").unwrap(),
            "{email, name, phone?}"
        );
        assert_eq!(canonical_set("{doc, \"png\"}").unwrap(), "{\"png\", doc}");
        assert_eq!(canonical_set("\u{2205}").unwrap(), "\u{2205}");
        assert!(canonical_set("{}").is_err());
    }

    #[test]
    fn quoted_commas_stay_in_one_item() {
        assert_eq!(canonical_set("{z, \"a, b\"}").unwrap(), "{\"a, b\", z}");
    }

    #[test]
    fn lines_sort_by_kind_then_text_ignoring_prefix() {
        let t = Trace::parse(
            "tier1: gap a.ts#f : unresolved-call g a.ts:1\n\
             exchange b.ts#f -> c.ts#g : {x} -> \u{2205}\n\
             tier2: exchange a.ts#f -> b.ts#g : {x} -> \u{2205}\n\
             actor Host : entry a.ts#f\n",
        )
        .unwrap()
        .canonical();
        let kinds: Vec<_> = t.lines.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [Kind::Actor, Kind::Exchange, Kind::Exchange, Kind::Gap]
        );
        assert_eq!(t.lines[1].only, Some(Tier::Two));
    }

    #[test]
    fn rejects_malformed_lines() {
        for bad in [
            "exchange a -> b : {x}",
            "annotate a : writes {x}",
            "annotate a : updates {x}",
            "annotate a : reads {x} from {y}",
            "gap a : oops detail",
            "part x from y",
            "trade a -> b : {x} -> {y}",
        ] {
            assert!(Trace::parse(bad).is_err(), "accepted `{bad}`");
        }
    }

    #[test]
    fn tiers_split_and_merge_round_trip() {
        let golden = Trace::parse(
            "actor Host : entry a.ts#f\n\
             tier2: exchange a.ts#f -> b.ts#g : {x} -> \u{2205}\n\
             tier1: gap a.ts#f : unresolved-call g a.ts:2\n",
        )
        .unwrap()
        .canonical();
        let t1 = golden.for_tier(Tier::One);
        let t2 = golden.for_tier(Tier::Two);
        assert_eq!(t1.lines.len(), 2);
        assert_eq!(t2.lines.len(), 2);
        assert_eq!(Trace::merge_tiers(&t1, &t2), golden);
    }
}
