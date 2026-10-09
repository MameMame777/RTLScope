//! The drawn form of a block diagram.
//!
//! One geometry, two renderers. `svg.rs` writes a file and the GUI paints the
//! same structure with `egui::Painter`, so a layout bug shows up identically in
//! both and the tests can check the geometry rather than either output format.
//!
//! Coordinates are in abstract units with the origin at the top left, x running
//! left to right along the signal flow, and y down.

use rtlscope_ir::{NetId, PortId, Span};

use crate::block::{BlockNode, WireKind};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.x <= self.right()
            && point.y >= self.y
            && point.y <= self.bottom()
    }

    /// True when two boxes overlap at all — the property a layout must not have.
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    /// A port of the module being drawn.
    InputPort,
    OutputPort,
    Instance,
    /// An `always` block or a continuous assignment.
    Process,
}

#[derive(Debug, Clone)]
pub struct Pin {
    pub name: String,
    pub side: Side,
    pub at: Point,
    /// Bit width, shown on the wire as `[31:0]`.
    pub width: u32,
    /// Which port this pin is, for an instance box: the port of the *child*
    /// module, which is what an edit to the connection names.
    ///
    /// A name is not enough to edit by. Two ports can share one net, a name has
    /// to be looked up again to be used, and the pins of a box are inputs then
    /// outputs rather than declaration order — so the position in `pins` is not
    /// the port's id either. The router knows the id while it is building the
    /// pin and used to throw it away.
    pub port: Option<PortId>,
    /// The net this pin carries *in the module being drawn*, which for an
    /// instance is the parent's net, not the child's. `None` when the pin is
    /// unconnected. Highlighting a signal everywhere it goes needs this, and so
    /// will clicking a pin to add it to a waveform.
    pub net: Option<NetId>,
    /// The other nets this pin stands for: the same port on the other members
    /// of a folded box. Empty for a pin that is one port on one box, which is
    /// most of them.
    pub also: Vec<NetId>,
}

#[derive(Debug, Clone)]
pub struct NodeBox {
    /// Which graph node this is, for hit testing and drill-down.
    pub node: BlockNode,
    pub kind: BoxKind,
    pub label: String,
    /// The module a instance is of, or the kind of a process.
    pub sublabel: Option<String>,
    pub rect: Rect,
    pub pins: Vec<Pin>,
    /// Where in the source this box was written.
    pub span: Span,
    /// True when the instance is of a module RTLScope has no source for.
    pub blackbox: bool,
    /// How many constructs inside were skipped, so the box can be badged.
    pub skipped: usize,
    /// True for a process with no clock: logic that holds nothing between
    /// cycles. Drawn as a cloud, which is what a schematic has drawn stateless
    /// logic as for as long as there have been schematics, so that a reader
    /// scanning for where the clock stops can see it without reading a label.
    pub comb: bool,
    /// How many things of one kind this box stands for: 1 for most, and the
    /// number of instances or processes folded into it when a `generate` loop
    /// or a numbered row of the same module was drawn as one. Drawn stacked,
    /// so a reader sees there are several without reading the sublabel.
    pub count: usize,
    /// Everything this box stands for, `node` first: one entry for most
    /// boxes, every member for a folded row. A box that stands for several is
    /// still one place to click, and this is how the several are named back
    /// out of it.
    pub members: Vec<BlockNode>,
}

/// The radius of the bumps a combinational box is drawn with, in sheet units.
///
/// Smaller boxes get smaller bumps — see [`cloud`] — so a cloud is never all
/// bump and no body.
pub const CLOUD_BUMP: f64 = 14.0;

/// How a combinational box is drawn: a ring of bumps around a body.
///
/// Both renderers draw from this, so the window and the SVG agree about where
/// every bump is, the same way they agree about every box and wire.
#[derive(Debug, Clone, PartialEq)]
pub struct Cloud {
    /// Radius of every bump, in sheet units.
    pub radius: f64,
    /// The body the bumps sit on: the box's rect, pulled in by three quarters
    /// of a radius, so that each bump's crown clears the rect by a quarter and
    /// the dip between two bumps lands about on it — which is where the pins
    /// are, and a pin has to be on the outline.
    pub body: Rect,
    /// Centres of the bumps, on the body's edges, 1.4 radii apart: close enough
    /// that the ring is unbroken, far enough that each bump is still a bump.
    pub bumps: Vec<Point>,
}

pub fn cloud(rect: &Rect) -> Cloud {
    let radius = CLOUD_BUMP.min(rect.width * 0.4).min(rect.height * 0.4).max(1.0);
    let inset = radius * 0.75;
    let body = Rect {
        x: rect.x + inset,
        y: rect.y + inset,
        width: rect.width - 2.0 * inset,
        height: rect.height - 2.0 * inset,
    };
    let count = |length: f64| ((length / (radius * 1.4)).ceil() as usize).max(1) + 1;
    let columns = count(body.width);
    let rows = count(body.height);

    let mut bumps = Vec::new();
    for column in 0..columns {
        let x = body.x + body.width * column as f64 / (columns - 1) as f64;
        bumps.push(Point::new(x, body.y));
        bumps.push(Point::new(x, body.bottom()));
    }
    // The corners are already on the rows above, so the sides take the rest.
    for row in 1..rows - 1 {
        let y = body.y + body.height * row as f64 / (rows - 1) as f64;
        bumps.push(Point::new(body.x, y));
        bumps.push(Point::new(body.right(), y));
    }
    Cloud { radius, body, bumps }
}

/// How far the point of a port juts out, and how deep an input's notch is, in
/// sheet units. Shallower on a small box — see [`port`].
pub const PORT_POINT: f64 = 24.0;

/// How a port of the module being drawn is drawn: an arrow along the signal
/// flow, cut so that an input and an output are told apart by outline alone.
///
/// Both point right, the way the signal goes. An input is a chevron: its point
/// is its pin, pushing into the design, and its back is notched, because
/// nothing is wired there. An output is a flag: its back is flat, because that
/// is where the wire arrives, and its point leaves the sheet. They used to be
/// the same pill, and which side the pin was on was the only difference.
#[derive(Debug, Clone, PartialEq)]
pub struct PortShape {
    /// The outline, clockwise in sheet coordinates. Every corner can be seen
    /// from the first, so a fan from it fills the shape — which is how the
    /// window fills a chevron, a shape egui fills only when it is convex.
    pub outline: Vec<Point>,
    /// Where the name goes: the middle of the shape's body, not of the rect,
    /// which on a flag would put the name off towards the point.
    pub centre: Point,
}

/// The outline of a port box, or `None` for a box that is not a port.
pub fn port(kind: BoxKind, rect: &Rect) -> Option<PortShape> {
    let depth = PORT_POINT.min(rect.height / 2.0).min(rect.width / 4.0);
    let (left, right, top, bottom) = (rect.x, rect.right(), rect.y, rect.bottom());
    let middle = rect.y + rect.height / 2.0;
    let outline = match kind {
        BoxKind::InputPort => vec![
            Point::new(left + depth, middle),
            Point::new(left, top),
            Point::new(right - depth, top),
            Point::new(right, middle),
            Point::new(right - depth, bottom),
            Point::new(left, bottom),
        ],
        BoxKind::OutputPort => vec![
            Point::new(left, top),
            Point::new(right - depth, top),
            Point::new(right, middle),
            Point::new(right - depth, bottom),
            Point::new(left, bottom),
        ],
        BoxKind::Instance | BoxKind::Process => return None,
    };
    let centre = match kind {
        BoxKind::OutputPort => Point::new(left + (rect.width - depth) / 2.0, middle),
        _ => Point::new(left + rect.width / 2.0, middle),
    };
    Some(PortShape { outline, centre })
}

#[derive(Debug, Clone)]
pub struct Wire {
    pub net: NetId,
    /// `alu_y[31:0]`, drawn near the middle of the run.
    pub label: String,
    pub kind: WireKind,
    /// An orthogonal polyline: every segment is horizontal or vertical.
    pub points: Vec<Point>,
    pub span: Span,
    /// The other nets drawn along this wire: one per folded member that is
    /// not the first and is wired to a different net.
    pub also: Vec<NetId>,
    /// The box it arrives at reads it only to decide what to do — a
    /// condition, an enable, a select — and never as a value. Drawn apart
    /// from the data path, so the wires that do the work and the wires that
    /// steer it can be told apart without opening the source.
    pub decides: bool,
}

impl Wire {
    /// Whether this wire carries a net, as its own or as a folded member's.
    pub fn carries(&self, net: NetId) -> bool {
        self.net == net || self.also.contains(&net)
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiagramGeom {
    /// Name of the module drawn, for the title and the breadcrumb.
    pub module: String,
    pub width: f64,
    pub height: f64,
    pub boxes: Vec<NodeBox>,
    pub wires: Vec<Wire>,
}

impl DiagramGeom {
    /// The box under a point, innermost last so the topmost wins.
    pub fn hit(&self, point: Point) -> Option<&NodeBox> {
        self.boxes.iter().rev().find(|node| node.rect.contains(point))
    }

    /// Every wire carrying one net, for highlighting a signal everywhere it goes.
    pub fn wires_of(&self, net: NetId) -> impl Iterator<Item = &Wire> {
        self.wires.iter().filter(move |wire| wire.carries(net))
    }

    /// The nets a box touches, for highlighting everything it is wired to.
    pub fn nets_of(&self, node: BlockNode) -> Vec<NetId> {
        let mut nets: Vec<NetId> = self
            .boxes
            .iter()
            .filter(|item| item.node == node)
            .flat_map(|item| {
                item.pins.iter().flat_map(|pin| pin.net.into_iter().chain(pin.also.iter().copied()))
            })
            .collect();
        nets.sort();
        nets.dedup();
        nets
    }

    /// Drops clock and reset wires, which is the default view: a diagram that
    /// draws them has a line from the clock to every flop and reads as noise.
    pub fn without_clocks(&self) -> Self {
        Self {
            wires: self
                .wires
                .iter()
                .filter(|wire| wire.kind == WireKind::Signal)
                .cloned()
                .collect(),
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_is_symmetric_and_excludes_touching() {
        let a = Rect { x: 0.0, y: 0.0, width: 10.0, height: 10.0 };
        let b = Rect { x: 5.0, y: 5.0, width: 10.0, height: 10.0 };
        let touching = Rect { x: 10.0, y: 0.0, width: 10.0, height: 10.0 };

        assert!(a.overlaps(&b) && b.overlaps(&a));
        assert!(!a.overlaps(&touching), "boxes that share an edge do not overlap");
    }

    #[test]
    fn a_port_keeps_its_pin_on_its_outline_and_inside_its_box() {
        let rect = Rect { x: 10.0, y: 20.0, width: 96.0, height: 54.0 };
        let middle = rect.y + rect.height / 2.0;

        let input = port(BoxKind::InputPort, &rect).unwrap();
        let output = port(BoxKind::OutputPort, &rect).unwrap();
        for shape in [&input, &output] {
            assert!(shape.outline.iter().all(|corner| rect.contains(*corner)));
        }
        // An input's pin is on the right edge and is its point.
        assert!(input.outline.contains(&Point::new(rect.right(), middle)));
        // An output's pin is on the left edge, on its flat back.
        assert!(output.outline.contains(&Point::new(rect.x, rect.y)));
        assert!(output.outline.contains(&Point::new(rect.x, rect.bottom())));

        // The two are different shapes, not one shape with the pin moved.
        assert_ne!(input.outline.len(), output.outline.len());
        assert!(port(BoxKind::Instance, &rect).is_none());
    }

    #[test]
    fn contains_includes_the_border() {
        let rect = Rect { x: 1.0, y: 2.0, width: 4.0, height: 6.0 };
        assert!(rect.contains(Point::new(1.0, 2.0)));
        assert!(rect.contains(Point::new(5.0, 8.0)));
        assert!(!rect.contains(Point::new(5.1, 8.0)));
    }
}
