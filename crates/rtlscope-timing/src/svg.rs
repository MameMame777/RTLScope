//! A chart as SVG.
//!
//! Plain strings, as the block diagram's SVG is, in the same palette, so a
//! chart and a diagram sit side by side in a specification. Each run carries a
//! `<title>` with its value and when it held it.

use std::fmt::Write as _;

use crate::{Axis, Chart, Lane, Row, Val};

const PITCH: f64 = 28.0;
const HIGH: f64 = 5.0;
const LOW: f64 = 21.0;
const MID: f64 = 13.0;
/// How far a transition leans.
const SLANT: f64 = 2.5;
const INK: &str = "#2b4e6e";
const FAINT: &str = "#8797a5";
const FILLS: [&str; 10] = [
    "#ffffff", "#ffffff", "#fff3c4", "#ffd9c4", "#d7ecff", "#d8f5dc", "#ecdcff", "#ffd6e7",
    "#e6e6e6", "#f5e9c8",
];

struct Frame {
    left: f64,
    top: f64,
    start: f64,
    unit: f64,
}

impl Frame {
    fn x(&self, u: f64) -> f64 {
        self.left + (u - self.start) * self.unit
    }
}

fn r(v: f64) -> String {
    let v = (v * 10.0).round() / 10.0;
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
}

fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// What a moment on the axis is called: `120 ns` when the dump said its
/// timescale, `120` (ticks) when it did not, and the cycle number on a written chart.
fn moment(chart: &Chart, u: f64) -> String {
    match chart.axis {
        Axis::Cycles => r(u),
        Axis::Time { ns_per_unit: Some(k) } => {
            let ns = u * k;
            if ns.abs() >= 10_000.0 {
                format!("{} µs", r(ns / 1000.0))
            } else {
                format!("{} ns", r(ns))
            }
        }
        Axis::Time { ns_per_unit: None } => r(u),
    }
}

/// A step for the ruler: 1, 2 or 5 times a power of ten, giving about eight marks.
fn ruler_step(span: f64) -> f64 {
    let raw = span / 8.0;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).find(|s| *s >= raw).unwrap_or(raw)
}

pub fn render(chart: &Chart) -> String {
    let head = if chart.head.is_some() { 22.0 } else { 0.0 };
    let ruler = if matches!(chart.axis, Axis::Time { .. }) { 18.0 } else { 0.0 };
    let f = Frame {
        left: left_of(chart),
        top: 8.0 + head + ruler,
        start: chart.start,
        unit: chart.unit_px,
    };
    let width = f.x(chart.end) + 16.0;
    let height =
        f.top + chart.rows.len() as f64 * PITCH + if chart.foot.is_some() { 26.0 } else { 8.0 };

    let mut o = String::new();
    let _ = writeln!(
        o,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11">"#,
        w = r(width),
        h = r(height)
    );
    let _ = writeln!(
        o,
        r##"<defs><pattern id="hatch" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line x1="0" y1="0" x2="0" y2="5" stroke="#c4ccd3" stroke-width="2"/></pattern><marker id="tarrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L8,4 L0,8 z" fill="#0e7490"/></marker></defs>"##
    );
    let _ = writeln!(o, r##"<rect width="100%" height="100%" fill="#fbfcfd"/>"##);
    if let Some(text) = &chart.head {
        let _ = writeln!(
            o,
            r##"<text x="{}" y="18" text-anchor="middle" font-weight="600" font-size="13" fill="#14181d">{}</text>"##,
            r(width / 2.0),
            esc(text)
        );
    }

    // 目盛り：書いた図は周期ごとの薄い線、波形の図は上に定規
    let bottom = f.top + chart.rows.len() as f64 * PITCH;
    match chart.axis {
        Axis::Cycles => {
            let mut u = chart.start.ceil();
            while u <= chart.end + 1e-9 {
                let _ = writeln!(
                    o,
                    r##"<line x1="{x}" y1="{}" x2="{x}" y2="{}" stroke="#e8ecef"/>"##,
                    r(f.top),
                    r(bottom),
                    x = r(f.x(u))
                );
                u += 1.0;
            }
        }
        Axis::Time { .. } => {
            let step = ruler_step(chart.end - chart.start);
            let mut u = (chart.start / step).ceil() * step;
            while u <= chart.end + 1e-9 {
                let x = r(f.x(u));
                let _ = writeln!(
                    o,
                    r##"<line x1="{x}" y1="{}" x2="{x}" y2="{}" stroke="#e8ecef"/>"##,
                    r(f.top - 4.0),
                    r(bottom)
                );
                let _ = writeln!(
                    o,
                    r##"<text x="{x}" y="{}" text-anchor="middle" font-size="9" fill="{FAINT}">{}</text>"##,
                    r(f.top - 7.0),
                    esc(&moment(chart, u))
                );
                u += step;
            }
        }
    }

    for (i, row) in chart.rows.iter().enumerate() {
        let y = f.top + i as f64 * PITCH;
        match row {
            Row::Group(name, depth) => {
                let _ = writeln!(
                    o,
                    r##"<text x="{}" y="{}" font-weight="600" fill="#14181d">{}</text>"##,
                    r(8.0 + *depth as f64 * 12.0),
                    r(y + MID + 4.0),
                    esc(name)
                );
            }
            Row::Space => {}
            Row::Lane(lane) => {
                let _ = writeln!(
                    o,
                    r##"<text x="8" y="{}" fill="#14181d">{}</text>"##,
                    r(y + MID + 4.0),
                    esc(&lane.name)
                );
                write_lane(&mut o, chart, &f, y, lane);
            }
        }
    }

    write_arrows(&mut o, chart, &f);
    if let Some(text) = &chart.foot {
        let _ = writeln!(
            o,
            r##"<text x="{}" y="{}" text-anchor="middle" font-size="10" fill="{FAINT}">{}</text>"##,
            r(width / 2.0),
            r(height - 9.0),
            esc(text)
        );
    }
    let _ = writeln!(o, "</svg>");
    o
}

fn title(chart: &Chart, run: &crate::Run, what: &str) -> String {
    format!(
        "<title>{} — {} … {}</title>",
        esc(what),
        esc(&moment(chart, run.from)),
        esc(&moment(chart, run.to))
    )
}

fn level(val: &Val) -> Option<f64> {
    match val {
        Val::Low => Some(LOW),
        Val::High => Some(HIGH),
        Val::Z => Some(MID),
        _ => None,
    }
}

fn write_lane(o: &mut String, chart: &Chart, f: &Frame, y: f64, lane: &Lane) {
    let bus = lane.is_bus();
    let mut prev: Option<&Val> = None;
    for run in &lane.runs {
        let (x0, x1) = (f.x(run.from), f.x(run.to));
        let s = SLANT.min((x1 - x0) / 2.0);
        match (&run.val, bus) {
            (Val::Clock { rise_first, arrow, period }, _) => {
                let mut pts = Vec::new();
                let mut u = run.from;
                while u < run.to - 1e-9 {
                    let (a, b) = if *rise_first { (HIGH, LOW) } else { (LOW, HIGH) };
                    let xa = f.x(u);
                    let xm = f.x((u + period / 2.0).min(run.to));
                    let xb = f.x((u + period).min(run.to));
                    pts.push(format!("{},{}", r(xa), r(y + b)));
                    pts.push(format!("{},{}", r(xa), r(y + a)));
                    pts.push(format!("{},{}", r(xm), r(y + a)));
                    pts.push(format!("{},{}", r(xm), r(y + b)));
                    pts.push(format!("{},{}", r(xb), r(y + b)));
                    if *arrow {
                        let tip = if *rise_first { y + HIGH + 3.0 } else { y + LOW - 3.0 };
                        let dir = if *rise_first { 4.0 } else { -4.0 };
                        let _ = writeln!(
                            o,
                            r#"<path d="M{} {} l-3 {} h6 z" fill="{INK}"/>"#,
                            r(xa),
                            r(tip),
                            r(dir)
                        );
                    }
                    u += period;
                }
                let _ = writeln!(
                    o,
                    r#"<polyline points="{}" fill="none" stroke="{INK}" stroke-width="1.2">{}</polyline>"#,
                    pts.join(" "),
                    title(chart, run, "clock")
                );
            }
            (Val::X, _) => {
                let (top, bot) = (y + HIGH, y + LOW);
                let _ = writeln!(
                    o,
                    r#"<polygon points="{},{} {},{} {},{} {},{} {},{} {},{}" fill="url(#hatch)" stroke="{FAINT}">{}</polygon>"#,
                    r(x0),
                    r(y + MID),
                    r(x0 + s),
                    r(top),
                    r(x1 - s),
                    r(top),
                    r(x1),
                    r(y + MID),
                    r(x1 - s),
                    r(bot),
                    r(x0 + s),
                    r(bot),
                    title(chart, run, "x")
                );
            }
            // 帯：バスの値。バスの中の 0・1 も帯にする（線と帯が混ざると読みにくい）
            (Val::Data { .. } | Val::Low | Val::High, b)
                if b || matches!(run.val, Val::Data { .. }) =>
            {
                let text = match &run.val {
                    Val::Data { .. } => text_of(&run.val),
                    Val::High => "1".into(),
                    _ => "0".into(),
                };
                let fill = FILLS[(color_of(&run.val) as usize).min(9)];
                let (top, bot) = (y + HIGH, y + LOW);
                let _ = writeln!(
                    o,
                    r#"<polygon points="{},{} {},{} {},{} {},{} {},{} {},{}" fill="{fill}" stroke="{INK}" stroke-width="1.1">{}</polygon>"#,
                    r(x0),
                    r(y + MID),
                    r(x0 + s),
                    r(top),
                    r(x1 - s),
                    r(top),
                    r(x1),
                    r(y + MID),
                    r(x1 - s),
                    r(bot),
                    r(x0 + s),
                    r(bot),
                    title(chart, run, &text)
                );
                let room = ((x1 - x0 - 2.0 * s - 4.0) / 6.6).floor() as usize;
                if room >= 1 {
                    let shown: String = if text.chars().count() <= room {
                        text.clone()
                    } else {
                        text.chars().take(room.saturating_sub(1)).chain(['…']).collect()
                    };
                    let _ = writeln!(
                        o,
                        r##"<text x="{}" y="{}" text-anchor="middle" fill="#14181d">{}</text>"##,
                        r((x0 + x1) / 2.0),
                        r(y + MID + 4.0),
                        esc(&shown)
                    );
                }
            }
            (val, _) => {
                let ly = level(val).unwrap_or(MID);
                let stroke = if matches!(val, Val::Z) { "#0e7490" } else { INK };
                // 前の値からの立ち上がり・立ち下がり（前が線のときだけ。帯・X の後は帯の端が描いている）
                let (start, lean) = match prev.and_then(level) {
                    Some(py) if py != ly => (format!("{},{} ", r(x0 - s), r(y + py)), s),
                    _ => (String::new(), 0.0),
                };
                let _ = writeln!(
                    o,
                    r#"<polyline points="{start}{},{} {},{}" fill="none" stroke="{stroke}" stroke-width="1.2">{}</polyline>"#,
                    r(x0 + lean),
                    r(y + ly),
                    r(x1 - if run.to < chart.end { s } else { 0.0 }),
                    r(y + ly),
                    title(
                        chart,
                        run,
                        match val {
                            Val::High => "1",
                            Val::Low => "0",
                            _ => "z",
                        }
                    )
                );
            }
        }
        prev = Some(&run.val);
    }
    for gap in &lane.gaps {
        let x = f.x(*gap);
        let _ = writeln!(
            o,
            r##"<path d="M{} {} l4 {} M{} {} l4 {}" stroke="#fbfcfd" stroke-width="3"/><path d="M{} {} l4 {} M{} {} l4 {}" stroke="{FAINT}" stroke-width="1"/>"##,
            r(x - 4.0),
            r(y + LOW + 2.0),
            r(-(LOW - HIGH + 4.0)),
            r(x),
            r(y + LOW + 2.0),
            r(-(LOW - HIGH + 4.0)),
            r(x - 4.0),
            r(y + LOW + 2.0),
            r(-(LOW - HIGH + 4.0)),
            r(x),
            r(y + LOW + 2.0),
            r(-(LOW - HIGH + 4.0))
        );
    }
}

fn text_of(v: &Val) -> String {
    match v {
        Val::Data { text, .. } => text.clone(),
        _ => String::new(),
    }
}

fn color_of(v: &Val) -> u8 {
    match v {
        Val::Data { color, .. } => *color,
        _ => 0,
    }
}

fn write_arrows(o: &mut String, chart: &Chart, f: &Frame) {
    let mut at = std::collections::HashMap::new();
    for (i, row) in chart.rows.iter().enumerate() {
        if let Row::Lane(lane) = row {
            for (c, u) in &lane.nodes {
                at.insert(*c, (f.x(*u), f.top + i as f64 * PITCH + MID));
            }
        }
    }
    for a in &chart.arrows {
        let (Some(&(x0, y0)), Some(&(x1, y1))) = (at.get(&a.from), at.get(&a.to)) else { continue };
        let start = if a.both { r#" marker-start="url(#tarrow)""# } else { "" };
        let d = if a.curved {
            let cx = (x0 + x1) / 2.0;
            format!(
                "M{} {} C{} {} {} {} {} {}",
                r(x0),
                r(y0),
                r(cx),
                r(y0),
                r(cx),
                r(y1),
                r(x1),
                r(y1)
            )
        } else {
            format!("M{} {} L{} {}", r(x0), r(y0), r(x1), r(y1))
        };
        let _ = writeln!(
            o,
            r##"<path d="{d}" fill="none" stroke="#0e7490" stroke-width="1.2" marker-end="url(#tarrow)"{start}/>"##
        );
        if !a.label.is_empty() {
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let w = a.label.chars().count() as f64 * 6.6 + 6.0;
            let _ = writeln!(
                o,
                r##"<rect x="{}" y="{}" width="{}" height="13" fill="#fbfcfd"/><text x="{}" y="{}" text-anchor="middle" font-size="10" fill="#0e7490">{}</text>"##,
                r(mx - w / 2.0),
                r(my - 9.0),
                r(w),
                r(mx),
                r(my + 1.0),
                esc(&a.label)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_chart_draws_every_part() {
        let (chart, _) = crate::wavedrom::parse(
            r#"{"signal": [{"name": "clk", "wave": "P...", "node": ".a.b"}, {"name": "req", "wave": "01.0"}, {"name": "d", "wave": "x=.x", "data": ["0xA5"]}, {"name": "oe", "wave": "z1|z"}],
                "edge": ["a~>b 2"], "head": {"text": "Write"}, "foot": {"text": "fig. 1"}}"#,
        )
        .unwrap();
        let svg = render(&chart);
        assert!(svg.starts_with("<svg"));
        for part in
            ["clk", "req", "0xA5", "url(#hatch)", "Write", "fig. 1", "marker-end", "#0e7490"]
        {
            assert!(svg.contains(part), "{part} is drawn: {svg}");
        }
    }

    #[test]
    fn a_value_too_long_for_its_band_is_cut_and_kept_whole_in_the_title() {
        let (chart, _) = crate::wavedrom::parse(
            r#"{"signal": [{"name": "d", "wave": "=", "data": ["a_very_long_value"]}]}"#,
        )
        .unwrap();
        let svg = render(&chart);
        assert!(svg.contains('…'), "{svg}");
        assert!(svg.contains("<title>a_very_long_value"), "{svg}");
    }

    #[test]
    fn a_ruler_counts_nanoseconds_when_the_dump_says_its_timescale() {
        let chart = Chart {
            rows: vec![Row::Lane(Lane {
                name: "a".into(),
                runs: vec![crate::Run { from: 0.0, to: 100.0, val: Val::High }],
                ..Default::default()
            })],
            start: 0.0,
            end: 100.0,
            axis: Axis::Time { ns_per_unit: Some(1.0) },
            unit_px: 8.0,
            head: None,
            foot: None,
            arrows: vec![],
        };
        let svg = render(&chart);
        assert!(svg.contains(">40 ns<") && svg.contains(">100 ns<"), "{svg}");
        assert_eq!(ruler_step(100.0), 20.0);
    }
}

/// Where the chart's time axis sits in the picture, for a screen that turns a
/// click into a moment: x = `left` + (moment − `start`) × `unit_px`.
pub fn left_of(chart: &Chart) -> f64 {
    let name_w = chart
        .rows
        .iter()
        .map(|row| match row {
            Row::Lane(l) => l.name.chars().count(),
            Row::Group(g, d) => g.chars().count() + d * 2,
            Row::Space => 0,
        })
        .max()
        .unwrap_or(0) as f64
        * 7.0
        + 24.0;
    name_w.max(48.0)
}
