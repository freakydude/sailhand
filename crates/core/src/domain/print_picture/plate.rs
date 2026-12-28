//! The print bed under the picture: a grey plate with a grid, seen from the same angle as the print.

use super::{CHANNELS, OVERSAMPLING, PixelSize, View, to_channel};
use crate::sources::klipper::Bed;

/// Dark enough to stay calm behind the print, light enough to differ from the black place around it.
pub(super) const PLATE_COLOR: [u8; 3] = [0x26, 0x2A, 0x30];
const GRID_COLOR: [f32; 3] = [58.0, 64.0, 72.0];
const BORDER_COLOR: [f32; 3] = [87.0, 96.0, 108.0];

/// Grid steps in mm; the picture takes the finest one with [`SMALLEST_CELL`].
const GRID_STEPS: [f32; 5] = [5.0, 10.0, 20.0, 50.0, 100.0];
/// In pixels of the picture.
const SMALLEST_CELL: f32 = 22.0;
/// In pixels of the picture, from the edge of the bed inwards.
const BORDER_WIDTH: f32 = 1.0;

/// The bed as it lies in one picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Plate {
    /// The point of the bed (mm) at 0/0 of the canvas, and how far one canvas pixel to the right and one down lead.
    corner: [f32; 2],
    right: [f32; 2],
    down: [f32; 2],
    min: [f32; 2],
    max: [f32; 2],
    /// Pixels of the picture per mm.
    scale: f32,
    grid_step: f32,
    /// Dividing by the step for each pixel would be slow.
    cells_per_mm: f32,
}

impl Plate {
    /// `shift` in canvas rows, see [`View::shift`].
    pub fn new(bed: Bed, view: View, shift: i32) -> Self {
        let shift = shift as f32;
        let corner = view.bed_point([0.0, -shift]);
        let way = |[x, y]: [f32; 2]| [x - corner[0], y - corner[1]];
        let scale = view.picture_scale();
        let is_wide_enough = |step: &f32| step * scale >= SMALLEST_CELL;
        let grid_step = GRID_STEPS.into_iter().find(is_wide_enough).unwrap_or(GRID_STEPS[GRID_STEPS.len() - 1]);
        Self {
            corner,
            right: way(view.bed_point([1.0, -shift])),
            down: way(view.bed_point([0.0, 1.0 - shift])),
            min: [bed.min.x, bed.min.y].map(|side| side as f32),
            max: [bed.max.x, bed.max.y].map(|side| side as f32),
            scale,
            grid_step,
            cells_per_mm: 1.0 / grid_step,
        }
    }

    /// The same bed in a picture that has so many more pixels on its left and above it.
    pub fn moved(self, left: u32, above: u32) -> Self {
        let [left, above] = [left, above].map(|pixels| (pixels * OVERSAMPLING) as f32);
        let corner = |axis: usize| self.corner[axis] - left * self.right[axis] - above * self.down[axis];
        Self { corner: [0, 1].map(corner), ..self }
    }

    /// Colour and cover (0 to 1) at a place in canvas pixels; the cover is 0 beside the bed.
    fn at(&self, [x, y]: [f32; 2]) -> ([f32; 3], f32) {
        let point = [0, 1].map(|axis| self.corner[axis] + x * self.right[axis] + y * self.down[axis]);
        let to_edge = |axis: usize| (point[axis] - self.min[axis]).min(self.max[axis] - point[axis]);
        // Distances in pixels, from here on.
        let inside = to_edge(0).min(to_edge(1)) * self.scale;
        let cover = (inside + 0.5).clamp(0.0, 1.0);
        if cover == 0.0 {
            return ([0.0; 3], 0.0);
        }
        // Most of the plate is plain; only near a line or the border there is something to mix.
        let to_line = self.grid_line_distance(point[0]).min(self.grid_line_distance(point[1])) * self.scale;
        if to_line >= 1.0 && inside >= BORDER_WIDTH + 0.5 {
            return (PLATE_COLOR.map(f32::from), 1.0);
        }
        let on_grid = mixed(PLATE_COLOR.map(f32::from), GRID_COLOR, (1.0 - to_line).max(0.0));
        (mixed(on_grid, BORDER_COLOR, (BORDER_WIDTH + 0.5 - inside).clamp(0.0, 1.0)), cover)
    }

    /// In mm; the lines count from Klipper's origin, as on the map of the Objects dialog.
    fn grid_line_distance(&self, coordinate: f32) -> f32 {
        let cells = (coordinate * self.cells_per_mm).abs();
        // The cast cuts off the fraction; `floor` is a slow library call on some targets.
        let past = cells - (cells as u32) as f32;
        past.min(1.0 - past) * self.grid_step
    }
}

/// The plate as pixels of the picture, kept from one picture to the next: it only changes when the view moves on.
pub(super) struct Backdrop {
    pub plate: Plate,
    /// RGBA, row by row; clear beside the bed.
    pub pixels: Vec<u8>,
}

impl Backdrop {
    pub fn new(plate: Plate, size: PixelSize) -> Self {
        let centre = |side: u32| (side as f32 + 0.5) * OVERSAMPLING as f32;
        let width = size.width as usize;
        let mut pixels = vec![0; width * size.height as usize * CHANNELS];
        for (y, row) in (0..size.height).zip(pixels.chunks_exact_mut((width * CHANNELS).max(1))) {
            for (x, pixel) in (0..size.width).zip(row.as_chunks_mut::<CHANNELS>().0) {
                let (color, cover) = plate.at([centre(x), centre(y)]);
                if cover > 0.0 {
                    let [red, green, blue] = color.map(to_channel);
                    *pixel = [red, green, blue, to_channel(cover * 255.0)];
                }
            }
        }
        Self { plate, pixels }
    }
}

/// `share` 0 is all `from`, 1 all `to`.
pub(super) fn mixed(from: [f32; 3], to: [f32; 3], share: f32) -> [f32; 3] {
    [0, 1, 2].map(|channel| from[channel] + (to[channel] - from[channel]) * share)
}

#[cfg(test)]
mod tests {
    use super::super::{FlatArea, Framing, flat};
    use super::*;
    use crate::sources::klipper::BedPoint;

    const BED: Bed = Bed { min: BedPoint { x: -5.0, y: 0.0 }, max: BedPoint { x: 235.0, y: 220.0 } };

    /// For a square part in the middle of the bed with this side in mm.
    fn view(side: f32) -> View {
        let (low, high) = (110.0 - side / 2.0, 110.0 + side / 2.0);
        let area = FlatArea::around([[low, low], [high, low], [high, high], [low, high]].map(flat)).unwrap();
        View::fit(area, 50.0, Framing::Travelling, PixelSize { width: 272, height: 277 }.into())
    }

    fn color_at(point: [f32; 2]) -> ([f32; 3], f32) {
        let view = view(200.0);
        Plate::new(BED, view, 0).at(view.place(point, 0.0))
    }

    #[test]
    fn it_ends_at_the_edge_of_the_bed() {
        for beside in [[-10.0, 100.0], [240.0, 100.0], [100.0, -5.0], [100.0, 225.0]] {
            assert_eq!(color_at(beside).1, 0.0, "{beside:?}");
        }
        assert_eq!(color_at([110.0, 110.0]).1, 1.0);
        assert_eq!(color_at([-4.5, 110.0]).0, BORDER_COLOR);
    }

    #[test]
    fn grid_lines_count_from_the_origin() {
        let step = Plate::new(BED, view(200.0), 0).grid_step;
        let (line, _) = color_at([step, step * 1.5]);
        assert!(line.iter().zip(GRID_COLOR).all(|(found, wanted)| (found - wanted).abs() < 0.5), "{line:?}");
        assert_eq!(color_at([step * 1.5, step * 1.5]).0, PLATE_COLOR.map(f32::from));
    }

    #[test]
    fn the_grid_gets_finer_with_a_smaller_part() {
        let steps = [10.0, 60.0, 200.0].map(|side| Plate::new(BED, view(side), 0).grid_step);
        assert!(steps.is_sorted_by(|small, large| small < large), "{steps:?}");
    }

    #[test]
    fn it_sinks_with_the_view() {
        let (resting, sunk) = (Plate::new(BED, view(60.0), 0), Plate::new(BED, view(60.0), 40));
        for x in [290.0, 300.0, 310.0] {
            let [(resting, _), (sunk, _)] = [resting.at([x, 200.0]), sunk.at([x, 240.0])];
            assert!(resting.iter().zip(sunk).all(|(one, other)| (one - other).abs() < 0.1), "{resting:?} {sunk:?}");
        }
    }

    #[test]
    fn a_larger_picture_goes_on_with_the_same_bed() {
        const LEFT: u32 = 150;
        const ABOVE: u32 = 40;
        let narrow = Plate::new(BED, view(60.0), 0);
        let wide = narrow.moved(LEFT, ABOVE);
        let moved = [LEFT, ABOVE].map(|pixels| (pixels * OVERSAMPLING) as f32);
        for (x, y) in [(1.0, 1.0), (301.0, 201.0), (543.0, 553.0)] {
            let [(before, _), (after, _)] = [narrow.at([x, y]), wide.at([x + moved[0], y + moved[1]])];
            assert!(before.iter().zip(after).all(|(one, other)| (one - other).abs() < 0.5), "{before:?} {after:?}");
        }
        assert_eq!(wide.at([1.0, 277.0]).1, 1.0);
    }
}
