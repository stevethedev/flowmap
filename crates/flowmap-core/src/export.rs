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

fn fmt_set(items: &[String], max: usize) -> String {
    if items.is_empty() {
        return "∅".into();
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
    out.push_str(r##"<defs><marker id="arrow" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="#7a7a7a"/></marker></defs>
<rect x="-100000" y="-100000" width="200000" height="200000" fill="#ffffff"/>
"##);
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
        let (x, y, w, h) = (num(p.x), num(p.y), num(p.w), num(p.h));
        writeln!(out, r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="none" stroke="#d9d9d9" stroke-width="1.5"/>"##)?;
        writeln!(
            out,
            r##"<text x="{}" y="{}" fill="#666666" font-weight="700">{}</text>"##,
            num(p.x + 16.0),
            num(p.y + 26.0),
            xml(&b.label)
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
                r##"<path d="{d}" fill="none" stroke="#7a7a7a" stroke-width="1.4" stroke-linejoin="round"{dash} marker-end="url(#arrow)"/>"##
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
                r##"<path d="M{} {} C{} {} {} {} {} {}" fill="none" stroke="#7a7a7a" stroke-width="1.4"{dash} marker-end="url(#arrow)"/>"##,
                num(sx),
                num(sy),
                num(sx + bend),
                num(sy),
                num(tx - bend),
                num(ty),
                num(tx),
                num(ty)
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
                let w = longest.mul_add(6.7, 14.0).min(300.0);
                Rect { x: mx - w / 2.0, y: my - h / 2.0, w, h }
            }
        };
        cards.push((card, rows));
    }
    for b in v.boxes.iter().filter(|b| !b.open) {
        let Some(p) = at.get(b.id.as_str()) else {
            continue;
        };
        let (x, y, w, h) = (num(p.x), num(p.y), num(p.w), num(p.h));
        let gap = v.gaps.iter().any(|g| g.box_id == b.id);
        let stroke = if gap { "#e4002b" } else { "#111111" };
        match b.kind {
            BoxKind::Actor => {
                writeln!(out, r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#111111"/>"##)?;
            }
            BoxKind::Function => {
                writeln!(
                    out,
                    r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="12" fill="#ffffff" stroke="{stroke}" stroke-width="1.5"/>"##
                )?;
            }
            BoxKind::Store => {
                writeln!(out, r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#f1f1f1"/>"##)?;
                writeln!(
                    out,
                    r#"<path d="M{} {y} H{x} V{} H{}" fill="none" stroke="{stroke}" stroke-width="1.5"/>"#,
                    num(p.x + p.w),
                    num(p.y + p.h),
                    num(p.x + p.w)
                )?;
            }
            _ => {
                writeln!(out, r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#ffffff" stroke="{stroke}" stroke-width="1.5"/>"##)?;
            }
        }
        let ink = if b.kind == BoxKind::Actor { "#ffffff" } else { "#111111" };
        let room = p.w - 28.0;
        let mut ty = p.y + 30.0;
        writeln!(
            out,
            r#"<text x="{}" y="{}" fill="{ink}" font-weight="700">{}</text>"#,
            num(p.x + 14.0),
            num(ty),
            xml(&fit(&b.label, room, 7.6))
        )?;
        if matches!(b.kind, BoxKind::System | BoxKind::Folder | BoxKind::File) {
            ty += 18.0;
            let unit = if b.functions == 1 { "function" } else { "functions" };
            writeln!(
                out,
                r##"<text x="{}" y="{}" fill="#666666" font-size="12">{} {unit}</text>"##,
                num(p.x + 14.0),
                num(ty),
                b.functions
            )?;
        }
        let (notes, more) = shown_notes(v, &b.id);
        for n in notes {
            ty += 18.0;
            writeln!(
                out,
                r#"<text x="{}" y="{}" fill="{ink}" font-family="ui-monospace, Menlo, Consolas, monospace" font-size="11.5">{}</text>"#,
                num(p.x + 14.0),
                num(ty),
                xml(&fit(&note_text(n), room, 7.0))
            )?;
        }
        if more > 0 {
            ty += 18.0;
            writeln!(out, r##"<text x="{}" y="{}" fill="#666666" font-size="12">+{more} more</text>"##, num(p.x + 14.0), num(ty))?;
        }
    }
    // Cards last, over the lines, as the app draws them.
    for (c, rows) in cards {
        writeln!(
            out,
            r##"<rect x="{}" y="{}" width="{}" height="{}" rx="4" fill="#ffffff" stroke="#d9d9d9"/>"##,
            num(c.x),
            num(c.y),
            num(c.w),
            num(c.h)
        )?;
        let mut top = c.y + 1.0;
        for (n, row) in rows.iter().enumerate() {
            if n > 0 {
                writeln!(out, r##"<path d="M{} {} H{}" stroke="#d9d9d9"/>"##, num(c.x), num(top), num(c.x + c.w))?;
                top += 1.0;
            }
            for (i, t) in (0_u32..).zip(row) {
                let fill = if i == 2 { "#666666" } else { "#111111" };
                writeln!(
                    out,
                    r#"<text x="{}" y="{}" fill="{fill}" font-family="ui-monospace, Menlo, Consolas, monospace" font-size="11">{}</text>"#,
                    num(c.x + 7.0),
                    num(f64::from(i).mul_add(14.0, top + 14.0)),
                    xml(&fit(t, (c.w - 14.0).max(28.0), 6.7))
                )?;
            }
            #[expect(clippy::cast_precision_loss, reason = "a row has at most three lines")]
            let h = (row.len() as f64).mul_add(14.0, 6.0);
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
}
