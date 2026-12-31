//! Exports of one view (design: Notation and export): Mermaid, Markdown with a Mermaid
//! block, SVG and JSON. Exports apply to a view, never the whole graph.
//!
//! Names come from the analyzed code, which is untrusted, so every format escapes them:
//! Mermaid gets no `click` or links and its node ids are generated, and the SVG has no
//! script, no `foreignObject` and no links.

use crate::view::{BoxKind, Exchange, Note, View, VisibleBox};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write};

/// At most this many annotations per box, as the diagram draws them.
const MAX_NOTES: usize = 4;

/// Nothing, in a set's place.
const EMPTY: &str = "∅";

fn fmt_set(items: &[String], max: usize) -> String {
    if items.is_empty() {
        return EMPTY.into();
    }
    let shown: Vec<&str> = items.iter().take(max).map(String::as_str).collect();
    let more = items.len() - shown.len();
    if more > 0 { format!("{{{}, +{more}}}", shown.join(", ")) } else { format!("{{{}}}", shown.join(", ")) }
}

fn note_text(n: &Note) -> String {
    let verb = match n.verb {
        crate::view::Verb::Reads => "reads",
        crate::view::Verb::Creates => "creates",
        crate::view::Verb::Updates => "updates",
        crate::view::Verb::Delivers => "delivers",
    };
    let base = format!("{verb} {}", fmt_set(&n.data, 3));
    if n.from.is_empty() { base } else { format!("{base} from {}", fmt_set(&n.from, 3)) }
}

/// The annotations a box shows: deliveries first, then updates, creations, reads.
fn shown_notes<'v>(v: &'v View, id: &str) -> (Vec<&'v Note>, usize) {
    use crate::view::Verb::{Creates, Delivers, Reads, Updates};
    let rank = |n: &Note| match n.verb {
        Delivers => 0,
        Updates => 1,
        Creates => 2,
        Reads => 3,
    };
    let mut notes: Vec<&Note> = v.notes.iter().filter(|n| n.box_id == id).collect();
    notes.sort_by_key(|n| rank(n));
    let more = notes.len().saturating_sub(MAX_NOTES);
    notes.truncate(MAX_NOTES);
    (notes, more)
}

fn exchange_label(x: &Exchange) -> Result<String, fmt::Error> {
    let mut s = format!("Exchange {} For {}", fmt_set(&x.given, 3), fmt_set(&x.got, 3));
    if let Some(w) = &x.when {
        let w: String = w.chars().take(40).collect();
        write!(s, " when {w}")?;
    }
    Ok(s)
}

// ----- Mermaid -----

/// Text safe inside a quoted Mermaid label: entity codes for the quote, Mermaid's entity
/// sign and anything HTML could read as markup, and one line. Brackets and braces are
/// plain text inside quotes.
fn mermaid_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '#' => out.push_str("#35;"),
            '"' => out.push_str("#quot;"),
            '<' => out.push_str("#lt;"),
            '>' => out.push_str("#gt;"),
            '&' => out.push_str("#amp;"),
            '|' => out.push_str("#124;"),
            '`' => out.push_str("#96;"),
            ';' => out.push_str("#59;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The view as a Mermaid flowchart. Open boxes are subgraphs; actors are rectangles,
/// functions rounded, stores cylinders; conditional exchanges are dotted.
///
/// # Errors
///
/// `fmt::Error` from writing the text, which writing to a `String` never gives.
pub fn mermaid(v: &View) -> Result<String, fmt::Error> {
    fn node(
        out: &mut String,
        v: &View,
        ids: &BTreeMap<&str, String>,
        kids: &BTreeMap<Option<&str>, Vec<&VisibleBox>>,
        b: &VisibleBox,
        depth: usize,
    ) -> fmt::Result {
        let pad = "  ".repeat(depth + 1);
        let id = &ids[b.id.as_str()];
        if b.open {
            writeln!(out, "{pad}subgraph {id}[\"{}\"]", mermaid_text(&b.label))?;
            for k in kids.get(&Some(b.id.as_str())).into_iter().flatten() {
                node(out, v, ids, kids, k, depth + 1)?;
            }
            writeln!(out, "{pad}end")?;
            return Ok(());
        }
        let mut label = mermaid_text(&b.label);
        let (notes, more) = shown_notes(v, &b.id);
        for n in notes {
            label.push_str("<br/>");
            label.push_str(&mermaid_text(&note_text(n)));
        }
        if more > 0 {
            write!(label, "<br/>+{more} more")?;
        }
        let (l, r) = match b.kind {
            BoxKind::Function => ("(", ")"),
            BoxKind::Store => ("[(", ")]"),
            _ => ("[", "]"),
        };
        writeln!(out, "{pad}{id}{l}\"{label}\"{r}")
    }
    let ids: BTreeMap<&str, String> = v.boxes.iter().enumerate().map(|(i, b)| (b.id.as_str(), format!("n{i}"))).collect();
    let mut kids: BTreeMap<Option<&str>, Vec<&VisibleBox>> = BTreeMap::new();
    for b in &v.boxes {
        kids.entry(b.parent.as_deref()).or_default().push(b);
    }
    let mut out = String::from("flowchart LR\n");
    for b in kids.get(&None).into_iter().flatten() {
        node(&mut out, v, &ids, &kids, b, 0)?;
    }
    for x in &v.exchanges {
        let (Some(a), Some(b)) = (ids.get(x.asker.as_str()), ids.get(x.answerer.as_str())) else {
            continue;
        };
        let arrow = if x.when.is_some() { "-.->" } else { "-->" };
        writeln!(out, "  {a} {arrow}|\"{}\"| {b}", mermaid_text(&exchange_label(x)?))?;
    }
    Ok(out)
}

/// A Markdown page holding the view as a Mermaid block, for docs kept current in CI.
///
/// # Errors
///
/// `fmt::Error` from writing the text, which writing to a `String` never gives.
pub fn markdown(v: &View, title: &str) -> Result<String, fmt::Error> {
    Ok(format!(
        "# {}\n\nGenerated by Flowmap from the code; do not edit by hand.\n\n```mermaid\n{}```\n",
        title.replace(['\n', '\r'], " ").replace('`', "'"),
        mermaid(v)?
    ))
}

#[must_use]
pub fn json(v: &View) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

// ----- SVG -----

/// Where the webview drew a box, in absolute diagram coordinates.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Placed {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A point on a line, in absolute diagram coordinates.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A card's top-left corner and size, in absolute diagram coordinates.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// One line as the webview drew it: the exchanges between one asker and one answerer (by
/// id, in the card's row order), the way it runs, and where its card sits.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Line {
    pub exchanges: Vec<usize>,
    pub points: Vec<Point>,
    pub card: Option<Rect>,
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

/// `text` cut to what fits `width` at `per` pixels a character, with an ellipsis.
fn fit(text: &str, width: f64, per: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a label's width over a character's: positive and a few hundred at most"
    )]
    let max = ((width / per).floor() as usize).max(4);
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let cut: String = text.chars().take(max - 1).collect();
        format!("{cut}…")
    }
}

fn num(f: f64) -> String {
    if f.is_finite() { format!("{f:.1}") } else { "0".into() }
}

/// The SVG's colours: the webview's light theme (`ui/src/styles/tokens.css`), so an export
/// reads like the diagram it came from.
mod ink {
    pub(super) const BG: &str = "#ffffff";
    pub(super) const INK: &str = "#14171c";
    pub(super) const MUTE: &str = "#5c636e";
    pub(super) const SOFT: &str = "#f3f4f6";
    pub(super) const LINE: &str = "#dfe2e6";
    pub(super) const EDGE: &str = "#7c838e";
    pub(super) const PROCESS: &str = "#0f766e";
    pub(super) const PROCESS_TINT: &str = "#e7f3f1";
    pub(super) const STORE: &str = "#86367e";
    pub(super) const STORE_TINT: &str = "#f7edf5";
    pub(super) const ACTOR: &str = "#3a4766";
    pub(super) const ON_ACTOR: &str = "#ffffff";
    pub(super) const RED: &str = "#c8102e";
}

const MONO: &str = "ui-monospace, Menlo, Consolas, monospace";

/// A closed box's head, as `.box-head` in diagram.css draws it: 36px, its title centred.
const HEAD: f64 = 36.0;

/// Where a closed box's text goes once its shape is drawn: its left edge, the top of its
/// head, and the width left for text. The shapes are those of diagram.css ("Shapes").
struct Inside {
    x: f64,
    top: f64,
    room: f64,
}

/// Draws a closed box's kind shape in `p`, its outline red when it has a gap.
#[expect(clippy::too_many_lines, reason = "one arm per kind, each the SVG of one shape")]
#[expect(clippy::many_single_char_names, reason = "x, y, w and h are coordinates and sizes, as in the drawing")]
fn shape(out: &mut String, kind: BoxKind, p: &Placed, gap: bool) -> Result<Inside, fmt::Error> {
    let (x, y, w, h) = (p.x, p.y, p.w, p.h);
    let (nx, ny, nw, nh) = (num(x), num(y), num(w), num(h));
    let line = |normal: &'static str| if gap { ink::RED } else { normal };
    // Text sits 14px in from the sides (28 for both).
    let pad = 14.0;
    let plain = Inside { x: x + pad, top: y, room: w - 28.0 };
    match kind {
        // A rounded rectangle with a teal title band.
        BoxKind::Function => {
            let s = line(ink::PROCESS);
            writeln!(
                out,
                r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" rx="10" fill="{}" stroke="{s}" stroke-width="1.5"/>"#,
                ink::BG
            )?;
            writeln!(
                out,
                r#"<path d="M{nx} {} V{} Q{nx} {ny} {} {ny} H{} Q{} {ny} {} {} V{} Z" fill="{}"/>"#,
                num(y + HEAD),
                num(y + 10.0),
                num(x + 10.0),
                num(x + w - 10.0),
                num(x + w),
                num(x + w),
                num(y + 10.0),
                num(y + HEAD),
                ink::PROCESS_TINT
            )?;
            writeln!(out, r#"<path d="M{nx} {} H{}" stroke="{s}"/>"#, num(y + HEAD), num(x + w))?;
            Ok(plain)
        }
        // A stadium.
        BoxKind::UseCase => {
            writeln!(
                out,
                r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" rx="{}" fill="{}" stroke="{}" stroke-width="2"/>"#,
                num(h / 2.0),
                ink::BG,
                line(ink::PROCESS)
            )?;
            Ok(Inside { x: x + 24.0, top: y, room: w - 48.0 })
        }
        // Open on the right, with a compartment on the left.
        BoxKind::Store => {
            let s = line(ink::STORE);
            writeln!(out, r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" fill="{}"/>"#, ink::STORE_TINT)?;
            writeln!(
                out,
                r#"<path d="M{} {ny} H{nx} V{} H{}" fill="none" stroke="{s}" stroke-width="1.5"/>"#,
                num(x + w),
                num(y + h),
                num(x + w)
            )?;
            writeln!(out, r#"<path d="M{} {ny} V{}" stroke="{s}" stroke-width="1.5"/>"#, num(x + 26.0), num(y + h))?;
            Ok(Inside { x: x + 26.0 + pad, top: y, room: w - 54.0 })
        }
        // A solid square with a second edge set off behind it, 4px down and right.
        BoxKind::Actor => {
            writeln!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="2" fill="none" stroke="{}" stroke-width="1.5"/>"#,
                num(x + 4.0),
                num(y + 4.0),
                num(w - 4.0),
                num(h - 4.0),
                line(ink::ACTOR)
            )?;
            writeln!(out, r#"<rect x="{nx}" y="{ny}" width="{}" height="{}" rx="2" fill="{}"/>"#, num(w - 4.0), num(h - 4.0), ink::ACTOR)?;
            Ok(Inside { x: x + pad, top: y, room: w - 32.0 })
        }
        // A tab over its body.
        BoxKind::Folder => {
            let s = line(ink::EDGE);
            writeln!(out, r#"<rect x="{nx}" y="{ny}" width="56" height="12" rx="4" fill="{}" stroke="{s}" stroke-width="1.5"/>"#, ink::BG)?;
            writeln!(
                out,
                r#"<rect x="{nx}" y="{}" width="{nw}" height="{}" rx="4" fill="{}" stroke="{s}" stroke-width="1.5"/>"#,
                num(y + 6.0),
                num(h - 6.0),
                ink::BG
            )?;
            Ok(Inside { top: y + 6.0, ..plain })
        }
        // Its top right corner folded down.
        BoxKind::File => {
            let s = line(ink::EDGE);
            writeln!(
                out,
                r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" rx="4" fill="{}" stroke="{s}" stroke-width="1.5"/>"#,
                ink::BG
            )?;
            let (fx, fy) = (x + w - 14.0, y + 14.0);
            writeln!(out, r#"<path d="M{} {ny} H{} V{} Z" fill="{}"/>"#, num(fx), num(x + w + 1.0), num(fy), ink::BG)?;
            writeln!(
                out,
                r#"<path d="M{} {ny} L{} {} H{} Z" fill="{}" stroke="{s}" stroke-width="1.5"/>"#,
                num(fx),
                num(x + w),
                num(fy),
                num(fx),
                ink::SOFT
            )?;
            Ok(plain)
        }
        // A dashed border: a person named it, the code did not (Rule 10.6).
        BoxKind::Group => {
            writeln!(
                out,
                r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" rx="8" fill="{}" stroke="{}" stroke-width="1.5" stroke-dasharray="4 3"/>"#,
                ink::BG,
                line(ink::EDGE)
            )?;
            Ok(plain)
        }
        // A heavier border.
        BoxKind::System => {
            writeln!(
                out,
                r#"<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" rx="4" fill="{}" stroke="{}" stroke-width="2.5"/>"#,
                ink::BG,
                line(ink::INK)
            )?;
            Ok(plain)
        }
    }
}

/// One line of a card: its keyword (`Exchange`, `For`) muted, its data in ink, ∅ muted.
fn card_line(out: &mut String, x: f64, y: f64, text: &str) -> fmt::Result {
    let (kw, rest) = text.split_once(' ').unwrap_or(("", text));
    let data = if rest == EMPTY { ink::MUTE } else { ink::INK };
    writeln!(
        out,
        r#"<text x="{}" y="{}" font-family="{MONO}" font-size="11"><tspan fill="{}">{}</tspan> <tspan fill="{data}">{}</tspan></text>"#,
        num(x),
        num(y),
        ink::MUTE,
        xml(kw),
        xml(rest)
    )
}

/// The view as the webview laid it out, as text with no fonts embedded.
///
/// Boxes are where it drew them, and each line runs along its route with its card of
/// exchanges where the webview placed it. An exchange on no line draws as a curve from
/// asker to answerer.
///
/// # Errors
///
/// `fmt::Error` from writing the text, which writing to a `String` never gives.
#[expect(clippy::too_many_lines, reason = "draws the SVG's parts in paint order: frame, lines, boxes, labels")]
#[expect(clippy::many_single_char_names, reason = "x, y, w and h are coordinates and sizes, as in the drawing")]
pub fn svg(v: &View, boxes: &[Placed], lines: &[Line]) -> Result<String, fmt::Error> {
    let at: BTreeMap<&str, &Placed> = boxes.iter().map(|p| (p.id.as_str(), p)).collect();
    let by_id: BTreeMap<usize, &Exchange> = v.exchanges.iter().map(|x| (x.id, x)).collect();
    let drawn: BTreeSet<usize> = lines.iter().flat_map(|l| l.exchanges.iter().copied()).collect();
    let alone: Vec<Line> = v
        .exchanges
        .iter()
        .filter(|x| !drawn.contains(&x.id))
        .map(|x| Line { exchanges: vec![x.id], points: Vec::new(), card: None })
        .collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in at.values() {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x + p.w);
        y1 = y1.max(p.y + p.h);
    }
    for l in lines {
        for p in l.points.iter().filter(|p| p.x.is_finite() && p.y.is_finite()) {
            x0 = x0.min(p.x);
            x1 = x1.max(p.x);
            y0 = y0.min(p.y);
            y1 = y1.max(p.y);
        }
        if let Some(c) = l.card.filter(|c| [c.x, c.y, c.w, c.h].iter().all(|n| n.is_finite())) {
            x0 = x0.min(c.x);
            x1 = x1.max(c.x + c.w);
            y0 = y0.min(c.y);
            y1 = y1.max(c.y + c.h);
        }
    }
    if x0 > x1 {
        (x0, y0, x1, y1) = (0.0, 0.0, 100.0, 100.0);
    }
    let pad = 24.0;
    let (vx, vy, vw, vh) = (x0 - pad, y0 - pad, 2.0_f64.mul_add(pad, x1 - x0), 2.0_f64.mul_add(pad, y1 - y0));
    let mut out = String::new();
    writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="{}" height="{}" font-family="-apple-system, 'Segoe UI', system-ui, sans-serif" font-size="13">"#,
        num(vx),
        num(vy),
        num(vw),
        num(vh),
        num(vw),
        num(vh)
    )?;
    writeln!(
        out,
        r#"<defs><marker id="arrow" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{}"/></marker></defs>"#,
        ink::EDGE
    )?;
    writeln!(out, r#"<rect x="-100000" y="-100000" width="200000" height="200000" fill="{}"/>"#, ink::BG)?;
    // Open boxes first, outermost first, so what is inside draws on top.
    let depth = |b: &VisibleBox| {
        let mut d = 0;
        let mut p = b.parent.as_deref();
        while let Some(id) = p {
            d += 1;
            p = v.boxes.iter().find(|x| x.id == id).and_then(|x| x.parent.as_deref());
        }
        d
    };
    // As the app draws: open boxes, then lines, then the boxes the lines join, then labels.
    let mut open: Vec<&VisibleBox> = v.boxes.iter().filter(|b| b.open).collect();
    open.sort_by_key(|b| depth(b));
    for b in open {
        let Some(p) = at.get(b.id.as_str()) else {
            continue;
        };
        // A quiet frame, its title in a tab at the top left; a group's dashed.
        let (x, y, w, h) = (num(p.x), num(p.y), num(p.w), num(p.h));
        let dash = if b.kind == BoxKind::Group { r#" stroke-dasharray="4 3""# } else { "" };
        writeln!(out, r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="none" stroke="{}"{dash}/>"#, ink::EDGE)?;
        let label = fit(&b.label, p.w - 20.0, 7.6);
        #[expect(clippy::cast_precision_loss, reason = "a label's length: a few hundred at most")]
        let tab = (label.chars().count() as f64).mul_add(7.6, 20.0).min(p.w);
        writeln!(
            out,
            r#"<path d="M{x} {} V{} Q{x} {y} {} {y} H{} V{} Q{} {} {} {} Z" fill="{}"/>"#,
            num(p.y + 30.0),
            num(p.y + 8.0),
            num(p.x + 8.0),
            num(p.x + tab),
            num(p.y + 24.0),
            num(p.x + tab),
            num(p.y + 30.0),
            num(p.x + tab - 6.0),
            num(p.y + 30.0),
            ink::SOFT
        )?;
        writeln!(
            out,
            r#"<text x="{}" y="{}" fill="{}" font-weight="500">{}</text>"#,
            num(p.x + 10.0),
            num(p.y + 20.0),
            ink::INK,
            xml(&label)
        )?;
    }
    // Each line along its route, or a curve end to end; its card's rows, to draw after the boxes.
    let mut cards: Vec<(Rect, Vec<Vec<String>>)> = Vec::new();
    for l in lines.iter().chain(&alone) {
        let xs: Vec<&Exchange> = l.exchanges.iter().filter_map(|id| by_id.get(id).copied()).collect();
        let Some(first) = xs.first() else {
            continue;
        };
        // Dashed only when every exchange on it is conditional (Rule 8.6).
        let dash = if xs.iter().all(|x| x.when.is_some()) { r#" stroke-dasharray="6 4""# } else { "" };
        let route: Vec<Point> = l.points.iter().copied().filter(|p| p.x.is_finite() && p.y.is_finite()).collect();
        let (mx, my) = if let [start, .., end] = route.as_slice() {
            let mut d = format!("M{} {}", num(start.x), num(start.y));
            for p in route.iter().skip(1) {
                write!(d, " L{} {}", num(p.x), num(p.y))?;
            }
            writeln!(
                out,
                r#"<path d="{d}" fill="none" stroke="{}" stroke-width="1.4" stroke-linejoin="round"{dash} marker-end="url(#arrow)"/>"#,
                ink::EDGE
            )?;
            (f64::midpoint(start.x, end.x), f64::midpoint(start.y, end.y))
        } else {
            let (Some(s), Some(t)) = (at.get(first.asker.as_str()), at.get(first.answerer.as_str())) else {
                continue;
            };
            let (sx, sy, tx, ty) = (s.x + s.w, s.y + s.h / 2.0, t.x, t.y + t.h / 2.0);
            let bend = ((tx - sx).abs() / 2.0).max(40.0);
            writeln!(
                out,
                r#"<path d="M{} {} C{} {} {} {} {} {}" fill="none" stroke="{}" stroke-width="1.4"{dash} marker-end="url(#arrow)"/>"#,
                num(sx),
                num(sy),
                num(sx + bend),
                num(sy),
                num(tx - bend),
                num(ty),
                num(tx),
                num(ty),
                ink::EDGE
            )?;
            (f64::midpoint(sx, tx), f64::midpoint(sy, ty))
        };
        let rows: Vec<Vec<String>> = xs
            .iter()
            .map(|x| {
                let mut r = vec![format!("Exchange {}", fmt_set(&x.given, 3)), format!("For {}", fmt_set(&x.got, 3))];
                if let Some(w) = &x.when {
                    r.push(fit(&format!("when {w}"), 300.0, 6.6));
                }
                r
            })
            .collect();
        let card = match l.card {
            Some(c) if [c.x, c.y, c.w, c.h].iter().all(|n| n.is_finite()) => c,
            _ => {
                #[expect(clippy::cast_precision_loss, reason = "a card's lines and their length: a few dozen at most")]
                let (longest, count) = (
                    rows.iter().flatten().map(|t| t.chars().count()).max().unwrap_or(0) as f64,
                    rows.iter().map(Vec::len).sum::<usize>() as f64,
                );
                #[expect(clippy::cast_precision_loss, reason = "a card has a few rows")]
                let h = count.mul_add(14.0, 6.0 * rows.len() as f64) + 2.0;
                // The row's mark, its padding and the border: 2 + 12 + 2.
                let w = longest.mul_add(6.7, 16.0).min(300.0);
                Rect { x: mx - w / 2.0, y: my - h / 2.0, w, h }
            }
        };
        cards.push((card, rows));
    }
    for b in v.boxes.iter().filter(|b| !b.open) {
        let Some(p) = at.get(b.id.as_str()) else {
            continue;
        };
        let gap = v.gaps.iter().any(|g| g.box_id == b.id);
        let inside = shape(&mut out, b.kind, p, gap)?;
        let (title, weight) = if b.kind == BoxKind::Actor { (ink::ON_ACTOR, 600) } else { (ink::INK, 500) };
        writeln!(
            out,
            r#"<text x="{}" y="{}" fill="{title}" font-weight="{weight}">{}</text>"#,
            num(inside.x),
            num(inside.top + 23.0),
            xml(&fit(&b.label, inside.room, 7.6))
        )?;
        // Rows of 18px under the head, each on its baseline 13px down.
        let mut ty = inside.top + HEAD + 13.0 - 18.0;
        if b.kind == BoxKind::UseCase {
            ty += 18.0;
            writeln!(
                out,
                r#"<text x="{}" y="{}" fill="{}" font-size="12">{}</text>"#,
                num(inside.x),
                num(ty),
                ink::MUTE,
                fit("use case · open to see its diagram", inside.room, 6.6)
            )?;
        }
        if matches!(b.kind, BoxKind::System | BoxKind::Folder | BoxKind::File) {
            ty += 18.0;
            let unit = if b.functions == 1 { "function" } else { "functions" };
            writeln!(
                out,
                r#"<text x="{}" y="{}" fill="{}" font-size="12">{} {unit}</text>"#,
                num(inside.x),
                num(ty),
                ink::MUTE,
                b.functions
            )?;
        }
        let (notes, more) = shown_notes(v, &b.id);
        for n in notes {
            ty += 18.0;
            writeln!(
                out,
                r#"<text x="{}" y="{}" fill="{}" font-family="{MONO}" font-size="12">{}</text>"#,
                num(inside.x),
                num(ty),
                ink::INK,
                xml(&fit(&note_text(n), inside.room, 7.3))
            )?;
        }
        if more > 0 {
            ty += 18.0;
            writeln!(out, r#"<text x="{}" y="{}" fill="{}" font-size="12">+{more} more</text>"#, num(inside.x), num(ty), ink::MUTE)?;
        }
    }
    // Cards last, over the lines, as the app draws them.
    for (c, rows) in cards {
        writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="4" fill="{}" stroke="{}"/>"#,
            num(c.x),
            num(c.y),
            num(c.w),
            num(c.h),
            ink::BG,
            ink::LINE
        )?;
        let mut top = c.y + 1.0;
        for (n, row) in rows.iter().enumerate() {
            if n > 0 {
                writeln!(out, r#"<path d="M{} {} H{}" stroke="{}"/>"#, num(c.x), num(top), num(c.x + c.w), ink::LINE)?;
                top += 1.0;
            }
            #[expect(clippy::cast_precision_loss, reason = "a row has at most three lines")]
            let h = (row.len() as f64).mul_add(14.0, 6.0);
            // A conditional exchange's row has a dashed mark at its left.
            if row.len() > 2 {
                writeln!(
                    out,
                    r#"<path d="M{} {} V{}" stroke="{}" stroke-width="2" stroke-dasharray="2 2"/>"#,
                    num(c.x + 2.0),
                    num(top),
                    num(top + h),
                    ink::EDGE
                )?;
            }
            let room = (c.w - 16.0).max(28.0);
            for (i, t) in (0_u32..).zip(row) {
                let y = f64::from(i).mul_add(14.0, top + 14.0);
                if i == 2 {
                    writeln!(
                        out,
                        r#"<text x="{}" y="{}" fill="{}" font-family="{MONO}" font-size="11" font-style="italic">{}</text>"#,
                        num(c.x + 9.0),
                        num(y),
                        ink::MUTE,
                        xml(&fit(t, room, 6.7))
                    )?;
                } else {
                    card_line(&mut out, c.x + 9.0, y, &fit(t, room, 6.7))?;
                }
            }
            top += h;
        }
    }
    out.push_str("</svg>\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{Exchange, Gap, Verb};

    /// Names an attacker could put in the analyzed code.
    const HOSTILE: [&str; 6] = [
        "\"]); click n0 href \"javascript:alert(1)\"",
        "</text><script>alert(1)</script>",
        "<foreignObject><iframe src=x></iframe></foreignObject>",
        "a\n  click n1 call evil()",
        "```\n<img src=x onerror=alert(1)>",
        "x|\"]-->n9[\"y",
    ];

    fn hostile_view() -> View {
        let boxes: Vec<VisibleBox> = HOSTILE
            .iter()
            .enumerate()
            .map(|(i, h)| VisibleBox {
                id: format!("f{i}.ts#{h}"),
                kind: if i % 2 == 0 { BoxKind::Function } else { BoxKind::Store },
                label: h.to_string(),
                parent: None,
                open: false,
                children: 0,
                functions: 1,
                note: None,
            })
            .collect();
        let exchanges = (1..boxes.len())
            .map(|i| Exchange {
                id: i,
                asker: boxes[0].id.clone(),
                answerer: boxes[i].id.clone(),
                given: vec![HOSTILE[i].to_owned()],
                got: vec![HOSTILE[(i + 1) % 6].to_owned()],
                when: Some(HOSTILE[i].to_owned()),
            })
            .collect();
        View {
            actors: vec![],
            notes: vec![Note {
                box_id: boxes[0].id.clone(),
                verb: Verb::Creates,
                data: HOSTILE.iter().map(ToString::to_string).collect(),
                from: vec![HOSTILE[1].to_owned()],
            }],
            gaps: vec![Gap { box_id: boxes[1].id.clone(), text: HOSTILE[2].to_owned() }],
            boxes,
            exchanges,
            parts: vec![],
            names: vec![],
            members: vec![],
        }
    }

    #[test]
    fn mermaid_escapes_hostile_names() {
        let m = mermaid(&hostile_view()).unwrap();
        // Every line is a node, an edge, a subgraph or the header: no directive slipped in.
        for line in m.lines().skip(1) {
            let t = line.trim_start();
            assert!(t.starts_with('n') || t == "end" || t.starts_with("subgraph"), "{line}");
            assert!(!t.starts_with("click"), "{line}");
        }
        for line in m.lines().skip(1).filter(|l| l.trim() != "end") {
            // Two quotes per line: the label's own, so no name closed it early.
            assert_eq!(line.matches('"').count(), 2, "{line}");
        }
        for bad in ["<script", "<img", "<foreignObject", "```", "\n  click"] {
            assert!(!m.contains(bad), "{bad} in {m}");
        }
        let md = markdown(&hostile_view(), "x\n```js").unwrap();
        assert_eq!(md.matches("```").count(), 2, "{md}");
    }

    #[test]
    fn svg_escapes_hostile_names() {
        let v = hostile_view();
        let boxes: Vec<Placed> =
            (0_u32..).zip(&v.boxes).map(|(i, b)| Placed { id: b.id.clone(), x: f64::from(i) * 200.0, y: 0.0, w: 180.0, h: 90.0 }).collect();
        let line = Line { exchanges: vec![1], points: vec![Point { x: 100.0, y: f64::NAN }, Point { x: 300.0, y: 20.0 }], card: None };
        let s = svg(&v, &boxes, &[line]).unwrap();
        for bad in ["<script", "<foreignObject", "<iframe", "<img", "href=", "NaN", "<a "] {
            assert!(!s.contains(bad), "{bad} in svg");
        }
        assert!(s.starts_with("<svg ") && s.ends_with("</svg>\n"));
    }

    #[test]
    fn svg_draws_a_line_along_its_route_with_a_row_per_exchange() {
        let v = hostile_view();
        let boxes: Vec<Placed> =
            (0_u32..).zip(&v.boxes).map(|(i, b)| Placed { id: b.id.clone(), x: f64::from(i) * 200.0, y: 0.0, w: 180.0, h: 90.0 }).collect();
        let line = Line {
            exchanges: vec![1, 2],
            points: vec![
                Point { x: 180.0, y: 45.0 },
                Point { x: 190.0, y: 45.0 },
                Point { x: 190.0, y: 120.0 },
                Point { x: 400.0, y: 120.0 },
            ],
            card: Some(Rect { x: 250.0, y: 100.0, w: 200.0, h: 90.0 }),
        };
        let s = svg(&v, &boxes, &[line]).unwrap();
        assert!(s.contains(r#"d="M180.0 45.0 L190.0 45.0 L190.0 120.0 L400.0 120.0""#), "the route: {s}");
        assert!(s.contains(r#"<rect x="250.0" y="100.0" width="200.0" height="90.0""#), "the card");
        // Two rows on the one card, with a rule between them.
        assert_eq!(s.matches(r#"<path d="M250.0 "#).count(), 1);
        // Exchanges 3 to 5 are on no line: each is still drawn, as its own curve.
        assert_eq!(s.matches("marker-end=").count(), 4);
        assert_eq!(s.matches(r#"stroke-linejoin="round""#).count(), 1);
    }

    /// One closed box of each kind side by side, the first with a gap, and one open box.
    fn every_kind() -> (View, Vec<Placed>) {
        let kinds = [
            BoxKind::Function,
            BoxKind::UseCase,
            BoxKind::Store,
            BoxKind::Actor,
            BoxKind::Folder,
            BoxKind::File,
            BoxKind::System,
            BoxKind::Group,
        ];
        let mut boxes: Vec<VisibleBox> = kinds
            .iter()
            .enumerate()
            .map(|(i, &kind)| VisibleBox {
                id: format!("b{i}"),
                kind,
                label: format!("box{i}"),
                parent: Some("open".into()),
                open: false,
                children: 0,
                functions: 1,
                note: None,
            })
            .collect();
        boxes.push(VisibleBox {
            id: "open".into(),
            kind: BoxKind::Folder,
            label: "src".into(),
            parent: None,
            open: true,
            children: 8,
            functions: 8,
            note: None,
        });
        let placed = (0_u32..)
            .zip(&boxes)
            .map(|(i, b)| {
                if b.open {
                    Placed { id: b.id.clone(), x: 0.0, y: 0.0, w: 1500.0, h: 200.0 }
                } else {
                    Placed { id: b.id.clone(), x: f64::from(i) * 200.0, y: 50.0, w: 180.0, h: 90.0 }
                }
            })
            .collect();
        let exchanges = vec![Exchange {
            id: 1,
            asker: "b0".into(),
            answerer: "b2".into(),
            given: vec!["id".into()],
            got: vec![],
            when: Some("ready".into()),
        }];
        let gaps = vec![Gap { box_id: "b0".into(), text: "g".into() }];
        (View { actors: vec![], notes: vec![], gaps, boxes, exchanges, parts: vec![], names: vec![], members: vec![] }, placed)
    }

    #[test]
    fn svg_draws_in_the_webviews_light_colours() {
        let (v, placed) = every_kind();
        let s = svg(&v, &placed, &[]).unwrap();
        // The palette before the design's tokens.
        for old in ["#e4002b", "#111111", "#f1f1f1", "#d9d9d9", "#7a7a7a", "#666666"] {
            assert!(!s.contains(old), "{old} in svg");
        }
        for token in [ink::PROCESS, ink::PROCESS_TINT, ink::STORE, ink::STORE_TINT, ink::ACTOR, ink::EDGE, ink::RED] {
            assert!(s.contains(token), "{token} not in svg");
        }
    }

    #[test]
    fn svg_draws_each_kind_as_its_shape() {
        let (v, placed) = every_kind();
        let s = svg(&v, &placed, &[]).unwrap();
        // The function (with a gap): a rounded box outlined red, its teal band 36px tall.
        assert!(s.contains(r##"<rect x="0.0" y="50.0" width="180.0" height="90.0" rx="10" fill="#ffffff" stroke="#c8102e""##), "{s}");
        assert!(s.contains(r#"<path d="M0.0 86.0 V60.0"#), "the band");
        // The use case: a stadium.
        assert!(s.contains(r#"<rect x="200.0" y="50.0" width="180.0" height="90.0" rx="45.0""#), "the stadium");
        // The store: its compartment 26px in.
        assert!(s.contains(r##"<path d="M426.0 50.0 V140.0" stroke="#86367e""##), "the compartment");
        // The actor: a square and its edge 4px down and right.
        assert!(s.contains(r##"<rect x="604.0" y="54.0" width="176.0" height="86.0" rx="2" fill="none" stroke="#3a4766""##), "the edge");
        // The folder: a tab over its body.
        assert!(s.contains(r#"<rect x="800.0" y="50.0" width="56" height="12""#), "the tab");
        // The file: a folded corner.
        assert!(s.contains(r#"<path d="M1166.0 50.0 L1180.0 64.0 H1166.0 Z""#), "the fold");
        // The system: a heavier border.
        assert!(s.contains(r#"stroke-width="2.5""#), "the system");
        // The group: a dashed border.
        assert!(s.contains(r##"<rect x="1400.0" y="50.0" width="180.0" height="90.0" rx="8" fill="#ffffff" stroke="#"##), "the group: {s}");
        assert_eq!(s.matches(r#"stroke-dasharray="4 3""#).count(), 1, "only the group is dashed");
        // The open box: a quiet frame, its title in a tab.
        assert!(s.contains(r#"<rect x="0.0" y="0.0" width="1500.0" height="200.0" rx="8" fill="none""#), "the frame");
        // An actor's title is on the actor's colour.
        assert!(s.contains(r##"fill="#ffffff" font-weight="600">box3</text>"##), "{s}");
    }

    #[test]
    fn svg_cards_mute_their_keywords_and_mark_a_condition() {
        let (v, placed) = every_kind();
        let s = svg(&v, &placed, &[]).unwrap();
        assert!(s.contains(r##"<tspan fill="#5c636e">Exchange</tspan> <tspan fill="#14171c">{id}</tspan>"##), "{s}");
        // Nothing is muted too.
        assert!(s.contains(r##"<tspan fill="#5c636e">For</tspan> <tspan fill="#5c636e">∅</tspan>"##), "{s}");
        assert!(s.contains(r#"font-style="italic">when ready</text>"#), "the condition");
        assert!(s.contains(r#"stroke-dasharray="2 2""#), "the condition's mark");
    }
}
