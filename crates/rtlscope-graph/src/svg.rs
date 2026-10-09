//! SVG output for a [`DiagramGeom`].
//!
//! Written as plain strings rather than through a library: the output is a few
//! shape kinds, and a dependency would buy nothing but a build.
//!
//! Every box and wire carries a `<title>`, which browsers show as a tooltip.
//! That is where the source location goes, so the SVG on its own answers "which
//! line is this?" without the GUI.
//!
//! Coordinates are rounded to one decimal so a golden test compares stable
//! text rather than floating-point noise.

use std::fmt::Write as _;

use rtlscope_ir::FileTable;

use crate::block::WireKind;
use crate::geom::{BoxKind, DiagramGeom, NodeBox, Rect, Side, Wire};
use crate::state::{EdgeShape, StateGeom};

#[derive(Debug, Clone, Copy, Default)]
pub struct SvgOptions {
    /// Clock and reset wires are hidden by default: drawing them puts a line
    /// from the clock to every flop, and the structure disappears behind them.
    pub show_clocks: bool,
}

pub fn render(geom: &DiagramGeom, files: &FileTable, options: &SvgOptions) -> String {
    let mut out = String::new();

    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11">"#,
        w = round(geom.width),
        h = round(geom.height)
    );
    let _ = writeln!(out, "<title>{}</title>", escape(&geom.module));
    let _ = writeln!(out, r##"<rect width="100%" height="100%" fill="#fbfcfd"/>"##);

    // Wires first, so a box is never drawn over by a line crossing it.
    let _ = writeln!(out, r#"<g fill="none" stroke-width="1.2">"#);
    for wire in &geom.wires {
        if !options.show_clocks && wire.kind != WireKind::Signal {
            continue;
        }
        write_wire(&mut out, wire, files);
    }
    let _ = writeln!(out, "</g>");

    for node in &geom.boxes {
        write_box(&mut out, node, files);
    }

    let _ = writeln!(out, "</svg>");
    out
}

fn write_wire(out: &mut String, wire: &Wire, files: &FileTable) {
    let points: Vec<String> =
        wire.points.iter().map(|point| format!("{},{}", round(point.x), round(point.y))).collect();

    let (stroke, dash) = match wire.kind {
        // Dash-dot, so it cannot be taken for the clock's or the reset's dash.
        WireKind::Signal if wire.decides => ("#2b4e6e", r#" stroke-dasharray="8 3 2 3""#),
        WireKind::Signal => ("#2b4e6e", ""),
        WireKind::Clock => ("#a93c0c", r#" stroke-dasharray="5 3""#),
        WireKind::Reset => ("#8a6412", r#" stroke-dasharray="2 3""#),
    };

    let _ = writeln!(
        out,
        r#"<polyline points="{}" stroke="{stroke}"{dash}><title>{} — {}</title></polyline>"#,
        points.join(" "),
        escape(&wire.label),
        escape(&files.render(wire.span))
    );

    // The label sits on the longest horizontal run, which is where there is
    // room for it.
    if let Some((x, y)) = label_anchor(wire) {
        let _ = writeln!(
            out,
            r##"<text x="{}" y="{}" fill="#54626f" font-size="9" text-anchor="middle">{}</text>"##,
            round(x),
            round(y - 3.0),
            escape(&wire.label)
        );
    }
}

/// The midpoint of the longest horizontal segment.
fn label_anchor(wire: &Wire) -> Option<(f64, f64)> {
    wire.points
        .windows(2)
        .filter(|pair| (pair[0].y - pair[1].y).abs() < 0.5)
        .max_by(|a, b| (a[0].x - a[1].x).abs().total_cmp(&(b[0].x - b[1].x).abs()))
        .filter(|pair| (pair[0].x - pair[1].x).abs() > 30.0)
        .map(|pair| ((pair[0].x + pair[1].x) / 2.0, pair[0].y))
}

fn write_box(out: &mut String, node: &NodeBox, files: &FileTable) {
    let (fill, stroke) = match node.kind {
        BoxKind::InputPort | BoxKind::OutputPort => ("#f1f4f6", "#8797a5"),
        BoxKind::Instance if node.blackbox => ("#f3e2da", "#a93c0c"),
        BoxKind::Instance => ("#ffffff", "#54626f"),
        BoxKind::Process => ("#ffffff", "#8797a5"),
    };
    let dash = if node.blackbox { r#" stroke-dasharray="4 3""# } else { "" };

    let port = crate::geom::port(node.kind, &node.rect);

    let _ = writeln!(out, "<g>");
    // A folded row is a stack: a card or two behind, up and to the right, as
    // the window draws it.
    for depth in (1..node.count.min(3)).rev() {
        let step = 5.0 * depth as f64;
        let behind = Rect { x: node.rect.x + step, y: node.rect.y - step, ..node.rect };
        write_shape(out, node, &behind, fill, stroke, dash);
    }
    write_shape(out, node, &node.rect, fill, stroke, dash);
    let _ = writeln!(
        out,
        "<title>{}{} — {}</title>",
        escape(&node.label),
        node.sublabel.as_ref().map_or(String::new(), |s| format!(" : {}", escape(s))),
        escape(&files.render(node.span))
    );

    let centre = node.rect.x + node.rect.width / 2.0;
    // A port's name is in the middle of its arrow; anything else is titled
    // across the top, leaving the body to its pins.
    let (label_x, label_y) = match &port {
        Some(port) => (port.centre.x, port.centre.y + 4.0),
        None => (centre, node.rect.y + 12.0),
    };
    let _ = writeln!(
        out,
        r##"<text x="{}" y="{}" text-anchor="middle" font-weight="600" fill="#14181d">{}</text>"##,
        round(label_x),
        round(label_y),
        escape(&node.label)
    );
    if let Some(sublabel) = &node.sublabel {
        let _ = writeln!(
            out,
            r##"<text x="{}" y="{}" text-anchor="middle" font-size="9" fill="#8797a5">{}</text>"##,
            round(centre),
            round(node.rect.bottom() - 5.0),
            escape(sublabel)
        );
    }
    // A module RTLScope only half understood says so on the box itself (D2).
    if node.skipped > 0 {
        let _ = writeln!(
            out,
            r##"<text x="{}" y="{}" text-anchor="end" font-size="9" fill="#96331f">{} skipped</text>"##,
            round(node.rect.right() - 4.0),
            round(node.rect.y + 12.0),
            node.skipped
        );
    }

    for pin in &node.pins {
        let (dx, anchor) = match pin.side {
            Side::Left => (4.0, "start"),
            Side::Right => (-4.0, "end"),
        };
        let _ = writeln!(
            out,
            r#"<circle cx="{}" cy="{}" r="2" fill="{stroke}"/>"#,
            round(pin.at.x),
            round(pin.at.y)
        );
        // A port's one pin has the port's own name, which is already written
        // on it in full.
        if port.is_some() {
            continue;
        }
        let _ = writeln!(
            out,
            r##"<text x="{}" y="{}" text-anchor="{anchor}" font-size="9" fill="#54626f">{}</text>"##,
            round(pin.at.x + dx),
            round(pin.at.y + 3.0),
            escape(&pin.name)
        );
    }
    let _ = writeln!(out, "</g>");
}

/// One box's outline, at `rect`: an arrow for a port, a cloud for logic with
/// no state, a card for everything else.
fn write_shape(
    out: &mut String,
    node: &NodeBox,
    rect: &Rect,
    fill: &str,
    stroke: &str,
    dash: &str,
) {
    if let Some(port) = crate::geom::port(node.kind, rect) {
        let points: Vec<String> = port
            .outline
            .iter()
            .map(|corner| format!("{},{}", round(corner.x), round(corner.y)))
            .collect();
        let _ = writeln!(
            out,
            r#"<polygon points="{}" fill="{fill}" stroke="{stroke}"/>"#,
            points.join(" ")
        );
    } else if node.comb {
        // A cloud, from the same bumps the window draws: outlines first, then
        // the fill over them, so only the outer envelope is left showing.
        let cloud = crate::geom::cloud(rect);
        for bump in &cloud.bumps {
            let _ = writeln!(
                out,
                r#"<circle cx="{}" cy="{}" r="{}" fill="none" stroke="{stroke}"/>"#,
                round(bump.x),
                round(bump.y),
                round(cloud.radius)
            );
        }
        for bump in &cloud.bumps {
            let _ = writeln!(
                out,
                r#"<circle cx="{}" cy="{}" r="{}" fill="{fill}"/>"#,
                round(bump.x),
                round(bump.y),
                round(cloud.radius - 0.5)
            );
        }
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{fill}"/>"#,
            round(cloud.body.x),
            round(cloud.body.y),
            round(cloud.body.width),
            round(cloud.body.height)
        );
    } else {
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="3" fill="{fill}" stroke="{stroke}"{dash}/>"#,
            round(rect.x),
            round(rect.y),
            round(rect.width),
            round(rect.height)
        );
    }
}

/// SVG for a state machine, from the same geometry the window draws.
///
/// The window's visual language, on paper: a state is a stadium, the reset
/// state and the `default:` arm get a stub in from outside the picture, a
/// state nothing reaches is amber and one nothing leaves is red, and every
/// transition carries its guard. Each state and arrow has a `<title>` with
/// where it was written, as the block diagram's boxes do.
pub fn render_states(geom: &StateGeom, files: &FileTable) -> String {
    let mut out = String::new();
    // Room on the left for the stubs that come in from outside the picture,
    // long enough that `default` sits on its arrow and clear of the state.
    let stub = 60.0;
    let margin = stub + 10.0;
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} 0 {w} {h}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11">"#,
        x = round(-margin),
        w = round(geom.width + margin),
        h = round(geom.height)
    );
    let _ = writeln!(out, "<title>{}</title>", escape(&geom.name));
    let _ = writeln!(
        out,
        r##"<defs><marker id="arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L8,4 L0,8 z" fill="#54626f"/></marker></defs>"##
    );
    let _ = writeln!(
        out,
        r##"<rect x="{}" y="0" width="100%" height="100%" fill="#fbfcfd"/>"##,
        round(-margin)
    );

    for edge in &geom.edges {
        let points: Vec<String> =
            edge.points.iter().map(|p| format!("{},{}", round(p.x), round(p.y))).collect();
        let stroke = match edge.shape {
            EdgeShape::Forward => "#2b4e6e",
            _ => "#8797a5",
        };
        let _ = writeln!(
            out,
            r#"<polyline points="{}" fill="none" stroke="{stroke}" stroke-width="1.2" marker-end="url(#arrow)"><title>{} — {}</title></polyline>"#,
            points.join(" "),
            escape(&edge.label),
            escape(&files.render(edge.span))
        );
        if !edge.label.is_empty() {
            let _ = writeln!(
                out,
                r##"<text x="{}" y="{}" text-anchor="middle" font-size="9" fill="#54626f">{}</text>"##,
                round(edge.label_at.x),
                round(edge.label_at.y - 2.0),
                escape(&edge.label)
            );
        }
    }

    for state in &geom.states {
        let r = &state.rect;
        let (fill, stroke) = if state.unreachable {
            ("#f7edd8", "#92610a")
        } else if state.terminal {
            ("#f9e5e0", "#96331f")
        } else if state.is_reset {
            ("#e0f1f5", "#0e7490")
        } else {
            ("#ffffff", "#54626f")
        };
        let _ = writeln!(
            out,
            r#"<g><rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{fill}" stroke="{stroke}"/><title>{} — {}</title>"#,
            round(r.x),
            round(r.y),
            round(r.width),
            round(r.height),
            round(r.height / 2.0),
            escape(&state.name),
            escape(&files.render(state.span))
        );
        let _ = writeln!(
            out,
            r##"<text x="{}" y="{}" text-anchor="middle" font-weight="600" fill="#14181d">{}</text></g>"##,
            round(r.x + r.width / 2.0),
            round(r.y + r.height / 2.0 + 4.0),
            escape(&state.name)
        );
        // The ways in from outside: reset, and the `default:` arm.
        let middle = r.y + r.height / 2.0;
        let stubs: Vec<(&str, f64)> = match (state.is_reset, state.from_any_other) {
            (true, true) => {
                vec![("reset", middle - r.height * 0.24), ("default", middle + r.height * 0.24)]
            }
            (true, false) => vec![("reset", middle)],
            (false, true) => vec![("default", middle)],
            (false, false) => Vec::new(),
        };
        for (word, y) in stubs {
            let _ = writeln!(
                out,
                r##"<polyline points="{},{} {},{}" fill="none" stroke="#0e7490" stroke-width="1.2" marker-end="url(#arrow)"/><text x="{}" y="{}" font-size="9" fill="#0e7490">{word}</text>"##,
                round(r.x - stub),
                round(y),
                round(r.x),
                round(y),
                round(r.x - stub),
                round(y - 3.0)
            );
        }
    }

    let _ = writeln!(out, "</svg>");
    out
}

fn round(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 { format!("{}", rounded as i64) } else { format!("{rounded}") }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_round_to_one_decimal() {
        assert_eq!(round(1.0), "1");
        assert_eq!(round(1.25), "1.3");
        assert_eq!(round(-0.04), "0");
    }

    #[test]
    fn markup_characters_in_a_name_are_escaped() {
        assert_eq!(escape("a<b & c>"), "a&lt;b &amp; c&gt;");
    }
}
