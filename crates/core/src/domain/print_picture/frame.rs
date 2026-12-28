//! How much room the print takes: measured from its lines, and assumed before all of them are read.

use super::{FlatArea, Framing, flat};
use crate::sources::gcode_file::{Line, LineKind};
use serde::{Deserialize, Serialize};

/// Lines may leave the assumed outline by this share of its longer side; that stays within the margin of the picture.
const TOLERANCE: f32 = 0.02;
/// Where the print grew beyond the outline it probably grows on; the reserve, as a share of the longer side, saves
/// starting over with every layer.
const RESERVE: f32 = 0.1;
/// In mm, without metadata.
const DEFAULT_LAYER_HEIGHT: f32 = 0.3;
/// In mm; differences of heights are not exact.
const HEIGHT_TOLERANCE: f32 = 1e-3;

/// What the lines read so far take up.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub(super) struct Extent {
    part: Option<FlatArea>,
    /// Skirt and brim; it only counts where nothing else is.
    rim: Option<FlatArea>,
    /// In mm.
    pub height: f32,
    /// The objects are printed one after the other.
    pub is_serial: bool,
}

impl Extent {
    pub fn add(&mut self, lines: &[Line], layer_height: Option<f32>) {
        let drop = layer_height.unwrap_or(DEFAULT_LAYER_HEIGHT) + HEIGHT_TOLERANCE;
        for line in lines {
            self.is_serial |= line.z + drop < self.height;
            self.height = self.height.max(line.z);
            let area = if line.kind == LineKind::Rim { &mut self.rim } else { &mut self.part };
            for point in [line.from, line.to].map(flat) {
                let point = FlatArea { min: point, max: point };
                *area = Some(area.map_or(point, |area| area.joined(point)));
            }
        }
    }

    /// `None` without lines.
    pub fn area(&self) -> Option<FlatArea> {
        self.part.or(self.rim)
    }
}

/// The room a picture is fitted to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Frame {
    pub area: FlatArea,
    /// In mm; it only matters for [`Framing::Fixed`].
    pub height: f32,
    pub framing: Framing,
}

impl Frame {
    /// Of the whole part.
    pub fn whole(area: FlatArea, height: f32) -> Self {
        Self { area, height, framing: Framing::Fixed }
    }

    /// Of the live picture, once the whole file was read; `None` without lines.
    pub fn live(extent: &Extent) -> Option<Self> {
        let framing = if extent.is_serial { Framing::Fixed } else { Framing::Travelling };
        Some(Self { area: extent.area()?, height: extent.height, framing })
    }

    /// Of the live picture after the first lines, from the outlines of the objects; `None` without outlines.
    pub fn outlined(outlines: &[Vec<[f32; 2]>], height: Option<f32>) -> Option<Self> {
        let area = FlatArea::around(outlines.iter().flatten().copied().map(flat))?;
        Some(Self { area, height: height.unwrap_or_default(), framing: Framing::Travelling })
    }

    /// Whether everything measured so far has its place; skirt, brim and raft may stick out.
    pub fn holds(&self, extent: &Extent) -> bool {
        let slack = TOLERANCE * self.area.longer_side();
        let has_area = extent.part.is_none_or(|area| {
            (0..2).all(|axis| {
                area.min[axis] >= self.area.min[axis] - slack && area.max[axis] <= self.area.max[axis] + slack
            })
        });
        let has_height = match self.framing {
            Framing::Travelling => !extent.is_serial,
            Framing::Fixed => extent.height <= self.height * (1.0 + TOLERANCE),
        };
        has_area && has_height
    }

    /// A live frame that holds `extent`, with a reserve where `before` was too small; `None` without lines.
    pub fn refitted(before: Option<Self>, extent: &Extent) -> Option<Self> {
        let measured = Self::live(extent)?;
        let Some(before) = before else { return Some(measured) };
        let joined = before.area.joined(measured.area);
        let reserve = RESERVE * joined.longer_side();
        let grown = |edge: f32, old: f32, reserve: f32| if edge == old { edge } else { edge + reserve };
        let height =
            if measured.height > before.height { measured.height * (1.0 + 2.0 * RESERVE) } else { before.height };
        Some(Self {
            area: FlatArea {
                min: [0, 1].map(|axis| grown(joined.min[axis], before.area.min[axis], -reserve)),
                max: [0, 1].map(|axis| grown(joined.max[axis], before.area.max[axis], reserve)),
            },
            height,
            framing: measured.framing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::gcode_file::NO_OBJECT;

    fn line(from: [f32; 2], to: [f32; 2], z: f32, kind: LineKind) -> Line {
        Line { from, to, z, width: 0.4, end: 1, object: NO_OBJECT, tool: 0, kind }
    }

    fn part(to: [f32; 2], z: f32) -> Line {
        line([0.0, 0.0], to, z, LineKind::Part)
    }

    fn extent(lines: &[Line]) -> Extent {
        let mut extent = Extent::default();
        extent.add(lines, Some(0.2));
        extent
    }

    #[test]
    fn skirt_and_brim_do_not_count_beside_a_part() {
        let rim = line([-50.0, -50.0], [90.0, 90.0], 0.2, LineKind::Rim);
        assert_eq!(extent(&[rim, part([10.0, 10.0], 0.2)]).area(), extent(&[part([10.0, 10.0], 0.2)]).area());
        assert!(extent(&[rim]).area().is_some());
        assert_eq!(extent(&[]).area(), None);
    }

    #[test]
    fn only_a_drop_of_more_than_a_layer_means_one_after_the_other() {
        let heights = |heights: &[f32]| {
            let lines: Vec<Line> = heights.iter().map(|z| part([10.0, 0.0], *z)).collect();
            extent(&lines)
        };
        assert!(!heights(&[0.2, 0.4, 0.6, 0.4, 0.8]).is_serial);
        let serial = heights(&[0.2, 0.4, 0.6, 0.2]);
        assert!(serial.is_serial);
        assert_eq!(serial.height, 0.6);
    }

    #[test]
    fn a_frame_holds_what_stays_within_the_margin() {
        let frame = Frame::live(&extent(&[part([100.0, 0.0], 0.2)])).unwrap();
        assert!(frame.holds(&extent(&[part([101.0, 0.0], 50.0)])));
        assert!(!frame.holds(&extent(&[part([110.0, 0.0], 0.2)])));
        assert!(frame.holds(&Extent::default()));
        assert!(!frame.holds(&extent(&[part([100.0, 0.0], 5.0), part([100.0, 0.0], 0.2)])), "it must not travel");

        let whole = Frame::whole(frame.area, 10.0);
        assert!(whole.holds(&extent(&[part([100.0, 0.0], 10.1), part([100.0, 0.0], 0.2)])));
        assert!(!whole.holds(&extent(&[part([100.0, 0.0], 11.0)])));
    }

    #[test]
    fn a_frame_holds_a_rim_of_any_size() {
        let frame = Frame::live(&extent(&[part([10.0, 0.0], 0.2)])).unwrap();
        let rim = line([-50.0, -50.0], [90.0, 90.0], 0.2, LineKind::Rim);
        assert!(frame.holds(&extent(&[rim])), "the part is still to come");
        assert!(frame.holds(&extent(&[rim, part([10.0, 0.0], 0.2)])));
    }

    #[test]
    fn a_frame_grows_with_a_reserve_only_where_it_was_too_small() {
        let first = Frame::live(&extent(&[part([10.0, 0.0], 0.2)]));
        // To the right on the bed is right and down in the picture.
        let grown = Frame::refitted(first, &extent(&[part([20.0, 0.0], 0.2)])).unwrap();
        let seen = extent(&[part([20.0, 0.0], 0.2)]).area().unwrap();
        assert_eq!(grown.area.min, seen.min);
        assert!((0..2).all(|axis| grown.area.max[axis] > seen.max[axis] + 1.0));

        assert_eq!(Frame::refitted(first, &extent(&[part([5.0, 0.0], 0.2)])), first);
        assert_eq!(Frame::refitted(None, &extent(&[])), None);
    }

    #[test]
    fn outlines_give_the_room_before_the_lines_are_read() {
        let outlines = [vec![[0.0, 0.0], [30.0, 0.0]], vec![[30.0, 30.0]]];
        let frame = Frame::outlined(&outlines, Some(12.0)).unwrap();
        assert_eq!(frame.area, FlatArea::around([[0.0, 0.0], [30.0, 0.0], [30.0, 30.0]].map(flat)).unwrap());
        assert_eq!((frame.height, frame.framing), (12.0, Framing::Travelling));
        assert_eq!(Frame::outlined(&[], Some(12.0)), None);
    }
}
