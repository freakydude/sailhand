//! Where a point of the print lies in the picture, seen from the front of the printer: X to the right, Y to the back.

use super::{OVERSAMPLING, PicturePlace, PixelSize};
use serde::{Deserialize, Serialize};

/// How far the bed is turned; its front left corner is on the left.
const TURN_DEGREES: f32 = 30.0;
/// How steeply the view looks down; 90° would be straight from above.
const LOOK_DEGREES: f32 = 60.0;

/// Margin on every side as a share of the shorter side of the free room: 10 px at 272 px.
const MARGIN_SHARE: f32 = 10.0 / 272.0;
/// The travelling view leaves the rest of the height to the stack below the current layer.
const LAYER_SHARE: f32 = 0.7;
/// In mm; keeps the scale finite for an outline without extent.
const SMALLEST_EXTENT: f32 = 1.0;

/// A little more than half the width, so that neighbouring lines leave no gap.
const RADIUS_SHARE: f32 = 0.53;
/// In canvas pixels; thinner lines would break up.
const SMALLEST_RADIUS: f32 = 0.6;

const AMBIENT_LIGHT: f32 = 0.46;
const DIRECT_LIGHT: f32 = 0.32;
/// Light of a wall between the darkest and the brightest.
pub(super) const MIDDLE_LIGHT: f32 = AMBIENT_LIGHT + DIRECT_LIGHT / 2.0;
/// Towards the light, from the left and the front, in the axes of [`flat`].
const TO_LIGHT: [f32; 2] = [-0.75, 0.65];

/// Outline of the print as [`flat`] projects it, in mm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlatArea {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl FlatArea {
    /// The outline of these projected points; `None` without one.
    pub fn around(points: impl IntoIterator<Item = [f32; 2]>) -> Option<Self> {
        points.into_iter().map(|point| Self { min: point, max: point }).reduce(Self::joined)
    }

    pub fn joined(self, other: Self) -> Self {
        Self {
            min: [0, 1].map(|axis| self.min[axis].min(other.min[axis])),
            max: [0, 1].map(|axis| self.max[axis].max(other.max[axis])),
        }
    }

    pub fn longer_side(self) -> f32 {
        (self.max[0] - self.min[0]).max(self.max[1] - self.min[1])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// The current layer keeps its size and stays in the picture, the stack below it sinks out at the foot.
    Travelling,
    /// The whole height fits into the picture and nothing moves.
    Fixed,
}

/// Projection for one picture. All its pixels are canvas pixels, twice as fine as the [`super::PixelSize`] of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// Canvas pixels per mm.
    scale: f32,
    /// Where [`flat`] 0/0 at height 0 lies on the canvas.
    origin: [f32; 2],
    /// Rows the stack may rise above its place at height 0 before it reaches the upper margin; none if nothing moves.
    headroom: Option<f32>,
    /// Rows the foot of the stack may sink before it leaves the lower margin.
    footroom: f32,
}

impl View {
    /// `height` of the print in mm; it only matters for [`Framing::Fixed`].
    pub fn fit(area: FlatArea, height: f32, framing: Framing, place: PicturePlace) -> Self {
        let on_canvas = |side: u32| (side * OVERSAMPLING) as f32;
        let PixelSize { width, height: depth } = place.free();
        let free = [width, depth].map(on_canvas);
        let top = on_canvas(place.covered.top);
        let margin = free[0].min(free[1]) * MARGIN_SHARE;
        let room = free.map(|side| side - 2.0 * margin);
        let [across, deep] = [0, 1].map(|axis| (area.max[axis] - area.min[axis]).max(SMALLEST_EXTENT));
        let (stack, scale_down) = match framing {
            Framing::Travelling => (0.0, room[1] * LAYER_SHARE / deep),
            Framing::Fixed => {
                let stack = height * rise_per_mm();
                (stack, room[1] / (deep + stack))
            }
        };
        let scale = (room[0] / across).min(scale_down);
        let left = (free[0] - across * scale) / 2.0;
        // The back of the outline at height 0, with the stack centred.
        let back = top + (free[1] - (deep + stack) * scale) / 2.0 + stack * scale;
        Self {
            scale,
            origin: [left - area.min[0] * scale, back - area.min[1] * scale],
            headroom: (framing == Framing::Travelling).then_some(back - margin - top),
            footroom: top + free[1] - margin - (back + deep * scale),
        }
    }

    /// Place of a point on the bed (mm) at the height `z`, in canvas pixels and independent of the current layer:
    /// what [`super::Canvas::line`] takes. On the canvas it appears [`Self::shift`] rows further down; in the
    /// finished picture both count half.
    pub fn place(&self, point: [f32; 2], z: f32) -> [f32; 2] {
        let [x, y] = flat(point);
        [self.origin[0] + x * self.scale, self.origin[1] + (y - z * rise_per_mm()) * self.scale]
    }

    /// The point of the bed (mm) that [`Self::place`] puts there at height 0.
    pub fn bed_point(&self, place: [f32; 2]) -> [f32; 2] {
        let [across, down] = [0, 1].map(|axis| (place[axis] - self.origin[axis]) / self.scale);
        let (sin, cos) = TURN_DEGREES.to_radians().sin_cos();
        let down = down / LOOK_DEGREES.to_radians().sin();
        [cos * across + sin * down, sin * across - cos * down]
    }

    /// Pixels of the finished picture per mm.
    pub fn picture_scale(&self) -> f32 {
        self.scale / OVERSAMPLING as f32
    }

    /// Whole canvas rows everything has moved down while the layer at the height `z_now` is the current one; for
    /// [`super::Canvas::scroll_to`].
    pub fn shift(&self, z_now: f32) -> i32 {
        let Some(headroom) = self.headroom else { return 0 };
        let risen = self.rise(z_now);
        // Centred, the stack grows up and down alike; from the margin on only down.
        (risen / 2.0).max(risen - headroom).round() as i32
    }

    /// Whether the stack runs out of the picture at the foot while the layer at the height `z_now` is the current one.
    pub fn runs_out(&self, z_now: f32) -> bool {
        // The shift is rounded to whole rows.
        self.headroom.is_some() && self.shift(z_now) as f32 > self.footroom + 0.5
    }

    /// Canvas rows between two points above each other, `height` mm apart.
    pub fn rise(&self, height: f32) -> f32 {
        height * rise_per_mm() * self.scale
    }

    /// Radius in canvas pixels of a line with this width in mm.
    pub fn radius(&self, width: f32) -> f32 {
        (width * self.scale * RADIUS_SHARE).max(SMALLEST_RADIUS)
    }

    /// Brightness (0.46 to 0.78) of a wall along a line between two points on the bed (mm).
    pub fn light(&self, from: [f32; 2], to: [f32; 2]) -> f32 {
        let (from, to) = (flat(from), flat(to));
        let along = [to[0] - from[0], to[1] - from[1]];
        let length = along[0].hypot(along[1]);
        if length == 0.0 {
            return AMBIENT_LIGHT;
        }
        // Of the two sides of a wall only the front one is visible.
        let side = if along[0] < 0.0 { -length } else { length };
        let facing = [-along[1] / side, along[0] / side];
        AMBIENT_LIGHT + DIRECT_LIGHT * (facing[0] * TO_LIGHT[0] + facing[1] * TO_LIGHT[1]).max(0.0)
    }
}

/// A point on the bed seen from the view's angle, in mm: to the right and, as in a picture, downwards.
pub fn flat(point: [f32; 2]) -> [f32; 2] {
    let (sin, cos) = TURN_DEGREES.to_radians().sin_cos();
    let [x, y] = point;
    [cos * x + sin * y, (sin * x - cos * y) * LOOK_DEGREES.to_radians().sin()]
}

/// How far one mm of height goes up in the axes of [`flat`].
fn rise_per_mm() -> f32 {
    LOOK_DEGREES.to_radians().cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PixelSize = PixelSize { width: 272, height: 272 };
    /// 10 px of the picture, in canvas pixels.
    const MARGIN: f32 = 20.0;
    const SIDE: f32 = 544.0;

    fn corners(origin: [f32; 2], side: f32) -> [[f32; 2]; 4] {
        let [x, y] = origin;
        [[x, y], [x + side, y], [x + side, y + side], [x, y + side]]
    }

    fn square(origin: [f32; 2], side: f32) -> FlatArea {
        let points = corners(origin, side).map(flat);
        let bound = |axis: usize, pick: fn(f32, f32) -> f32| points.iter().map(|p| p[axis]).reduce(pick).unwrap();
        FlatArea { min: [bound(0, f32::min), bound(1, f32::min)], max: [bound(0, f32::max), bound(1, f32::max)] }
    }

    fn assert_close(a: [f32; 2], b: [f32; 2]) {
        assert!((a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01, "{a:?} is not {b:?}");
    }

    /// Row of the canvas in which a point of the current layer appears.
    fn row_now(view: &View, point: [f32; 2], z: f32) -> f32 {
        view.place(point, z)[1] + view.shift(z) as f32
    }

    #[test]
    fn the_bed_is_seen_from_the_front_and_not_mirrored() {
        for framing in [Framing::Travelling, Framing::Fixed] {
            let view = View::fit(square([0.0, 0.0], 100.0), 20.0, framing, SIZE.into());
            let [front_left, front_right, back_right, back_left] =
                corners([0.0, 0.0], 100.0).map(|point| view.place(point, 0.0));

            assert!([front_right, back_right, back_left].iter().all(|corner| front_left[0] < corner[0]));
            assert!([front_left, front_right, back_right].iter().all(|corner| back_left[1] < corner[1]));
            // Rows grow downwards, so a turn against the clock as seen has a negative cross product.
            let to = |corner: [f32; 2]| [corner[0] - front_left[0], corner[1] - front_left[1]];
            let (first, second) = (to(front_right), to(back_right));
            assert!(first[0] * second[1] - first[1] * second[0] < 0.0);
        }
    }

    #[test]
    fn higher_points_lie_higher_in_the_picture() {
        let view = View::fit(square([0.0, 0.0], 30.0), 50.0, Framing::Travelling, SIZE.into());
        let (low, high) = (view.place([10.0, 10.0], 0.0), view.place([10.0, 10.0], 10.0));
        assert_eq!(low[0], high[0]);
        assert!(high[1] < low[1]);
    }

    #[test]
    fn the_current_layer_stays_in_place_once_the_stack_reaches_the_margin() {
        let area = square([0.0, 0.0], 30.0);
        let view = View::fit(area, 250.0, Framing::Travelling, SIZE.into());
        let back = [0.0, 30.0];
        for z in [100.0, 100.2, 180.0, 250.0] {
            assert!((row_now(&view, back, z) - MARGIN).abs() <= 0.51, "z {z}: {}", row_now(&view, back, z));
        }
    }

    #[test]
    fn a_tall_stack_runs_out_at_the_foot() {
        let area = square([0.0, 0.0], 30.0);
        let view = View::fit(area, 250.0, Framing::Travelling, SIZE.into());
        let foot = |z: f32| row_now(&view, [30.0, 0.0], 0.0) + view.shift(z) as f32;
        for z in (0..250).map(|z| z as f32) {
            assert_eq!(view.runs_out(z), foot(z) > SIDE - MARGIN + 0.5, "z {z}: {}", foot(z));
        }
        assert!(!view.runs_out(5.0) && view.runs_out(100.0));

        let fixed = View::fit(area, 250.0, Framing::Fixed, SIZE.into());
        assert!(!fixed.runs_out(0.0) && !fixed.runs_out(250.0));
    }

    #[test]
    fn areas_join_to_their_common_outline() {
        let area = FlatArea::around([[1.0, 5.0], [3.0, -2.0], [2.0, 0.0]]).unwrap();
        assert_eq!(area, FlatArea { min: [1.0, -2.0], max: [3.0, 5.0] });
        assert_eq!(area.longer_side(), 7.0);
        assert_eq!(FlatArea::around([]), None);
    }

    #[test]
    fn a_low_stack_is_centred() {
        let area = square([0.0, 0.0], 30.0);
        let view = View::fit(area, 250.0, Framing::Travelling, SIZE.into());
        for z in [0.0, 5.0] {
            let top = row_now(&view, [0.0, 30.0], z);
            let bottom = view.place([30.0, 0.0], 0.0)[1] + view.shift(z) as f32;
            assert!((top - (SIDE - bottom)).abs() <= 1.01, "z {z}: {top} and {bottom}");
            assert!(top > MARGIN);
        }
    }

    #[test]
    fn the_travelling_layer_does_not_depend_on_the_height_and_uses_at_most_70_percent() {
        let area = square([0.0, 0.0], 30.0);
        let [low, high] = [10.0, 250.0].map(|height| View::fit(area, height, Framing::Travelling, SIZE.into()));
        assert_eq!(low, high);

        let deep = FlatArea { min: [0.0, 0.0], max: [10.0, 100.0] };
        let view = View::fit(deep, 10.0, Framing::Travelling, SIZE.into());
        let rows = 100.0 * view.radius(1000.0) / (1000.0 * 0.53);
        assert!((rows - 0.7 * (SIDE - 2.0 * MARGIN)).abs() < 0.1, "{rows}");
    }

    #[test]
    fn the_fixed_view_holds_a_tall_part_completely() {
        let view = View::fit(square([0.0, 0.0], 30.0), 250.0, Framing::Fixed, SIZE.into());
        for corner in corners([0.0, 0.0], 30.0) {
            for z in [0.0, 250.0] {
                let place = view.place(corner, z);
                assert!(place.iter().all(|v| (MARGIN - 0.01..=SIDE - MARGIN + 0.01).contains(v)), "{place:?}");
            }
        }
        assert_eq!([view.shift(0.0), view.shift(250.0)], [0, 0]);
    }

    #[test]
    fn a_picture_that_is_not_square_keeps_the_margins() {
        let size = PixelSize { width: 272, height: 136 };
        // The shorter side counts.
        let margin = MARGIN / 2.0;
        let view = View::fit(square([0.0, 0.0], 100.0), 30.0, Framing::Fixed, size.into());
        for corner in corners([0.0, 0.0], 100.0) {
            for z in [0.0, 30.0] {
                let [x, y] = view.place(corner, z);
                assert!((margin - 0.01..=SIDE - margin + 0.01).contains(&x), "{x}");
                assert!((margin - 0.01..=SIDE / 2.0 - margin + 0.01).contains(&y), "{y}");
            }
        }
    }

    #[test]
    fn the_place_on_the_bed_does_not_matter() {
        for framing in [Framing::Travelling, Framing::Fixed] {
            let here = View::fit(square([0.0, 0.0], 40.0), 60.0, framing, SIZE.into());
            let there = View::fit(square([150.0, 150.0], 40.0), 60.0, framing, SIZE.into());
            for z in [0.0, 30.0, 60.0] {
                assert_close(here.place([10.0, 25.0], z), there.place([160.0, 175.0], z));
                assert_eq!(here.shift(z), there.shift(z));
            }
        }
    }

    #[test]
    fn an_outline_without_extent_still_has_a_place() {
        let point = FlatArea { min: [5.0, 5.0], max: [5.0, 5.0] };
        for framing in [Framing::Travelling, Framing::Fixed] {
            let view = View::fit(point, 0.0, framing, SIZE.into());
            assert!(view.place([1.0, 2.0], 0.0).iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_place_leads_back_to_its_point_on_the_bed() {
        let view = View::fit(square([40.0, 70.0], 60.0), 20.0, Framing::Travelling, SIZE.into());
        for point in [[0.0, 0.0], [40.0, 130.0], [-12.0, 300.0]] {
            assert_close(view.bed_point(view.place(point, 0.0)), point);
        }
    }

    #[test]
    fn thin_lines_stay_visible() {
        let view = View::fit(square([0.0, 0.0], 300.0), 10.0, Framing::Fixed, SIZE.into());
        assert_eq!(view.radius(0.01), 0.6);
        assert!(view.radius(2.0) > 0.6);
    }

    #[test]
    fn walls_are_lit_by_their_direction() {
        let view = View::fit(square([0.0, 0.0], 30.0), 10.0, Framing::Fixed, SIZE.into());
        let light = |to| view.light([0.0, 0.0], to);
        for step in 0..72 {
            let (y, x) = (step as f32 * 5.0).to_radians().sin_cos();
            assert!((0.46..=0.78).contains(&light([x, y])));
            assert!((light([x, y]) - light([-x, -y])).abs() < 1e-4, "the direction of printing must not matter");
        }
        // Worked out by hand from the formula of the spike.
        assert!((light([10.0, 0.0]) - 0.753).abs() < 0.001);
        assert!((light([0.0, 10.0]) - 0.46).abs() < 0.001);
        assert!((light([0.0, 0.0]) - 0.46).abs() < 0.001);
    }

    #[test]
    fn the_part_stands_in_the_room_the_page_leaves_free() {
        let place = PicturePlace {
            size: PixelSize { width: 596, height: 360 },
            covered: super::super::Covered { top: 34, right: 162 },
        };
        let area = square([0.0, 0.0], 60.0);
        for framing in [Framing::Travelling, Framing::Fixed] {
            let view = View::fit(area, 40.0, framing, place);
            for z in [0.0, 20.0, 40.0] {
                for corner in corners([0.0, 0.0], 60.0) {
                    let column = view.place(corner, z)[0] / 2.0;
                    let row = row_now(&view, corner, z) / 2.0;
                    assert!((0.0..596.0 - 162.0).contains(&column) && (34.0..360.0).contains(&row), "{column} {row}");
                }
            }
        }
    }
}
