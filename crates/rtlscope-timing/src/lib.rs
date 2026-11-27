//! Timing charts.
//!
//! One shape — rows of lanes, each lane a list of runs of one value — reached
//! from two places and drawn one way:
//!
//! - a WaveDrom description, the chart somebody writes in a specification
//!   before there is any RTL ([`wavedrom::parse`]);
//! - a window of a recorded dump, the chart a simulation actually produced
//!   ([`dump::from_dump`]).
//!
//! Drawing both with the same renderer ([`svg::render`]) means a chart from a
//! run and the chart in the specification look alike and can be laid side by
//! side, and a run can be written back out as WaveDrom ([`dump::to_wavedrom`])
//! as the first draft of the chart for the specification.
//!
//! Only the part of WaveDrom a timing specification uses is read: the wave
//! characters `p n P N 0 1 h l H L x z = 2-9 . |`, `data`, `name`, `node`,
//! groups, spacers, `period`, `edge` arrows, `head`/`foot` text and `hscale`.
//! Anything else is reported as a warning, by where it was, rather than drawn
//! as something it is not.

pub mod dump;
pub mod svg;
pub mod wavedrom;

use serde::Serialize;

/// What a lane holds over one run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Val {
    Low,
    High,
    /// Unknown.
    X,
    /// Not driven.
    Z,
    /// A bus value, with the text to write in it and which of the fill colours
    /// it takes (WaveDrom's `=` is 0, `2`..`9` are 2..9).
    Data {
        text: String,
        color: u8,
    },
    /// A clock running for the whole run, one period per `period` units.
    /// `rise_first` is WaveDrom's `p` (a rising edge at the start of each
    /// period), otherwise `n`. `arrow` marks the edge, as `P` and `N` do.
    Clock {
        rise_first: bool,
        arrow: bool,
        period: f64,
    },
}

impl Val {
    /// Whether two neighbouring runs are one run: the same level, or the same
    /// clock. Two data runs never are — `= =` is two values, even when the text
    /// is the same, because the writer put an edge there.
    fn continues(&self, next: &Val) -> bool {
        match (self, next) {
            (Val::Data { .. }, _) | (_, Val::Data { .. }) => false,
            (a, b) => a == b,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub from: f64,
    pub to: f64,
    pub val: Val,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Lane {
    pub name: String,
    pub runs: Vec<Run>,
    /// Where a `|` broke the lane: drawn as a gap in time.
    pub gaps: Vec<f64>,
    /// Named points (WaveDrom's `node`) that arrows start and end at.
    pub nodes: Vec<(char, f64)>,
}

impl Lane {
    /// Adds a run, joining it to the last one when it carries on the same value.
    pub fn push(&mut self, from: f64, to: f64, val: Val) {
        if let Some(last) = self.runs.last_mut()
            && last.val.continues(&val)
            && (last.to - from).abs() < 1e-9
        {
            last.to = to;
            return;
        }
        self.runs.push(Run { from, to, val });
    }

    /// Whether the lane is a bus (draws as a band with values written in it).
    pub fn is_bus(&self) -> bool {
        self.runs.iter().any(|r| matches!(r.val, Val::Data { .. }))
    }

    /// What the lane holds at a moment.
    pub fn at(&self, x: f64) -> Option<&Val> {
        self.runs.iter().find(|r| r.from <= x && x < r.to).map(|r| &r.val)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Row {
    Lane(Lane),
    /// A group's name, and how deep the group is.
    Group(String, usize),
    /// An empty row.
    Space,
}

/// An arrow between two named points.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Arrow {
    pub from: char,
    pub to: char,
    pub label: String,
    /// `~` in the arrow: drawn as a curve.
    pub curved: bool,
    /// `<` at the start: a head at both ends.
    pub both: bool,
}

/// What the horizontal axis counts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Axis {
    /// Clock periods, with a faint line at each: a written chart.
    Cycles,
    /// Ticks of a dump, with a ruler. `ns_per_unit` is `None` when the dump
    /// declared no timescale, and then the ruler counts ticks and says so.
    Time { ns_per_unit: Option<f64> },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chart {
    pub rows: Vec<Row>,
    pub start: f64,
    pub end: f64,
    pub axis: Axis,
    /// Pixels per unit of `axis`.
    pub unit_px: f64,
    pub head: Option<String>,
    pub foot: Option<String>,
    pub arrows: Vec<Arrow>,
}

impl Chart {
    pub fn lanes(&self) -> impl Iterator<Item = &Lane> {
        self.rows.iter().filter_map(|row| match row {
            Row::Lane(lane) => Some(lane),
            _ => None,
        })
    }
}

impl Chart {
    /// Runs narrower than `min_px` are merged into one unknown run, so a long
    /// window of a busy signal draws as a band rather than thousands of slivers.
    /// A chart drawn for the screen calls this; one written out for a document
    /// keeps every run.
    pub fn thin(&mut self, min_px: f64) {
        let unit = self.unit_px;
        for row in &mut self.rows {
            let Row::Lane(lane) = row else { continue };
            let mut out: Vec<Run> = Vec::with_capacity(lane.runs.len());
            for run in lane.runs.drain(..) {
                let narrow = (run.to - run.from) * unit < min_px;
                match out.last_mut() {
                    // 細い区間は、前の細い区間（X にしたもの）につなげる
                    Some(last) if narrow && last.val == Val::X => last.to = run.to,
                    _ if narrow => out.push(Run { from: run.from, to: run.to, val: Val::X }),
                    _ => out.push(run),
                }
            }
            lane.runs = out;
        }
    }
}
