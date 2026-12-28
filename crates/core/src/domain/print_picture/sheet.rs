//! A canvas with the view it is drawn from: takes the lines of a layer and lays them down where they belong.

use super::course::Course;
use super::frame::Frame;
use super::plate::Plate;
use super::source::{HeldLayer, Source};
use super::{Canvas, Ink, PicturePlace, Shade, View};
use crate::sources::gcode_file::{Line, LineKind};
use crate::sources::klipper::Bed;
use std::ops::Range;

/// In canvas rows. A layer this close to the last drawn one would only paint over it.
const VISIBLE_RISE: f32 = 0.5;

/// Work of one step, in units of about 10 ns on a PC; a Raspberry Pi takes several times as long.
const STEP_BUDGET: f32 = 100_000.0;
/// A line costs this much, and one unit more per canvas pixel of its length.
const LINE_COST: f32 = 15.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stroke {
    Planned,
    Printed,
}

pub(super) struct Sheet {
    pub canvas: Canvas,
    view: View,
    /// Height in mm the view has travelled to.
    height: f32,
    /// Height in mm of the last layer drawn.
    last_drawn: Option<f32>,
    /// [`HeldLayer::mark`] of each.
    #[cfg(test)]
    pub drawn: Vec<u16>,
}

impl Sheet {
    pub fn new(frame: &Frame, place: PicturePlace) -> Self {
        let view = View::fit(frame.area, frame.height, frame.framing, place);
        Self {
            canvas: Canvas::new(place.size),
            view,
            height: 0.0,
            last_drawn: None,
            #[cfg(test)]
            drawn: Vec::new(),
        }
    }

    /// A finished drawing with the view it was drawn from. No more lines may come.
    pub fn finished(canvas: Canvas, view: View, height: f32) -> Self {
        Self {
            canvas,
            view,
            height,
            last_drawn: None,
            #[cfg(test)]
            drawn: Vec::new(),
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// In mm.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Whether nobody would see the layer because the last one drawn is almost as high.
    pub fn hides(&self, layer: &HeldLayer) -> bool {
        self.last_drawn.is_some_and(|last| self.view.rise(layer.top - last).abs() < VISIBLE_RISE)
    }

    /// Moves the view to the layer; call it before its lines are drawn. The view never travels back, because the rows
    /// that left the canvas are lost.
    pub fn begin(&mut self, layer: &HeldLayer) {
        #[cfg(test)]
        self.drawn.push(layer.mark());
        self.last_drawn = Some(layer.top);
        self.height = self.height.max(layer.top);
        self.canvas.scroll_to(self.view.shift(self.height));
    }

    /// Draws from the start of the range on until the work of one step is done; answers how far it came.
    pub fn draw(
        &mut self,
        layer: &HeldLayer,
        range: Range<usize>,
        stroke: Stroke,
        source: &Source,
        course: &mut Course,
    ) -> usize {
        let mut budget = STEP_BUDGET;
        for index in range.clone() {
            if budget <= 0.0 {
                return index;
            }
            let line = &layer.lines()[index];
            if course.leaves_out(source.object_name(line), line.end) {
                continue;
            }
            let shade = match stroke {
                Stroke::Planned => Shade::Planned,
                Stroke::Printed => Shade::Lit(self.view.light(line.from, line.to)),
            };
            let ink = Ink {
                layer: layer.mark(),
                filament: course.filaments.index(line.tool, line.end),
                dim: line.kind != LineKind::Part,
                shade,
            };
            budget -= self.lay(line, ink);
        }
        range.end
    }

    /// Whether the stack fades out at the foot of the picture.
    pub fn runs_out(&self) -> bool {
        self.view.runs_out(self.height)
    }

    /// The bed as it lies under what is drawn.
    pub fn plate(&self, bed: Bed) -> Plate {
        Plate::new(bed, self.view, self.view.shift(self.height))
    }

    /// Where a point on the bed (mm) at the height `z` appears on the canvas as it is now.
    pub fn place(&self, point: [f32; 2], z: f32) -> [f32; 2] {
        let [x, y] = self.view.place(point, z);
        [x, y + self.view.shift(self.height) as f32]
    }

    fn lay(&mut self, line: &Line, ink: Ink) -> f32 {
        let (from, to) = (self.view.place(line.from, line.z), self.view.place(line.to, line.z));
        self.canvas.line(from, to, self.view.radius(line.width), line.z, ink);
        LINE_COST + (to[0] - from[0]).abs() + (to[1] - from[1]).abs()
    }
}
