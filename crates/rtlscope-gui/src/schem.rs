//! The schematic: the design as rtl2sch draws it from a Yosys netlist, painted
//! here rather than handed to an SVG renderer.
//!
//! rtl2sch already separates what to draw from how — a [`Scene`] is a list of
//! rectangles, paths, lines, circles and text with their colours — so painting
//! it is a translation into egui shapes and nothing more. The pan and zoom are
//! the block diagram's ([`Placement`]), so the two pictures answer the same
//! gestures the same way.
//!
//! Building one runs Yosys, which takes seconds on a real design, so it happens
//! on a thread of its own and is kept until the design is read again or the
//! reader asks for it afresh. The design is read a second time on that thread
//! rather than borrowed from the window: Yosys is handed the files the design
//! actually reached from its top, which needs the reading before elaboration,
//! and the window keeps only what came after.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui::epaint::{PathShape, PathStroke};
use egui::text::LayoutJob;
use egui::{Align2, Color32, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use rtl2sch::netlist::{CellOp, Node, NodeId, NodeKind, src_location};
use rtl2sch::scene::{Anchor, Color, Decoration, PathCmd, Shape, Style, What};
use rtl2sch::{Pick, Scene, Selection};
use rtlscope_ir::{FileId, FileTable};
use rtlscope_sv::ParseOptions;

use crate::canvas::{LEGIBLE, Placement, View, ZOOM_MAX};

/// What a schematic is built from: the same sources, options and top the
/// window read, and where Yosys is.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) options: ParseOptions,
    pub(crate) top: Option<String>,
    pub(crate) tools: rtlscope_docs::Tools,
}

/// A schematic that was built, and the folder its paths are relative to.
pub(crate) struct Ready {
    pub(crate) built: rtlscope_docs::Built,
    pub(crate) root: PathBuf,
}

/// Why there is no schematic, in the words to show.
#[derive(Debug, Clone)]
pub(crate) struct Problem {
    pub(crate) message: String,
    pub(crate) detail: Option<String>,
    /// All of what Yosys said, when it was Yosys that refused.
    pub(crate) yosys_log: Option<String>,
}

impl Problem {
    fn plain(message: impl Into<String>) -> Problem {
        Problem { message: message.into(), detail: None, yosys_log: None }
    }
}

/// Reads the design again, as the window did, and the folder its sources share.
pub(crate) fn read(job: &Job) -> Result<(rtlscope_read::Read, PathBuf), Problem> {
    let read = rtlscope_read::read(
        &job.paths,
        &job.options,
        job.top.as_deref(),
        rtlscope_read::StaleTop::Keep,
    );
    if read.design.is_none() {
        return Err(Problem::plain("the sources no longer read as a design"));
    }
    let root = common_folder(&read.sources);
    Ok((read, root))
}

/// Builds the schematic. Slow — Yosys runs — so it is called off the UI thread.
pub(crate) fn build(job: &Job) -> Result<Ready, Problem> {
    let (read, root) = read(job)?;
    let project = rtlscope_docs::Project {
        root: &root,
        read: &read,
        include_dirs: &job.options.include_paths,
    };
    match project.schematic(&job.tools, true) {
        Ok(built) => Ok(Ready { built, root }),
        Err(failed) => Err(Problem {
            message: failed.problem.message,
            detail: failed.problem.detail,
            yosys_log: failed.yosys_log,
        }),
    }
}

/// The deepest folder every one of `paths` is in, made absolute.
pub(crate) fn common_folder(paths: &[PathBuf]) -> PathBuf {
    let mut common: Option<PathBuf> = None;
    for path in paths {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        common = Some(match common {
            None => dir,
            Some(c) => c
                .components()
                .zip(dir.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    common.unwrap_or_default()
}

// ---------------------------------------------------------------- names

/// Whether one segment of a Yosys path is a block a `generate` got no label
/// for: `genblk3`, or `genblk1[0]` for an iteration of a loop.
fn is_anonymous_block(segment: &str) -> bool {
    let Some(rest) = segment.strip_prefix("genblk") else { return false };
    let (number, index) = match rest.find('[') {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let index_ok = index.is_empty()
        || index
            .strip_prefix('[')
            .and_then(|i| i.strip_suffix(']'))
            .is_some_and(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_digit()));
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && index_ok
}

/// The Yosys instances an RTLScope instance path stands for.
///
/// The two agree on almost every name: plain instances, labelled `generate`
/// blocks, nested ones. They part in two places, both measured in Decision
/// Hub, where this mapping was worked out. A `generate` without a label is
/// `genblk<n>` to Yosys and nothing at all to RTLScope; and an array of
/// instances is one instance to RTLScope and `u_lane[0]`, `u_lane[1]`… to
/// Yosys. So a name is tried as it is, then with the anonymous blocks taken out
/// of the Yosys side, then as the array it may be; every match is drawn, which
/// for an array is the whole array — the same thing the block diagram folds
/// into one box.
pub(crate) fn yosys_paths(wanted: &str, instances: &[rtl2sch::Instance]) -> Vec<String> {
    let exact: Vec<String> =
        instances.iter().filter(|i| i.path == wanted).map(|i| i.path.clone()).collect();
    if !exact.is_empty() {
        return exact;
    }
    let plain = |path: &str| {
        path.split('.').filter(|s| !is_anonymous_block(s)).collect::<Vec<_>>().join(".")
    };
    let unindexed = |path: &str| match path.rsplit_once('[') {
        Some((head, tail)) if tail.ends_with(']') => head.to_string(),
        _ => path.to_string(),
    };
    instances
        .iter()
        .filter(|i| {
            let p = plain(&i.path);
            p == wanted || unindexed(&p) == wanted
        })
        .map(|i| i.path.clone())
        .collect()
}

// ---------------------------------------------------------------- painting

fn colour(c: Color, opacity: f64) -> Color32 {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, alpha)
}

fn stroke_of(style: &Style, scale: f32) -> Stroke {
    match style.stroke {
        // Never thinner than a hairline: a wire that vanishes when zoomed out
        // reads as a wire that is not there.
        Some(c) => {
            Stroke::new((style.stroke_width as f32 * scale).max(0.6), colour(c, style.opacity))
        }
        None => Stroke::NONE,
    }
}

fn fill_of(style: &Style) -> Color32 {
    style.fill.map_or(Color32::TRANSPARENT, |c| colour(c, style.opacity))
}

/// How many straight pieces an arc is drawn with.
const ARC_STEPS: usize = 16;

/// The points along an SVG elliptical arc from `from`, by the endpoint-to-
/// centre conversion in SVG 1.1's implementation notes (F.6.5), ending at the
/// arc's end point.
#[allow(clippy::too_many_arguments)]
fn arc_points(
    from: (f64, f64),
    rx: f64,
    ry: f64,
    rotation: f64,
    large: bool,
    sweep: bool,
    to: (f64, f64),
) -> Vec<(f64, f64)> {
    let (x1, y1) = from;
    let (x2, y2) = to;
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || (x1 == x2 && y1 == y2) {
        return vec![to];
    }
    let phi = rotation.to_radians();
    let (sin, cos) = phi.sin_cos();
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cos * dx + sin * dy;
    let y1p = -sin * dx + cos * dy;
    // Radii too small to reach are scaled up until they just do.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut k = if den == 0.0 { 0.0 } else { (num / den).max(0.0).sqrt() };
    if large == sweep {
        k = -k;
    }
    let cxp = k * rx * y1p / ry;
    let cyp = -k * ry * x1p / rx;
    let cx = cos * cxp - sin * cyp + (x1 + x2) / 2.0;
    let cy = sin * cxp + cos * cyp + (y1 + y2) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| {
        let a = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        if a.is_nan() { 0.0 } else { a }
    };
    let theta1 = angle(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut delta = angle((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    (1..=ARC_STEPS)
        .map(|step| {
            if step == ARC_STEPS {
                return to;
            }
            let t = theta1 + delta * step as f64 / ARC_STEPS as f64;
            let (st, ct) = t.sin_cos();
            (cx + rx * cos * ct - ry * sin * st, cy + rx * sin * ct + ry * cos * st)
        })
        .collect()
}

/// One subpath of a path: its points, and whether it was closed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Subpath {
    pub(crate) points: Vec<Pos2>,
    pub(crate) closed: bool,
}

/// A path's commands as the polylines they trace, on screen.
///
/// Curves are drawn as short straight pieces: a gate's back or a flag's point
/// is a few pixels across, and nobody can tell eight segments from a curve at
/// that size.
pub(crate) fn subpaths(cmds: &[PathCmd], view: &View) -> Vec<Subpath> {
    let mut out: Vec<Subpath> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();
    let mut start = (0.0, 0.0);
    let flush = |points: &mut Vec<(f64, f64)>, closed: bool, out: &mut Vec<Subpath>| {
        if points.len() >= 2 || (closed && !points.is_empty()) {
            out.push(Subpath {
                points: points.iter().map(|&(x, y)| view.at(x, y)).collect(),
                closed,
            });
        }
        points.clear();
    };
    for cmd in cmds {
        let last = current.last().copied().unwrap_or(start);
        match *cmd {
            PathCmd::MoveTo(x, y) => {
                flush(&mut current, false, &mut out);
                start = (x, y);
                current.push(start);
            }
            PathCmd::LineTo(x, y) => {
                if current.is_empty() {
                    current.push(last);
                }
                current.push((x, y));
            }
            PathCmd::QuadTo { cx, cy, x, y } => {
                if current.is_empty() {
                    current.push(last);
                }
                const STEPS: usize = 8;
                for step in 1..=STEPS {
                    let t = step as f64 / STEPS as f64;
                    let u = 1.0 - t;
                    current.push((
                        u * u * last.0 + 2.0 * u * t * cx + t * t * x,
                        u * u * last.1 + 2.0 * u * t * cy + t * t * y,
                    ));
                }
            }
            PathCmd::ArcTo { rx, ry, rotation, large, sweep, x, y } => {
                if current.is_empty() {
                    current.push(last);
                }
                current.extend(arc_points(last, rx, ry, rotation, large, sweep, (x, y)));
            }
            PathCmd::Close => {
                flush(&mut current, true, &mut out);
                // A command after a close carries on from where the subpath began.
                current.push(start);
                if current.len() == 1 {
                    current.clear();
                }
            }
        }
    }
    flush(&mut current, false, &mut out);
    out
}

/// The egui shapes for everything in an item but its text, on screen.
///
/// Apart from the text because text needs the fonts to be laid out, and the
/// geometry is what is worth testing without a window.
pub(crate) fn geometry(shape: &Shape, view: &View) -> Vec<egui::Shape> {
    let scale = view.scale;
    match shape {
        Shape::Rect { x, y, w, h, rx, style } => {
            let rect = view.rect(*x, *y, *w, *h);
            let radius = (*rx as f32 * scale).min(rect.width() / 2.0).min(rect.height() / 2.0);
            vec![egui::Shape::Rect(egui::epaint::RectShape::new(
                rect,
                radius,
                fill_of(style),
                stroke_of(style, scale),
                egui::StrokeKind::Middle,
            ))]
        }
        Shape::Line { x1, y1, x2, y2, style } => {
            vec![egui::Shape::line_segment(
                [view.at(*x1, *y1), view.at(*x2, *y2)],
                stroke_of(style, scale),
            )]
        }
        Shape::Circle { cx, cy, r, style } => {
            vec![egui::Shape::Circle(egui::epaint::CircleShape {
                center: view.at(*cx, *cy),
                radius: (*r as f32 * scale).max(0.5),
                fill: fill_of(style),
                stroke: stroke_of(style, scale),
            })]
        }
        Shape::Path { cmds, style } => {
            let (fill, stroke) = (fill_of(style), stroke_of(style, scale));
            subpaths(cmds, view)
                .into_iter()
                .map(|sub| {
                    // SVG fills an open path as though it were closed, so a
                    // filled path is a polygon whether or not it said `Z`;
                    // only the outline cares which it was.
                    if style.fill.is_some() {
                        let mut polygon =
                            PathShape::convex_polygon(sub.points.clone(), fill, Stroke::NONE);
                        if sub.closed {
                            polygon.stroke = PathStroke::from(stroke);
                            egui::Shape::Path(polygon)
                        } else {
                            egui::Shape::Vec(vec![
                                egui::Shape::Path(polygon),
                                egui::Shape::Path(PathShape::line(sub.points, stroke)),
                            ])
                        }
                    } else if sub.closed {
                        egui::Shape::Path(PathShape::closed_line(sub.points, stroke))
                    } else {
                        egui::Shape::Path(PathShape::line(sub.points, stroke))
                    }
                })
                .collect()
        }
        Shape::Text { .. } | Shape::RichText { .. } => Vec::new(),
    }
}

/// SVG puts text on its baseline; egui puts it in a box. This much of the size
/// lies below the baseline, so a box bottom this far down puts the baseline
/// where the scene meant it.
const DESCENT: f32 = 0.22;

fn align(anchor: Anchor) -> Align2 {
    match anchor {
        Anchor::Start => Align2::LEFT_BOTTOM,
        Anchor::Middle => Align2::CENTER_BOTTOM,
        Anchor::End => Align2::RIGHT_BOTTOM,
    }
}

// ---------------------------------------------------------------- names when zoomed out

/// A text worth showing when the drawing is too small to show them all: the
/// item it is, and how much it is worth, lower first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Orienting {
    pub(crate) item: usize,
    pub(crate) rank: u8,
}

/// How much a text orients a reader who sees the whole design at once, or
/// `None` for one that only means something close up.
///
/// The title, then the lanes, then the column headings, then the names of the
/// things a design is read by — state machines and memories before registers
/// and ports, since there are few of them and each is a landmark. Pin names,
/// bus widths, constants, net names and flags are detail: at a size where
/// they cannot all be read, any one of them read alone says nothing.
///
/// A part's own name is told from its pin names by how rtl2sch writes it: it
/// is the one bold text of 11 or more that the part carries. Pins are plain,
/// and the only other bold text on a part is a memory's or state machine's
/// 10-unit title inside the box.
fn orienting_rank(what: &What, size: f64, bold: bool, nodes: &[Node]) -> Option<u8> {
    match what {
        What::Decoration(Decoration::Title) => Some(0),
        What::Lane(_) => Some(1),
        What::Column { .. } => Some(2),
        What::Node(id) if bold && size >= 11.0 => match nodes.get(*id)?.kind {
            NodeKind::Fsm | NodeKind::Mem => Some(3),
            NodeKind::Ff | NodeKind::In | NodeKind::Out => Some(4),
            NodeKind::Comb => None,
        },
        _ => None,
    }
}

/// The texts of a scene worth keeping when zoomed out, best first, and in the
/// order they were drawn within a rank.
pub(crate) fn orienting(scene: &Scene, nodes: &[Node]) -> Vec<Orienting> {
    let mut found: Vec<Orienting> = scene
        .items
        .iter()
        .enumerate()
        .filter_map(|(item, it)| match &it.shape {
            Shape::Text { size, bold, .. } => {
                orienting_rank(&it.what, *size, *bold, nodes).map(|rank| Orienting { item, rank })
            }
            _ => None,
        })
        .collect();
    found.sort_by_key(|o| o.rank);
    found
}

/// Which of a set of labels to draw so that none covers another.
///
/// `boxes` are each label's rank and laid-out box on screen. Better ranks go
/// first, and ties go in the order given, so the choice does not flicker as the
/// drawing pans; each is kept unless it leaves `clip` or comes within `margin`
/// of one already kept. Greedy, not optimal — a map does the same, and a
/// reader can no more tell the difference here than there.
pub(crate) fn choose_labels(boxes: &[(u8, Rect)], clip: Rect, margin: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by_key(|&i| boxes[i].0);
    let mut kept: Vec<usize> = Vec::new();
    for i in order {
        let rect = boxes[i].1;
        if !clip.contains_rect(rect) {
            continue;
        }
        if kept.iter().any(|&k| boxes[k].1.expand(margin).intersects(rect)) {
            continue;
        }
        kept.push(i);
    }
    kept
}

/// `rect` moved the least distance that puts it inside `clip`, where it fits.
///
/// A name whose point is on screen but whose box is not — a column heading at
/// the very top of a fitted drawing, a port name at its edge — is moved in
/// rather than lost: grown to a readable size it no longer fits where the
/// small one did, and the reader still wants to know what is there.
pub(crate) fn nudged_inside(rect: Rect, clip: Rect) -> Rect {
    let shift = |low: f32, high: f32, min: f32, max: f32| {
        if low < min {
            min - low
        } else if high > max {
            max - high
        } else {
            0.0
        }
    };
    rect.translate(Vec2::new(
        shift(rect.min.x, rect.max.x, clip.min.x, clip.max.x),
        shift(rect.min.y, rect.max.y, clip.min.y, clip.max.y),
    ))
}

/// The size, on screen, a name kept when zoomed out is drawn at, by rank.
fn reduced_size(rank: u8) -> f32 {
    match rank {
        0 => 13.0,
        1 => 11.0,
        _ => 10.0,
    }
}

/// How many orienting names are laid out in a frame, at most. Well past what
/// fits on any screen without overlapping, so the limit is never what decides.
const MAX_REDUCED: usize = 400;

/// The space kept clear around a reduced name, so two do not read as one.
const REDUCED_MARGIN: f32 = 3.0;

/// Draws `text` at `at`, and again a fraction to the right when it is bold.
///
/// No bold face is loaded, so bold is the same text drawn twice — the old
/// typewriter way.
fn put_text(painter: &egui::Painter, top_left: Pos2, galley: Arc<egui::Galley>, bold: bool) {
    let px = galley.size().y;
    if bold {
        painter.galley(
            top_left + Vec2::new((px * 0.05).max(0.5), 0.0),
            galley.clone(),
            Color32::BLACK,
        );
    }
    painter.galley(top_left, galley, Color32::BLACK);
}

/// Paints a whole scene into `painter`, on its own white sheet. Says whether
/// any text was too small to draw, so the strip can say how to see it.
///
/// The sheet is the scene's and not the theme's: rtl2sch chose its lane
/// tints and ink against white, and a schematic re-coloured for a dark ground
/// would be a different drawing from the one the design document prints.
///
/// Text too small to read is left out, except the few names that say where
/// things are; those are drawn at a size that can be read wherever there is
/// room for them — see [`orienting_rank`] and [`choose_labels`].
pub(crate) fn paint(
    painter: &egui::Painter,
    scene: &Scene,
    view: &View,
    orienting: &[Orienting],
) -> bool {
    let sheet = view.rect(0.0, 0.0, scene.width, scene.height);
    painter.rect_filled(sheet, 0.0, colour(scene.background, 1.0));
    let clip = painter.clip_rect();
    let mut reduced = false;
    for item in &scene.items {
        match &item.shape {
            Shape::Text { x, y, text, anchor, size, bold, color } => {
                let px = *size as f32 * view.scale;
                if px < LEGIBLE {
                    reduced = true;
                    continue;
                }
                let at = view.at(*x, *y) + Vec2::new(0.0, px * DESCENT);
                if !clip.expand(px * 20.0).contains(at) {
                    continue;
                }
                let font = FontId::proportional(px.round().max(1.0));
                let ink = colour(*color, 1.0);
                painter.text(at, align(*anchor), text, font.clone(), ink);
                // No bold face is loaded, so bold is the same text drawn again
                // a fraction to the right — the old typewriter way.
                if *bold {
                    painter.text(
                        at + Vec2::new((px * 0.06).max(0.5), 0.0),
                        align(*anchor),
                        text,
                        font,
                        ink,
                    );
                }
            }
            Shape::RichText { x, y, runs, size } => {
                let px = *size as f32 * view.scale;
                if px < LEGIBLE {
                    continue;
                }
                let mut job = LayoutJob::default();
                let font = FontId::proportional(px.round().max(1.0));
                for (text, c) in runs {
                    job.append(text, 0.0, egui::TextFormat::simple(font.clone(), colour(*c, 1.0)));
                }
                let galley = painter.layout_job(job);
                let at = view.at(*x, *y) + Vec2::new(0.0, px * DESCENT);
                let top_left = Pos2::new(at.x, at.y - galley.size().y);
                painter.galley(top_left, galley, Color32::BLACK);
            }
            other => {
                for shape in geometry(other, view) {
                    if clip.intersects(shape.visual_bounding_rect()) {
                        painter.add(shape);
                    }
                }
            }
        }
    }
    if reduced {
        paint_reduced(painter, scene, view, orienting);
    }
    reduced
}

/// The orienting names whose own size is too small to read, drawn at one that
/// is not, where they fit.
///
/// Last, over everything, on a wash of the sheet colour: at this zoom a name
/// sits across wires and parts drawn a fraction of its size, and without the
/// wash it reads as more of them.
fn paint_reduced(painter: &egui::Painter, scene: &Scene, view: &View, orienting: &[Orienting]) {
    let clip = painter.clip_rect();
    let mut laid: Vec<(u8, Rect, Arc<egui::Galley>, bool)> = Vec::new();
    for o in orienting {
        if laid.len() >= MAX_REDUCED {
            break;
        }
        let Some(Shape::Text { x, y, text, anchor, size, bold, color }) =
            scene.items.get(o.item).map(|item| &item.shape)
        else {
            continue;
        };
        if *size as f32 * view.scale >= LEGIBLE {
            continue;
        }
        let px = reduced_size(o.rank);
        let at = view.at(*x, *y) + Vec2::new(0.0, px * DESCENT);
        if !clip.contains(at) {
            continue;
        }
        let galley =
            painter.layout_no_wrap(text.clone(), FontId::proportional(px), colour(*color, 1.0));
        let rect = nudged_inside(align(*anchor).anchor_size(at, galley.size()), clip);
        laid.push((o.rank, rect, galley, *bold));
    }
    let boxes: Vec<(u8, Rect)> = laid.iter().map(|(rank, rect, _, _)| (*rank, *rect)).collect();
    let wash = colour(scene.background, 0.8);
    for i in choose_labels(&boxes, clip, REDUCED_MARGIN) {
        let (_, rect, galley, bold) = &laid[i];
        painter.rect_filled(rect.expand(1.5), 2.0, wash);
        put_text(painter, rect.min, galley.clone(), *bold);
    }
}

// ---------------------------------------------------------------- pointing at a part

/// Where a click on the schematic asks the Source tab to go: a line in one of
/// the design's own files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceAt {
    pub(crate) file: FileId,
    pub(crate) line: u32,
    pub(crate) col: u32,
}

/// What a pointer has to be near to land on a piece of the drawing, in sheet
/// units.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reach {
    /// A filled or closed shape — a part's body, a flag, a branch dot: anywhere
    /// inside its box.
    Inside(Rect),
    /// An open line — a wire, a clock mark: anywhere close to one of its
    /// segments.
    Near(Vec<[Pos2; 2]>),
}

/// What kind of thing the pointer is on, for the words of its tooltip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pointed {
    Part,
    Wire,
    Flag,
}

/// One piece of the drawing a pointer can land on, and the node it stands for:
/// a part itself, a wire's driver, or the driver of a flag's first net.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Target {
    pub(crate) reach: Reach,
    /// Everything the reach covers, to pass over most targets with one test.
    pub(crate) bounds: Rect,
    pub(crate) node: NodeId,
    pub(crate) pointed: Pointed,
}

/// Every piece of a scene a pointer can land on, in drawing order.
///
/// Worked out once per drawing, in sheet units, rather than per frame on
/// screen: a frame then converts one point, the pointer, instead of every
/// shape. Text is left out, since how far it reaches is not known without the
/// fonts — and every text sits on or beside the shape it names, which is.
pub(crate) fn targets(scene: &Scene) -> Vec<Target> {
    let unit = View { origin: Pos2::ZERO, scale: 1.0 };
    let at = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
    scene
        .items
        .iter()
        .filter_map(|item| {
            let (node, pointed) = match &item.what {
                What::Node(id) => (*id, Pointed::Part),
                What::Net { src, .. } => (*src, Pointed::Wire),
                What::Flag { nets, .. } => (nets.first()?.0, Pointed::Flag),
                What::Lane(_) | What::Column { .. } | What::Decoration(_) => return None,
            };
            let reach = match &item.shape {
                Shape::Rect { x, y, w, h, .. } => Reach::Inside(unit.rect(*x, *y, *w, *h)),
                Shape::Circle { cx, cy, r, .. } => Reach::Inside(Rect::from_center_size(
                    at(*cx, *cy),
                    Vec2::splat(*r as f32 * 2.0),
                )),
                Shape::Line { x1, y1, x2, y2, .. } => {
                    Reach::Near(vec![[at(*x1, *y1), at(*x2, *y2)]])
                }
                Shape::Path { cmds, style } => {
                    let subs = subpaths(cmds, &unit);
                    if subs.is_empty() {
                        return None;
                    }
                    if style.fill.is_some() || subs.iter().all(|sub| sub.closed) {
                        let points: Vec<Pos2> =
                            subs.iter().flat_map(|sub| sub.points.iter().copied()).collect();
                        Reach::Inside(Rect::from_points(&points))
                    } else {
                        let mut segments = Vec::new();
                        for sub in &subs {
                            segments.extend(sub.points.windows(2).map(|pair| [pair[0], pair[1]]));
                            if sub.closed
                                && let (Some(first), Some(last)) =
                                    (sub.points.first(), sub.points.last())
                            {
                                segments.push([*last, *first]);
                            }
                        }
                        Reach::Near(segments)
                    }
                }
                Shape::Text { .. } | Shape::RichText { .. } => return None,
            };
            let bounds = match &reach {
                Reach::Inside(rect) => *rect,
                Reach::Near(segments) => {
                    let points: Vec<Pos2> = segments.iter().flatten().copied().collect();
                    Rect::from_points(&points)
                }
            };
            Some(Target { reach, bounds, node, pointed })
        })
        .collect()
}

/// How far `p` is from the segment `ab`.
fn distance_to_segment(p: Pos2, [a, b]: [Pos2; 2]) -> f32 {
    let along = b - a;
    let length = along.length_sq();
    if length == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(along) / length).clamp(0.0, 1.0);
    p.distance(a + along * t)
}

/// Which target a point lands on, given how far off it may be.
///
/// The last drawn is on top, so the search runs backwards. A part wins over a
/// wire whenever both are in reach, wherever in the order they came: wires end
/// on the edges of parts, so a point by an edge is on both, and the reader
/// pointing there means the part.
pub(crate) fn hit(targets: &[Target], at: Pos2, tolerance: f32) -> Option<usize> {
    let mut wire = None;
    for (i, target) in targets.iter().enumerate().rev() {
        if !target.bounds.expand(tolerance).contains(at) {
            continue;
        }
        match &target.reach {
            Reach::Inside(_) => return Some(i),
            Reach::Near(segments) => {
                if wire.is_none()
                    && segments.iter().any(|&s| distance_to_segment(at, s) <= tolerance)
                {
                    wire = Some(i);
                }
            }
        }
    }
    wire
}

/// How far off a part or wire, in screen pixels, a pointer may be and still be
/// on it. A hairline wire is a pixel wide, and no hand is that steady.
const POINT_SLACK: f32 = 4.0;

/// A path as a string that compares equal however Windows happened to spell
/// it: forward slashes, no `\\?\` prefix, `.` and `..` worked out, and the
/// drive letter — or on Windows, the whole path, which is what the file system
/// does — in lower case.
fn path_key(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/UNC/") {
        s = format!("//{rest}");
    } else if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let rooted = s.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in s.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != ".." && !last.ends_with(':')) => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut key = parts.join("/");
    if rooted {
        key.insert(0, '/');
    }
    if cfg!(windows) {
        key.make_ascii_lowercase();
    } else if key.as_bytes().get(1) == Some(&b':') {
        key[..1].make_ascii_lowercase();
    }
    key
}

/// Whether a path names its file from the top of a drive or file system,
/// whichever system wrote it.
fn looks_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with(['/', '\\'])
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// The design's id for the file a Yosys location names, if it is one of the
/// design's files.
///
/// Yosys was handed the files relative to `root`, so a relative name is under
/// it; a header reached through an include path may come back absolute. The
/// design's table holds the canonical spelling, which need not be the one the
/// sources were opened by, so both sides are compared as [`path_key`]s.
pub(crate) fn file_in<'a>(
    files: impl IntoIterator<Item = (FileId, &'a Path)>,
    root: &Path,
    file: &str,
) -> Option<FileId> {
    let full = if looks_absolute(file) {
        file.to_string()
    } else {
        format!("{}/{file}", root.to_string_lossy())
    };
    let wanted = path_key(&full);
    files
        .into_iter()
        .find(|(_, path)| path_key(&path.to_string_lossy()) == wanted)
        .map(|(id, _)| id)
}

/// What the tooltip says about a target, and where a click on it goes.
struct Pointing {
    words: String,
    at: Option<SourceAt>,
}

/// What to call a part in a tooltip.
///
/// A register, a port or a memory is called by its name. A combinational
/// cell's own name is Yosys's — `$flatten\u_fifo.$logic_and$axis_proc.sv:87$70`
/// — which says less than the net it drives, or failing that, what kind of
/// cell it is and in which instance.
fn part_title(node: &Node) -> String {
    if node.kind != NodeKind::Comb {
        return node.name.clone();
    }
    if let Some(net) = node.net.as_deref().filter(|net| !net.is_empty()) {
        return net.to_string();
    }
    let what = match &node.op {
        Some(CellOp::Other(kind)) => kind.trim_start_matches('$').to_string(),
        // `LogicAnd` as Yosys spells the cell: `logic_and`.
        Some(op) => format!("{op:?}").chars().enumerate().fold(String::new(), |mut s, (i, c)| {
            if c.is_ascii_uppercase() && i > 0 {
                s.push('_');
            }
            s.push(c.to_ascii_lowercase());
            s
        }),
        None => "logic".to_string(),
    };
    match node.written_in.as_deref().filter(|w| !w.is_empty()) {
        Some(instance) => format!("{what} in {instance}"),
        None => what,
    }
}

fn pointing(target: &Target, nodes: &[Node], files: &FileTable, root: &Path) -> Pointing {
    let Some(node) = nodes.get(target.node) else {
        return Pointing { words: "a part the netlist does not have".into(), at: None };
    };
    let part = part_title(node);
    let name = match target.pointed {
        Pointed::Part => part,
        Pointed::Wire => format!("wire from {part}"),
        Pointed::Flag => format!("net label — from {part}"),
    };
    let Some((file, line, col)) = node.src.as_deref().and_then(src_location) else {
        return Pointing { words: format!("{name}\nno source line recorded"), at: None };
    };
    let shown = Path::new(file)
        .file_name()
        .map_or_else(|| file.to_string(), |n| n.to_string_lossy().into_owned());
    match file_in(files.iter(), root, file) {
        Some(file) => Pointing {
            words: format!("{name}\n{shown}:{line} — click to show it in Source"),
            at: Some(SourceAt { file, line, col }),
        },
        None => Pointing {
            words: format!("{name}\n{file}:{line} (not one of the design's files)"),
            at: None,
        },
    }
}

/// The ring around what the pointer is on. A fixed blue rather than the
/// theme's, because the sheet is white in every theme.
const POINTED: Color32 = Color32::from_rgb(0x1f, 0x6f, 0xd1);

fn paint_pointed(painter: &egui::Painter, target: &Target, view: &View) {
    let stroke = Stroke::new(1.5, POINTED);
    match &target.reach {
        Reach::Inside(rect) => {
            let on_screen = view.rect(
                rect.min.x as f64,
                rect.min.y as f64,
                rect.width() as f64,
                rect.height() as f64,
            );
            painter.rect_stroke(on_screen.expand(2.0), 2.0, stroke, egui::StrokeKind::Outside);
        }
        Reach::Near(segments) => {
            for [a, b] in segments {
                painter.line_segment(
                    [view.at(a.x as f64, a.y as f64), view.at(b.x as f64, b.y as f64)],
                    Stroke::new(2.0, POINTED),
                );
            }
        }
    }
}

// ---------------------------------------------------------------- the pane

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Building(Receiver<Result<Ready, Problem>>),
    Ready(Arc<Ready>),
    Failed(Problem),
}

/// What is on screen: which instances it was drawn for, and the drawing or
/// why there is none.
struct Drawn {
    picks: Vec<String>,
    scene: Result<Scene, String>,
    /// What in it a pointer can land on. See [`targets`].
    targets: Vec<Target>,
    /// Which of its texts still show when zoomed out. See [`orienting`].
    orienting: Vec<Orienting>,
}

/// The Schematic tab's state.
pub(crate) struct SchematicPane {
    /// Which read of the design the state belongs to. A schematic of a design
    /// that has since been read again is a picture of something else.
    read_id: Option<u64>,
    state: State,
    placement: Placement,
    drawn: Option<Drawn>,
    /// Whether the drawing narrows to what the block diagram has selected.
    pub(crate) follow: bool,
    /// Whether the last frame left text out for being too small. The strip is
    /// drawn before the picture, so it goes by the frame before.
    reduced: bool,
}

impl Default for SchematicPane {
    fn default() -> Self {
        Self {
            read_id: None,
            state: State::Idle,
            placement: Placement::default(),
            drawn: None,
            follow: true,
            reduced: false,
        }
    }
}

impl SchematicPane {
    /// The schematic, if one is built for this read of the design.
    pub(crate) fn ready(&self, read_id: u64) -> Option<Arc<Ready>> {
        match (&self.state, self.read_id) {
            (State::Ready(ready), Some(id)) if id == read_id => Some(ready.clone()),
            _ => None,
        }
    }

    fn start(&mut self, ctx: &egui::Context, read_id: u64, job: Job) {
        let (sender, receiver) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = build(&job);
            // The window may have been closed; nobody left to tell is fine.
            let _ = sender.send(outcome);
            ctx.request_repaint();
        });
        self.read_id = Some(read_id);
        self.state = State::Building(receiver);
        self.drawn = None;
        self.placement.refit();
    }

    /// Draws the tab. `picks` are the RTLScope instance paths the block
    /// diagram is pointing at; empty means the whole design. `files` is the
    /// design's file table, which a part's source line has to be found in.
    ///
    /// Says where in the source a click on the drawing asked to go.
    pub(crate) fn ui(
        &mut self,
        ui: &mut Ui,
        read_id: u64,
        job: impl FnOnce() -> Job,
        picks: Vec<String>,
        files: &FileTable,
    ) -> Option<SourceAt> {
        if self.read_id != Some(read_id) && !matches!(self.state, State::Building(_)) {
            self.start(ui.ctx(), read_id, job());
            self.ui_waiting(ui);
            return None;
        }
        if let State::Building(receiver) = &self.state {
            match receiver.try_recv() {
                Ok(Ok(ready)) => self.state = State::Ready(Arc::new(ready)),
                Ok(Err(problem)) => self.state = State::Failed(problem),
                Err(TryRecvError::Empty) => {
                    self.ui_waiting(ui);
                    return None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.state = State::Failed(Problem::plain(
                        "building the schematic stopped without an answer",
                    ))
                }
            }
            // A read that landed while Yosys ran is built again next frame.
        }
        let mut rebuild = false;
        let mut clicked = None;
        match &self.state {
            State::Ready(ready) => {
                let ready = ready.clone();
                (rebuild, clicked) = self.ui_ready(ui, &ready, picks, files);
            }
            State::Failed(problem) => {
                let problem = problem.clone();
                rebuild = ui_failed(ui, &problem);
            }
            State::Idle | State::Building(_) => {}
        }
        if rebuild {
            // Forgetting which read it was for is what asks for it again.
            self.read_id = None;
            self.state = State::Idle;
            ui.ctx().request_repaint();
        }
        clicked
    }

    fn ui_waiting(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("running Yosys for the schematic…");
        });
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }

    /// The drawing, with a strip above it. Says whether a rebuild was asked
    /// for, and where in the source a click asked to go.
    fn ui_ready(
        &mut self,
        ui: &mut Ui,
        ready: &Ready,
        picks: Vec<String>,
        files: &FileTable,
    ) -> (bool, Option<SourceAt>) {
        let schematic = &ready.built.schematic;
        let picks = if self.follow { picks } else { Vec::new() };
        if self.drawn.as_ref().is_none_or(|drawn| drawn.picks != picks) {
            let scene = if picks.is_empty() {
                Ok(schematic.scene())
            } else {
                let mut chosen: Vec<Pick> = Vec::new();
                let mut missing: Vec<&str> = Vec::new();
                for pick in &picks {
                    let found = yosys_paths(pick, schematic.instances());
                    if found.is_empty() {
                        missing.push(pick);
                    }
                    chosen.extend(found.into_iter().map(Pick::tree));
                }
                if missing.is_empty() {
                    schematic.scene_of(&Selection::from_picks(chosen)).map_err(|e| {
                        rtlscope_docs::schematic::problem_of(&e, &ready.root).to_string()
                    })
                } else {
                    Err(format!(
                        "`{}` is not in the Yosys netlist under that name, so it cannot be drawn \
                         on its own. Untick `follow the diagram` to see the whole design.",
                        missing.join("`, `")
                    ))
                }
            };
            let (targets, orienting) = match &scene {
                Ok(scene) => (targets(scene), orienting(scene, &schematic.netlist.nodes)),
                Err(_) => (Vec::new(), Vec::new()),
            };
            self.drawn = Some(Drawn { picks: picks.clone(), scene, targets, orienting });
            self.placement.refit();
        }

        let mut rebuild = false;
        ui.horizontal(|ui| {
            if ui
                .button("rebuild")
                .on_hover_text("Run Yosys again on the sources as they are now")
                .clicked()
            {
                rebuild = true;
            }
            ui.checkbox(&mut self.follow, "follow the diagram")
                .on_hover_text("Draw only the instance selected or entered in the block diagram");
            if ui.button("fit").clicked() {
                self.placement.refit();
            }
            let shown = match picks.as_slice() {
                [] => "the whole design".to_string(),
                some => some.join(", "),
            };
            ui.label(RichText::new(shown).weak());
            if self.reduced {
                ui.label(RichText::new("· zoom in for pin and net names").weak().small());
            }
        });
        let warnings: Vec<String> =
            ready.built.notes.iter().cloned().chain(ready.built.schematic.warnings()).collect();
        if !warnings.is_empty() {
            ui.collapsing(format!("{} note(s)", warnings.len()), |ui| {
                for w in &warnings {
                    ui.label(RichText::new(w).small());
                }
            });
        }

        let Some(drawn) = self.drawn.as_ref() else { return (rebuild, None) };
        let mut clicked = None;
        match &drawn.scene {
            Err(why) => {
                crate::views::empty_state(ui, "nothing to draw", why);
            }
            Ok(scene) => {
                let viewport = ui.available_rect_before_wrap();
                let background = ui.allocate_rect(viewport, Sense::click_and_drag());
                let sheet = Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(scene.width as f32, scene.height as f32),
                );
                let mut view = self.placement.view(viewport, sheet.expand(8.0), ZOOM_MAX.min(1.5));
                if view.steer(ui, &background) || background.double_clicked() {
                    if background.double_clicked() {
                        self.placement.refit();
                        view = self.placement.view(viewport, sheet.expand(8.0), 1.5);
                    }
                    ui.ctx().request_repaint();
                }
                self.placement.remember(&view, viewport);
                let painter = ui.painter_at(viewport);
                painter.rect_filled(viewport, 0.0, ui.visuals().extreme_bg_color);
                let reduced = paint(&painter, scene, &view, &drawn.orienting);
                if reduced != self.reduced {
                    self.reduced = reduced;
                    ui.ctx().request_repaint();
                }

                // What the pointer is on, unless it is busy moving the drawing.
                let on = background
                    .hover_pos()
                    .filter(|_| !background.dragged())
                    .and_then(|at| {
                        let at = ((at - view.origin) / view.scale).to_pos2();
                        hit(&drawn.targets, at, POINT_SLACK / view.scale)
                    })
                    .map(|i| &drawn.targets[i]);
                if let Some(target) = on {
                    paint_pointed(&painter, target, &view);
                    let said = pointing(target, &schematic.netlist.nodes, files, &ready.root);
                    if said.at.is_some() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    // Not on the second click of a double-click, which fits
                    // the drawing; the first one has already gone to the line.
                    if background.clicked() && !background.double_clicked() {
                        clicked = said.at;
                    }
                    background.on_hover_text_at_pointer(said.words);
                }
            }
        }
        (rebuild, clicked)
    }
}

/// Why there is no schematic, and what Yosys said. Says whether a rebuild was
/// asked for.
fn ui_failed(ui: &mut Ui, problem: &Problem) -> bool {
    let mut rebuild = false;
    if ui.button("rebuild").on_hover_text("Run Yosys again").clicked() {
        rebuild = true;
    }
    // On a line of its own, so a long reason wraps to the pane rather than
    // running off its edge.
    ui.label(RichText::new(&problem.message).strong());
    if let Some(detail) = &problem.detail {
        ui.label(RichText::new(detail).small());
    }
    if let Some(log) = &problem.yosys_log {
        ui.horizontal(|ui| {
            if ui.button("copy Yosys's output").clicked() {
                ui.ctx().copy_text(log.clone());
            }
            if ui.button("save it…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("yosys.log")
                    .set_title("Save Yosys's output")
                    .save_file()
            {
                let _ = std::fs::write(path, log);
            }
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(RichText::new(log).monospace().small());
        });
    }
    rebuild
}

// ---------------------------------------------------------------- the design document

/// What "write design document…" was asked to do.
pub(crate) struct DocJob {
    pub(crate) job: Job,
    /// The base folder: `docs/spec/` and `docs/design/<top>/` go under it.
    pub(crate) root: PathBuf,
    /// The recording open in the window, to play the state machines against.
    pub(crate) dump: Option<PathBuf>,
    /// The schematic already built for this design, so Yosys need not run twice.
    pub(crate) built: Option<Arc<Ready>>,
}

/// Writes the specification and the design document. Slow when Yosys has to
/// run, so it is called off the UI thread.
pub(crate) fn write_docs(doc: &DocJob) -> Result<rtlscope_docs::Written, String> {
    let (read, _) = read(&doc.job).map_err(|p| p.message)?;
    std::fs::create_dir_all(&doc.root)
        .map_err(|e| format!("cannot make {}: {e}", doc.root.display()))?;
    let project = rtlscope_docs::Project {
        root: &doc.root,
        read: &read,
        include_dirs: &doc.job.options.include_paths,
    };
    let built = doc.built.as_ref().map(|ready| &ready.built);
    rtlscope_docs::write_both(&project, &doc.job.tools, doc.dump.as_deref(), built)
        .map_err(|e| format!("{e:#}"))
}

/// The one line the status bar says about what was written.
pub(crate) fn said(written: &rtlscope_docs::Written, root: &Path) -> String {
    let mut parts = Vec::new();
    match (&written.spec, &written.spec_problem) {
        (Some(spec), _) => parts.push(format!("specification: {} page(s)", spec.pages)),
        (None, Some(problem)) => parts.push(format!("no specification: {}", problem.message)),
        (None, None) => {}
    }
    match (&written.output, &written.problem) {
        (Some(output), _) => parts.push(format!(
            "design document: {} chapter(s) at {}",
            output.lanes.len(),
            root.join(&written.places.html).display()
        )),
        (None, Some(problem)) => parts.push(format!("no design document: {}", problem.message)),
        (None, None) => {}
    }
    parts.join(" — ")
}

/// Opens a file in whatever the system opens it with — the browser, for HTML.
pub(crate) fn open_in_system(path: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtl2sch::scene::LineCap;

    fn view() -> View {
        View { origin: Pos2::new(10.0, 20.0), scale: 2.0 }
    }

    fn style(fill: Option<u32>, stroke: Option<u32>) -> Style {
        Style {
            fill: fill.map(Color::hex),
            stroke: stroke.map(Color::hex),
            stroke_width: 1.5,
            opacity: 1.0,
            cap: LineCap::Butt,
        }
    }

    #[test]
    fn a_rect_lands_where_the_view_puts_it_with_its_colours() {
        let shape = Shape::Rect {
            x: 5.0,
            y: 5.0,
            w: 10.0,
            h: 4.0,
            rx: 1.0,
            style: style(Some(0xeaf2fb), Some(0x111111)),
        };
        let shapes = geometry(&shape, &view());
        let [egui::Shape::Rect(rect)] = shapes.as_slice() else { panic!("{shapes:?}") };
        assert_eq!(rect.rect, Rect::from_min_size(Pos2::new(20.0, 30.0), Vec2::new(20.0, 8.0)));
        assert_eq!(rect.fill, Color32::from_rgb(0xea, 0xf2, 0xfb));
        assert_eq!(rect.stroke.color, Color32::from_rgb(0x11, 0x11, 0x11));
        assert_eq!(rect.stroke.width, 3.0, "the width scales with the zoom");
    }

    #[test]
    fn a_closed_path_is_a_polygon_and_an_open_one_a_polyline() {
        let triangle = vec![
            PathCmd::MoveTo(0.0, 0.0),
            PathCmd::LineTo(10.0, 0.0),
            PathCmd::LineTo(5.0, 5.0),
            PathCmd::Close,
        ];
        let subs = subpaths(&triangle, &view());
        assert_eq!(subs.len(), 1);
        assert!(subs[0].closed);
        assert_eq!(
            subs[0].points,
            vec![Pos2::new(10.0, 20.0), Pos2::new(30.0, 20.0), Pos2::new(20.0, 30.0)]
        );

        let wire = vec![
            PathCmd::MoveTo(0.0, 0.0),
            PathCmd::LineTo(0.0, 10.0),
            PathCmd::LineTo(10.0, 10.0),
        ];
        let shapes =
            geometry(&Shape::Path { cmds: wire, style: style(None, Some(0x1a1a1a)) }, &view());
        let [egui::Shape::Path(path)] = shapes.as_slice() else { panic!("{shapes:?}") };
        assert!(!path.closed);
        assert_eq!(path.points.len(), 3);
        assert_eq!(path.fill, Color32::TRANSPARENT);
    }

    #[test]
    fn two_moves_make_two_subpaths() {
        let cmds = vec![
            PathCmd::MoveTo(0.0, 0.0),
            PathCmd::LineTo(1.0, 0.0),
            PathCmd::MoveTo(5.0, 5.0),
            PathCmd::LineTo(6.0, 5.0),
        ];
        assert_eq!(subpaths(&cmds, &view()).len(), 2);
    }

    #[test]
    fn an_arc_ends_where_it_says_and_bulges_the_way_it_sweeps() {
        // A half circle of radius 5 from (0,0) to (10,0). With y downwards, a
        // positive sweep turns clockwise on screen: from the left end that
        // goes up, to y = -5; the other way goes down, to y = +5.
        let up = arc_points((0.0, 0.0), 5.0, 5.0, 0.0, false, true, (10.0, 0.0));
        assert_eq!(*up.last().unwrap(), (10.0, 0.0));
        let down = arc_points((0.0, 0.0), 5.0, 5.0, 0.0, false, false, (10.0, 0.0));
        let mid = |points: &[(f64, f64)]| points[ARC_STEPS / 2 - 1];
        assert!((mid(&up).1 + 5.0).abs() < 0.01, "{:?}", mid(&up));
        assert!((mid(&down).1 - 5.0).abs() < 0.01, "{:?}", mid(&down));
    }

    #[test]
    fn a_quadratic_curve_passes_through_its_ends() {
        let cmds =
            vec![PathCmd::MoveTo(0.0, 0.0), PathCmd::QuadTo { cx: 5.0, cy: 10.0, x: 10.0, y: 0.0 }];
        let subs = subpaths(&cmds, &View { origin: Pos2::ZERO, scale: 1.0 });
        let points = &subs[0].points;
        assert_eq!(points.first(), Some(&Pos2::new(0.0, 0.0)));
        assert_eq!(points.last(), Some(&Pos2::new(10.0, 0.0)));
        assert!(points.iter().any(|p| p.y > 4.0), "it bends towards the control point");
    }

    fn instance(path: &str) -> rtl2sch::Instance {
        rtl2sch::Instance {
            path: path.into(),
            module: "m".into(),
            base_module: "m".into(),
            parent: ".".into(),
        }
    }

    #[test]
    fn names_that_agree_are_taken_as_they_are() {
        let yosys = [instance("u_dp"), instance("u_dp.u_mul"), instance("g_pipe[0].u_reg")];
        assert_eq!(yosys_paths("u_dp", &yosys), ["u_dp"]);
        assert_eq!(yosys_paths("g_pipe[0].u_reg", &yosys), ["g_pipe[0].u_reg"]);
        assert!(yosys_paths("u_nope", &yosys).is_empty());
    }

    #[test]
    fn an_unlabelled_generate_and_an_array_are_found_under_yosys_names() {
        let yosys = [
            instance("genblk1[0].u_un"),
            instance("genblk1[1].u_un"),
            instance("u_lane[0]"),
            instance("u_lane[1]"),
        ];
        assert_eq!(yosys_paths("u_un", &yosys), ["genblk1[0].u_un", "genblk1[1].u_un"]);
        assert_eq!(yosys_paths("u_lane", &yosys), ["u_lane[0]", "u_lane[1]"]);
        assert!(!is_anonymous_block("genblkx"));
        assert!(is_anonymous_block("genblk12"));
    }

    #[test]
    fn the_folder_sources_share_is_their_deepest_common_one() {
        let root = std::env::temp_dir();
        let a = root.join("p").join("rtl").join("a.sv");
        let b = root.join("p").join("rtl").join("sub").join("b.sv");
        assert_eq!(common_folder(&[a.clone(), b]), root.join("p").join("rtl"));
        assert_eq!(common_folder(&[a]), root.join("p").join("rtl"));
    }

    /// axis_proc, which rtl2doc's own tests use, copied somewhere of its own.
    fn axis_proc(name: &str) -> (PathBuf, Job) {
        let dir = std::env::temp_dir().join(format!("rtlscope-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rtl")).unwrap();
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../rtl2doc/tests/fixtures/axis_proc.sv");
        std::fs::copy(source, dir.join("rtl/axis_proc.sv")).unwrap();
        let job = Job {
            paths: vec![dir.join("rtl/axis_proc.sv")],
            options: ParseOptions::default(),
            top: Some("axis_proc".into()),
            tools: rtlscope_docs::Tools::default(),
        };
        (dir, job)
    }

    /// What `design document…` runs, with a schematic the tab built first so
    /// Yosys runs once. Needs Yosys; passes with a note on a machine without.
    #[test]
    fn the_design_document_is_written_from_the_schematic_the_tab_built() {
        if rtl2sch::frontend::yosys::locate(None).is_none() {
            eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
            return;
        }
        let (dir, job) = axis_proc("docs");
        let ready = build(&job).unwrap_or_else(|p| panic!("{}: {:?}", p.message, p.detail));
        assert_eq!(ready.root, dir.join("rtl"), "paths are relative to where the sources are");
        let paths: Vec<&str> =
            ready.built.schematic.instances().iter().map(|i| i.path.as_str()).collect();
        assert!(paths.contains(&"u_dp"), "{paths:?}");
        assert!(
            ready.built.schematic.scene_of(&Selection::from_picks([Pick::tree("u_dp")])).is_ok()
        );

        let doc = DocJob { job, root: dir.clone(), dump: None, built: Some(Arc::new(ready)) };
        let written = write_docs(&doc).expect("written");
        assert!(written.complete(), "{:?} / {:?}", written.problem, written.spec_problem);
        assert!(dir.join("docs/design/axis_proc/index.html").is_file());
        assert!(dir.join("docs/spec/index.md").is_file());
        assert!(said(&written, &dir).contains("design document"), "{}", said(&written, &dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The schematic the tab draws for axis_proc, and the design's file table
    /// it has to find source lines in. Needs Yosys.
    #[test]
    fn every_named_part_of_a_real_drawing_has_one_orienting_name_and_a_line() {
        if rtl2sch::frontend::yosys::locate(None).is_none() {
            eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
            return;
        }
        let (dir, job) = axis_proc("orienting");
        let ready = build(&job).unwrap_or_else(|p| panic!("{}: {:?}", p.message, p.detail));
        let (read, _) = read(&job).unwrap_or_else(|p| panic!("{}", p.message));
        let files = &read.design.as_ref().expect("read").files;
        let schematic = &ready.built.schematic;
        let nodes = &schematic.netlist.nodes;
        let scene = schematic.scene();

        let found = orienting(&scene, nodes);
        assert!(found.windows(2).all(|w| w[0].rank <= w[1].rank), "best first");
        assert!(found.iter().any(|o| o.rank == 1), "the lanes are named");
        // One name per register, port, memory and state machine drawn: the
        // rule picks the name and none of the pins.
        let drawn: std::collections::BTreeSet<NodeId> = scene
            .items
            .iter()
            .filter_map(|item| match item.what {
                What::Node(id) if nodes[id].kind != NodeKind::Comb => Some(id),
                _ => None,
            })
            .collect();
        for id in &drawn {
            let names: Vec<&Orienting> =
                found.iter().filter(|o| scene.items[o.item].what == What::Node(*id)).collect();
            assert_eq!(names.len(), 1, "{}: {names:?}", nodes[*id].name);
            let Shape::Text { text, .. } = &scene.items[names[0].item].shape else {
                panic!("not a text")
            };
            assert!(text.contains(nodes[*id].name.rsplit('.').next().unwrap()), "{text}");
        }

        // Every part can be pointed at, and a register's line is in the design.
        let targets = targets(&scene);
        for id in &drawn {
            assert!(
                targets.iter().any(|t| t.node == *id && matches!(t.reach, Reach::Inside(_))),
                "{} cannot be pointed at",
                nodes[*id].name
            );
        }
        let register =
            drawn.iter().find(|id| nodes[**id].kind == NodeKind::Ff).expect("a register");
        let target = targets.iter().find(|t| t.node == *register).unwrap();
        let said = pointing(target, nodes, files, &ready.root);
        let at = said.at.unwrap_or_else(|| panic!("no line: {}", said.words));
        assert!(files.path(at.file).unwrap().ends_with("axis_proc.sv"));
        assert!(at.line > 1 && at.col >= 1, "{at:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn part(x: f32, y: f32, w: f32, h: f32, node: NodeId) -> Target {
        let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
        Target { reach: Reach::Inside(rect), bounds: rect, node, pointed: Pointed::Part }
    }

    fn wire(points: &[(f32, f32)], node: NodeId) -> Target {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| Pos2::new(x, y)).collect();
        Target {
            reach: Reach::Near(points.windows(2).map(|p| [p[0], p[1]]).collect()),
            bounds: Rect::from_points(&points),
            node,
            pointed: Pointed::Wire,
        }
    }

    /// A part from (10,10) to (30,20), and a wire into its right edge,
    /// listed before it as rtl2sch draws them.
    fn part_and_wire() -> Vec<Target> {
        vec![wire(&[(60.0, 15.0), (30.0, 15.0)], 7), part(10.0, 10.0, 20.0, 10.0, 3)]
    }

    #[test]
    fn a_point_on_a_part_or_a_wire_lands_on_it() {
        let targets = part_and_wire();
        assert_eq!(hit(&targets, Pos2::new(20.0, 15.0), 2.0), Some(1));
        assert_eq!(hit(&targets, Pos2::new(45.0, 15.0), 2.0), Some(0));
        assert_eq!(targets[0].node, 7);
    }

    #[test]
    fn the_tolerance_is_inclusive_and_no_wider() {
        let targets = part_and_wire();
        assert_eq!(hit(&targets, Pos2::new(45.0, 17.0), 2.0), Some(0), "2 off a wire");
        assert_eq!(hit(&targets, Pos2::new(45.0, 17.5), 2.0), None, "2.5 off a wire");
        assert_eq!(hit(&targets, Pos2::new(8.0, 15.0), 2.0), Some(1), "2 off a part");
        assert_eq!(hit(&targets, Pos2::new(7.5, 15.0), 2.0), None, "2.5 off a part");
        // Past the end of a wire is measured to its end, not along its line.
        assert_eq!(hit(&targets, Pos2::new(63.0, 15.0), 2.0), None);
    }

    #[test]
    fn a_part_beats_a_wire_whichever_is_drawn_on_top() {
        let mut targets = part_and_wire();
        // By the part's edge, on the wire's end: both reach.
        let edge = Pos2::new(31.0, 15.0);
        assert_eq!(hit(&targets, edge, 2.0), Some(1));
        targets.reverse();
        assert_eq!(hit(&targets, edge, 2.0), Some(0), "still the part");
    }

    #[test]
    fn of_two_parts_the_one_drawn_last_wins() {
        let targets = vec![part(0.0, 0.0, 20.0, 20.0, 1), part(10.0, 10.0, 20.0, 20.0, 2)];
        assert_eq!(hit(&targets, Pos2::new(15.0, 15.0), 0.0), Some(1));
        assert_eq!(hit(&targets, Pos2::new(5.0, 5.0), 0.0), Some(0));
    }

    #[test]
    fn empty_sheet_is_nothing() {
        assert_eq!(hit(&part_and_wire(), Pos2::new(45.0, 40.0), 2.0), None);
        assert_eq!(hit(&[], Pos2::ZERO, 2.0), None);
    }

    #[test]
    fn a_scene_gives_targets_for_parts_wires_and_flags_but_not_text_or_lanes() {
        let item = |what: What, shape: Shape| rtl2sch::scene::Item { what, shape };
        let filled = style(Some(0xffffff), Some(0x111111));
        let line = style(None, Some(0x1a1a1a));
        let scene = Scene {
            width: 100.0,
            height: 100.0,
            background: Color::WHITE,
            items: vec![
                item(
                    What::Lane("u_a".into()),
                    Shape::Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0, rx: 0.0, style: filled },
                ),
                item(
                    What::Net { src: 4, pin: "Q".into() },
                    Shape::Path {
                        cmds: vec![
                            PathCmd::MoveTo(30.0, 15.0),
                            PathCmd::LineTo(50.0, 15.0),
                            PathCmd::LineTo(50.0, 40.0),
                        ],
                        style: line,
                    },
                ),
                item(
                    What::Flag {
                        nets: vec![(9, "Y".into()), (2, "Q".into())],
                        boundary: None,
                        title: None,
                    },
                    Shape::Path {
                        cmds: vec![
                            PathCmd::MoveTo(60.0, 33.0),
                            PathCmd::LineTo(80.0, 33.0),
                            PathCmd::LineTo(86.0, 40.0),
                            PathCmd::LineTo(80.0, 47.0),
                            PathCmd::LineTo(60.0, 47.0),
                            PathCmd::Close,
                        ],
                        style: filled,
                    },
                ),
                item(
                    What::Node(4),
                    Shape::Rect { x: 10.0, y: 10.0, w: 20.0, h: 10.0, rx: 0.0, style: filled },
                ),
                item(
                    What::Node(4),
                    Shape::Text {
                        x: 20.0,
                        y: 6.0,
                        text: "r".into(),
                        anchor: Anchor::Middle,
                        size: 11.0,
                        bold: true,
                        color: Color::BLACK,
                    },
                ),
            ],
        };
        let found = targets(&scene);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!((found[0].node, found[0].pointed), (4, Pointed::Wire));
        let Reach::Near(segments) = &found[0].reach else { panic!("{:?}", found[0].reach) };
        assert_eq!(segments.len(), 2);
        assert_eq!((found[1].node, found[1].pointed), (9, Pointed::Flag), "the first net's driver");
        assert_eq!(
            found[1].reach,
            Reach::Inside(Rect::from_min_max(Pos2::new(60.0, 33.0), Pos2::new(86.0, 47.0)))
        );
        assert_eq!((found[2].node, found[2].pointed), (4, Pointed::Part));
        // In sheet units, so a hit test needs only the pointer converted.
        assert_eq!(hit(&found, Pos2::new(20.0, 15.0), 1.0), Some(2));
        assert_eq!(hit(&found, Pos2::new(50.0, 30.0), 1.0), Some(0));
    }

    fn table() -> Vec<(FileId, PathBuf)> {
        vec![
            (FileId(0), PathBuf::from(r"C:\work\rtl\top.sv")),
            (FileId(1), PathBuf::from(r"\\?\C:\work\inc\defs.svh")),
            (FileId(2), PathBuf::from("D:/other/top.sv")),
        ]
    }

    fn find(root: &str, file: &str) -> Option<FileId> {
        let table = table();
        file_in(table.iter().map(|(id, p)| (*id, p.as_path())), Path::new(root), file)
    }

    #[test]
    fn a_yosys_file_is_found_however_its_path_is_spelled() {
        assert_eq!(find(r"C:\work\rtl", "top.sv"), Some(FileId(0)), "relative to the root");
        assert_eq!(find("c:/work/rtl", "top.sv"), Some(FileId(0)), "drive letter and slashes");
        assert_eq!(find(r"\\?\C:\work\rtl", "./top.sv"), Some(FileId(0)), "a verbatim root");
        assert_eq!(find(r"C:\work\rtl", "../inc/defs.svh"), Some(FileId(1)), "up and over");
        assert_eq!(find(r"C:\x", "c:/work/inc/defs.svh"), Some(FileId(1)), "absolute");
        assert_eq!(find(r"C:\x", r"D:\other\top.sv"), Some(FileId(2)));
    }

    #[test]
    fn a_file_the_design_does_not_have_is_not_found() {
        assert_eq!(find(r"C:\work\rtl", "other.sv"), None);
        assert_eq!(find(r"C:\work", "top.sv"), None, "the same name elsewhere is another file");
        assert_eq!(find(r"C:\work\rtl", "/usr/share/yosys/include/x.svh"), None);
    }

    #[test]
    fn path_keys_agree_across_slashes_prefixes_and_drive_case() {
        assert_eq!(path_key(r"\\?\C:\a\b.sv"), path_key("c:/a/b.sv"));
        assert_eq!(path_key(r"C:\a\.\x\..\b.sv"), path_key("C:/a/b.sv"));
        assert_eq!(path_key(r"\\?\UNC\srv\share\a.sv"), path_key(r"\\srv\share\a.sv"));
        assert_ne!(path_key("C:/a/b.sv"), path_key("C:/a/c.sv"));
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    const CLIP: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(200.0, 100.0) };

    #[test]
    fn a_better_ranked_label_wins_a_collision() {
        let boxes = [(4, rect(10.0, 10.0, 50.0, 10.0)), (1, rect(30.0, 12.0, 50.0, 10.0))];
        assert_eq!(choose_labels(&boxes, CLIP, 3.0), vec![1]);
    }

    #[test]
    fn labels_apart_all_survive_best_first_then_in_order() {
        let boxes = [
            (4, rect(10.0, 10.0, 30.0, 10.0)),
            (2, rect(10.0, 40.0, 30.0, 10.0)),
            (4, rect(100.0, 10.0, 30.0, 10.0)),
            (4, rect(100.0, 40.0, 30.0, 10.0)),
        ];
        assert_eq!(choose_labels(&boxes, CLIP, 3.0), vec![1, 0, 2, 3]);
        // The same set again comes back the same, so nothing flickers.
        assert_eq!(choose_labels(&boxes, CLIP, 3.0), vec![1, 0, 2, 3]);
    }

    #[test]
    fn a_label_too_close_or_out_of_view_is_dropped() {
        let boxes = [
            (3, rect(10.0, 10.0, 30.0, 10.0)),
            // 2 apart, inside a margin of 3.
            (3, rect(42.0, 10.0, 30.0, 10.0)),
            // Half off the right edge.
            (0, rect(190.0, 50.0, 30.0, 10.0)),
        ];
        assert_eq!(choose_labels(&boxes, CLIP, 3.0), vec![0]);
        assert_eq!(choose_labels(&boxes, CLIP, 1.0), vec![0, 1]);
    }

    #[test]
    fn a_label_past_an_edge_is_moved_just_inside() {
        assert_eq!(nudged_inside(rect(-5.0, 95.0, 30.0, 10.0), CLIP), rect(0.0, 90.0, 30.0, 10.0));
        assert_eq!(nudged_inside(rect(50.0, 50.0, 30.0, 10.0), CLIP), rect(50.0, 50.0, 30.0, 10.0));
    }

    #[test]
    fn only_orienting_texts_rank_and_a_part_name_is_told_from_its_pins() {
        let nodes = vec![
            Node::new("r", NodeKind::Ff, "u_a.count"),
            Node::new("f", NodeKind::Fsm, "u_a.state"),
            Node::new("in:go", NodeKind::In, "go"),
            Node::new("$add", NodeKind::Comb, "$add$1"),
        ];
        let rank = |what: What, size: f64, bold: bool| orienting_rank(&what, size, bold, &nodes);
        assert_eq!(rank(What::Decoration(Decoration::Title), 16.0, true), Some(0));
        assert_eq!(rank(What::Lane("u_a".into()), 13.0, true), Some(1));
        assert_eq!(rank(What::Column { index: 0, zone: 1 }, 11.0, true), Some(2));
        assert_eq!(rank(What::Node(1), 11.0, true), Some(3), "a state machine's name");
        assert_eq!(rank(What::Node(0), 11.0, true), Some(4), "a register's name");
        assert_eq!(rank(What::Node(2), 11.0, true), Some(4), "a port's name");
        assert_eq!(rank(What::Node(0), 10.0, false), None, "a register's pin");
        assert_eq!(rank(What::Node(0), 9.0, false), None, "its width and reset");
        assert_eq!(rank(What::Node(1), 10.0, true), None, "a state machine's title");
        assert_eq!(rank(What::Node(3), 11.0, false), None, "a comparison's text");
        assert_eq!(rank(What::Node(3), 17.0, true), None, "nothing on logic");
        assert_eq!(rank(What::Net { src: 0, pin: "Q".into() }, 9.0, false), None);
        assert_eq!(rank(What::Decoration(Decoration::Legend), 11.0, false), None);
    }

    #[test]
    fn logic_is_called_by_its_net_or_its_kind_not_its_yosys_name() {
        let mut and = Node::new("$and", NodeKind::Comb, r"$flatten\u_f.$logic_and$a.sv:8$7");
        and.op = Some(CellOp::LogicAnd);
        and.written_in = Some("u_f".into());
        assert_eq!(part_title(&and), "logic_and in u_f");
        and.net = Some("u_f.both".into());
        assert_eq!(part_title(&and), "u_f.both");
        assert_eq!(part_title(&Node::new("r", NodeKind::Ff, "u_f.wp")), "u_f.wp");
    }

    /// Without Yosys the tab says so rather than drawing nothing.
    #[test]
    fn a_missing_yosys_is_said_not_drawn() {
        let (dir, mut job) = axis_proc("noyosys");
        job.tools.yosys = Some(dir.join("no-such-yosys.exe"));
        let Err(problem) = build(&job) else { panic!("built without a Yosys") };
        assert!(!problem.message.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
