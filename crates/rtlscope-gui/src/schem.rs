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
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use rtl2sch::scene::{Anchor, Color, PathCmd, Shape, Style};
use rtl2sch::{Pick, Scene, Selection};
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

/// Paints a whole scene into `painter`, on its own white sheet.
///
/// The sheet is the scene's and not the theme's: rtl2sch chose its lane
/// tints and ink against white, and a schematic re-coloured for a dark ground
/// would be a different drawing from the one the design document prints.
pub(crate) fn paint(painter: &egui::Painter, scene: &Scene, view: &View) {
    let sheet = view.rect(0.0, 0.0, scene.width, scene.height);
    painter.rect_filled(sheet, 0.0, colour(scene.background, 1.0));
    let clip = painter.clip_rect();
    for item in &scene.items {
        match &item.shape {
            Shape::Text { x, y, text, anchor, size, bold, color } => {
                let px = *size as f32 * view.scale;
                if px < LEGIBLE {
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
}

impl Default for SchematicPane {
    fn default() -> Self {
        Self {
            read_id: None,
            state: State::Idle,
            placement: Placement::default(),
            drawn: None,
            follow: true,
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
    /// diagram is pointing at; empty means the whole design.
    pub(crate) fn ui(
        &mut self,
        ui: &mut Ui,
        read_id: u64,
        job: impl FnOnce() -> Job,
        picks: Vec<String>,
    ) {
        if self.read_id != Some(read_id) && !matches!(self.state, State::Building(_)) {
            self.start(ui.ctx(), read_id, job());
            return self.ui_waiting(ui);
        }
        if let State::Building(receiver) = &self.state {
            match receiver.try_recv() {
                Ok(Ok(ready)) => self.state = State::Ready(Arc::new(ready)),
                Ok(Err(problem)) => self.state = State::Failed(problem),
                Err(TryRecvError::Empty) => return self.ui_waiting(ui),
                Err(TryRecvError::Disconnected) => {
                    self.state = State::Failed(Problem::plain(
                        "building the schematic stopped without an answer",
                    ))
                }
            }
            // A read that landed while Yosys ran is built again next frame.
        }
        let mut rebuild = false;
        match &self.state {
            State::Ready(ready) => {
                let ready = ready.clone();
                rebuild = self.ui_ready(ui, &ready, picks);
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
    }

    fn ui_waiting(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("running Yosys for the schematic…");
        });
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }

    /// The drawing, with a strip above it. Says whether a rebuild was asked for.
    fn ui_ready(&mut self, ui: &mut Ui, ready: &Ready, picks: Vec<String>) -> bool {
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
            self.drawn = Some(Drawn { picks: picks.clone(), scene });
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

        let Some(drawn) = self.drawn.as_ref() else { return rebuild };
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
                paint(&painter, scene, &view);
            }
        }
        rebuild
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
