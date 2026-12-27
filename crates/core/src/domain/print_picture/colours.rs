//! The filament colours as the picture shows them: dark ones lifted from the ground, similar ones moved apart. Only the
//! lightness moves, in OKLab (Björn Ottosson, <https://bottosson.github.io/posts/oklab/>), where equal steps look
//! equally large.

use super::view::MIDDLE_LIGHT;
use crate::color::{Rgba, rgb};
use std::collections::HashMap;
use std::ops::RangeInclusive;

/// For a tool without a known colour; the same as `Theme.filament-unknown` of the UI.
pub const UNKNOWN_FILAMENT: Rgba = [0x5C, 0x65, 0x6F, 0xFF];

/// Between these a colour stands out from the black ground and keeps some of its hue.
const LIGHTNESS: RangeInclusive<f32> = 0.45..=0.95;
/// From here on two colours can be told apart.
const DISTANCE: f32 = 0.16;
/// Share of the missing distance that each colour of a pair moves per round.
const PUSH_SHARE: f32 = 0.25;
/// With many colours not every pair can get its distance; then the rounds end here.
const MOST_ROUNDS: usize = 300;
/// Missing distance that nobody sees.
const SMALLEST_GAP: f32 = 0.0005;
/// Steps in which [`Palette::add`] looks for a free lightness.
const LIGHTNESS_STEPS: u16 = 100;

/// Walls closer than this to the ground hardly stand out from it.
const GROUND_DISTANCE: f32 = 0.13;

const DIM_SHARE: f32 = 0.6;
/// Below the darkest part, so that black support differs from a black part.
const DARKEST_DIM: f32 = 0.32;

/// How far a channel may leave its range, from the rounded factors of OKLab.
const CHANNEL_TOLERANCE: f32 = 0.002;
/// Steps in which a colour that sRGB cannot show loses its chroma.
const CHROMA_STEPS: u8 = 50;

/// The colours of a print by index, as [`super::Ink::filament`] names them.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    filament: [u8; 3],
    full: [u8; 3],
    dim: [u8; 3],
}

impl Entry {
    fn new(filament: [u8; 3], shown: Lab) -> Self {
        let dimmed = Lab { lightness: (shown.lightness * DIM_SHARE).max(DARKEST_DIM), ..shown };
        Self { filament, full: shown.to_rgb(), dim: dimmed.to_rgb() }
    }
}

impl Palette {
    /// Most colours an index can name.
    const CAPACITY: usize = u8::MAX as usize + 1;

    /// All colours, moved apart together; their positions become the indices. The alpha does not count.
    pub fn new(colors: &[Rgba]) -> Self {
        let filaments: Vec<[u8; 3]> = colors.iter().copied().map(rgb).take(Self::CAPACITY).collect();
        // Each colour once, so that equal ones move alike.
        let mut distinct: Vec<[u8; 3]> = Vec::new();
        for filament in &filaments {
            if !distinct.contains(filament) {
                distinct.push(*filament);
            }
        }
        let shown: HashMap<[u8; 3], Lab> = distinct.iter().copied().zip(moved_apart(&distinct)).collect();
        Self { entries: filaments.into_iter().map(|filament| Entry::new(filament, shown[&filament])).collect() }
    }

    /// The index of `color`. A new one is moved away from the others, which stay as they are; without a free index it
    /// shares the last one.
    pub fn add(&mut self, color: Rgba) -> u8 {
        let filament = rgb(color);
        let index = self.entries.iter().position(|entry| entry.filament == filament).unwrap_or_else(|| {
            if self.entries.len() < Self::CAPACITY {
                self.entries.push(Entry::new(filament, self.moved_away(filament)));
            }
            self.entries.len() - 1
        });
        u8::try_from(index).unwrap_or(u8::MAX)
    }

    /// The filament's colour in the picture; [`UNKNOWN_FILAMENT`] for an index without one.
    pub fn full(&self, index: u8) -> [u8; 3] {
        self.entries.get(usize::from(index)).map_or(rgb(UNKNOWN_FILAMENT), |entry| entry.full)
    }

    /// The darker colour of support, skirt and brim.
    pub fn dim(&self, index: u8) -> [u8; 3] {
        self.entries.get(usize::from(index)).map_or(rgb(UNKNOWN_FILAMENT), |entry| entry.dim)
    }

    /// Whether the walls of a part in this colour are so close to the ground that its outline gets lost.
    pub fn is_lost_on(&self, ground: [u8; 3], index: u8) -> bool {
        let wall = self.full(index).map(|channel| (f32::from(channel) * MIDDLE_LIGHT).round() as u8);
        Lab::from_rgb(wall).distance(Lab::from_rgb(ground)) < GROUND_DISTANCE
    }

    /// `filament` with the nearest lightness that has the distance to all entries, else the one farthest from them.
    fn moved_away(&self, filament: [u8; 3]) -> Lab {
        let wanted = Lab::from_rgb(filament).within_range();
        let others: Vec<Lab> = self.entries.iter().map(|entry| Lab::from_rgb(entry.full)).collect();
        let room = |candidate: Lab| {
            let shown = Lab::from_rgb(candidate.to_rgb());
            others.iter().map(|other| shown.distance(*other)).fold(DISTANCE, f32::min)
        };
        let way = |candidate: &Lab| (candidate.lightness - wanted.lightness).abs();

        let step = (LIGHTNESS.end() - LIGHTNESS.start()) / f32::from(LIGHTNESS_STEPS);
        let mut candidates: Vec<Lab> = (0..=LIGHTNESS_STEPS)
            .map(|count| Lab { lightness: LIGHTNESS.start() + f32::from(count) * step, ..wanted })
            .collect();
        candidates.sort_by(|left, right| way(left).total_cmp(&way(right)));

        let mut best = (wanted, room(wanted));
        for candidate in candidates {
            let found = room(candidate);
            if found > best.1 {
                best = (candidate, found);
            }
        }
        best.0
    }
}

/// Different colours with the lightness of each moved until all have their distance, as far as the range allows it.
/// Of two similar colours the lighter one stays lighter; colours that have their distance do not push each other.
fn moved_apart(colors: &[[u8; 3]]) -> Vec<Lab> {
    let wanted: Vec<Lab> = colors.iter().copied().map(Lab::from_rgb).collect();
    let mut shown: Vec<Lab> = wanted.iter().map(|color| color.within_range()).collect();
    for _ in 0..MOST_ROUNDS {
        let mut moved = false;
        for one in 0..shown.len() {
            for other in 0..one {
                let one_is_lighter = wanted[one].lightness >= wanted[other].lightness;
                let (lighter, darker) = if one_is_lighter { (one, other) } else { (other, one) };
                let missing = missing_lightness(shown[lighter], shown[darker]);
                if missing > SMALLEST_GAP {
                    shown[lighter].lightness += missing * PUSH_SHARE;
                    shown[darker].lightness -= missing * PUSH_SHARE;
                    shown[lighter] = shown[lighter].within_range();
                    shown[darker] = shown[darker].within_range();
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    shown
}

/// How much further apart in lightness two colours have to be; nothing where the hue alone tells them apart.
fn missing_lightness(lighter: Lab, darker: Lab) -> f32 {
    let hue_distance = lighter.hue_distance(darker);
    if hue_distance >= DISTANCE {
        return 0.0;
    }
    (DISTANCE.powi(2) - hue_distance.powi(2)).sqrt() - (lighter.lightness - darker.lightness)
}

/// A colour in OKLab. Two colours are as different as their distance.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lab {
    /// 0 is black, 1 is white.
    lightness: f32,
    green_red: f32,
    blue_yellow: f32,
}

impl Lab {
    fn from_rgb(color: [u8; 3]) -> Self {
        let [red, green, blue] = color.map(|channel| to_linear(f32::from(channel) / 255.0));
        let long = (0.412_221_5 * red + 0.536_332_5 * green + 0.051_446 * blue).cbrt();
        let medium = (0.211_903_5 * red + 0.680_699_5 * green + 0.107_397 * blue).cbrt();
        let short = (0.088_302_5 * red + 0.281_718_8 * green + 0.629_978_7 * blue).cbrt();
        Self {
            lightness: 0.210_454_3 * long + 0.793_617_8 * medium - 0.004_072_1 * short,
            green_red: 1.977_998_5 * long - 2.428_592_2 * medium + 0.450_593_7 * short,
            blue_yellow: 0.025_904 * long + 0.782_771_8 * medium - 0.808_675_8 * short,
        }
    }

    /// What sRGB cannot show loses chroma; hue and lightness stay.
    fn to_rgb(self) -> [u8; 3] {
        let in_range = |light: &[f32; 3]| {
            light.iter().all(|channel| (-CHANNEL_TOLERANCE..=1.0 + CHANNEL_TOLERANCE).contains(channel))
        };
        let light = (0..=CHROMA_STEPS)
            .rev()
            .map(|step| self.linear_rgb(f32::from(step) / f32::from(CHROMA_STEPS)))
            .find(in_range)
            .unwrap_or_else(|| self.linear_rgb(0.0));
        light.map(|channel| (from_linear(channel.clamp(0.0, 1.0)) * 255.0).round() as u8)
    }

    fn linear_rgb(self, chroma_share: f32) -> [f32; 3] {
        let (green_red, blue_yellow) = (self.green_red * chroma_share, self.blue_yellow * chroma_share);
        let long = (self.lightness + 0.396_337_8 * green_red + 0.215_803_8 * blue_yellow).powi(3);
        let medium = (self.lightness - 0.105_561_3 * green_red - 0.063_854_2 * blue_yellow).powi(3);
        let short = (self.lightness - 0.089_484_2 * green_red - 1.291_485_5 * blue_yellow).powi(3);
        [
            4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_9 * short,
            -1.268_438 * long + 2.609_757_4 * medium - 0.341_319_4 * short,
            -0.004_196_1 * long - 0.703_418_6 * medium + 1.707_614_7 * short,
        ]
    }

    fn within_range(self) -> Self {
        Self { lightness: self.lightness.clamp(*LIGHTNESS.start(), *LIGHTNESS.end()), ..self }
    }

    fn distance(self, other: Self) -> f32 {
        (self.lightness - other.lightness).hypot(self.hue_distance(other))
    }

    /// The distance without the lightness.
    fn hue_distance(self, other: Self) -> f32 {
        (self.green_red - other.green_red).hypot(self.blue_yellow - other.blue_yellow)
    }
}

/// From a channel of sRGB to the amount of light.
fn to_linear(channel: f32) -> f32 {
    if channel <= 0.040_45 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
}

fn from_linear(light: f32) -> f32 {
    if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::super::plate::PLATE_COLOR;
    use super::*;

    /// Rounding to whole channel values moves a colour by up to this much.
    const ROUNDING: f32 = 0.01;
    const BLACK: Rgba = [0, 0, 0, 0xFF];
    const WHITE: Rgba = [0xFF, 0xFF, 0xFF, 0xFF];
    const RED: Rgba = [0xFF, 0, 0, 0xFF];

    fn opaque(hex: u32) -> Rgba {
        let [_, red, green, blue] = hex.to_be_bytes();
        [red, green, blue, 0xFF]
    }

    /// The greys of `cb-mc4-used4-white_to_black-all_pla-t0_and_t3`.
    fn greys() -> [Rgba; 4] {
        [0x636363, 0xB4B4B4, 0x000000, 0xFFFFFF].map(opaque)
    }

    /// The colours of `cb-mc11-used11-11color-all_pla-t0_and_t10`.
    fn eleven() -> [Rgba; 11] {
        [0x636363, 0xB4B4B4, 0x000000, 0xFFFFFF, 0xFFEB31, 0x7841CE, 0x115877, 0xED1E79, 0x2EBDEF, 0x345B2F, 0x800080]
            .map(opaque)
    }

    fn all_full(palette: &Palette, count: usize) -> Vec<[u8; 3]> {
        (0..count).map(|index| palette.full(index as u8)).collect()
    }

    fn assert_close(found: [u8; 3], expected: u32) {
        let expected = rgb(opaque(expected));
        let near = found.iter().zip(expected).all(|(found, expected)| found.abs_diff(expected) <= 1);
        assert!(near, "{found:02X?} instead of {expected:02X?}");
    }

    #[test]
    fn eleven_colours_keep_the_distance_where_the_range_allows_it() {
        // The greys with black, white, petrol, blue and dark green need more than the range has.
        const CROWDED: [usize; 7] = [0, 1, 2, 3, 6, 8, 9];
        let filaments = eleven().map(|color| Lab::from_rgb(rgb(color)));
        let palette = Palette::new(&eleven());
        let shown: Vec<Lab> = all_full(&palette, 11).into_iter().map(Lab::from_rgb).collect();

        for one in 0..shown.len() {
            for other in 0..one {
                let least = if CROWDED.contains(&one) && CROWDED.contains(&other) { 0.11 } else { DISTANCE };
                let distance = shown[one].distance(shown[other]);
                assert!(distance > least - ROUNDING, "{distance} between {one} and {other}");

                // The lightness tells only colours of a similar hue apart, so only their order counts.
                if filaments[one].hue_distance(filaments[other]) < DISTANCE {
                    let was_lighter = filaments[one].lightness > filaments[other].lightness;
                    assert_eq!(shown[one].lightness > shown[other].lightness, was_lighter, "{one} and {other}");
                }
            }
        }
    }

    /// The numbers of the approved picture (`spike.rs`): hues that are far apart stay, similar ones move.
    #[test]
    fn eleven_colours_move_as_in_the_approved_picture() {
        let palette = Palette::new(&eleven());
        let expected = [0.702, 0.838, 0.45, 0.95, 0.928, 0.566, 0.613, 0.619, 0.766, 0.533, 0.45];

        for (index, expected) in expected.into_iter().enumerate() {
            let lightness = Lab::from_rgb(palette.full(index as u8)).lightness;
            assert!((lightness - expected).abs() < ROUNDING, "{lightness} instead of {expected} for {index}");
        }
    }

    #[test]
    fn the_greys_of_a_print_move_apart() {
        let palette = Palette::new(&greys());

        for (index, expected) in [0x838383, 0xB4B4B4, 0x555555, 0xEEEEEE].into_iter().enumerate() {
            assert_close(palette.full(index as u8), expected);
        }
    }

    #[test]
    fn black_alone_becomes_a_dark_grey() {
        let lightness = Lab::from_rgb(Palette::new(&[BLACK]).full(0)).lightness;

        assert!((lightness - 0.45).abs() < ROUNDING, "{lightness}");
    }

    #[test]
    fn a_colour_with_enough_distance_stays() {
        assert_eq!(all_full(&Palette::new(&[RED, opaque(0x2EBDEF)]), 2), [[0xFF, 0, 0], [0x2E, 0xBD, 0xEF]]);
    }

    #[test]
    fn equal_colours_stay_equal() {
        let palette = Palette::new(&[BLACK, opaque(0x101010), BLACK]);

        assert_eq!(palette.full(0), palette.full(2));
        assert_ne!(palette.full(0), palette.full(1));
    }

    #[test]
    fn an_equal_colour_returns_its_index() {
        let mut palette = Palette::new(&greys());

        assert_eq!(palette.add(opaque(0xB4B4B4)), 1);
        assert_eq!(palette.add(RED), 4);
        assert_eq!(palette.add(RED), 4);
    }

    #[test]
    fn a_colour_added_later_moves_alone() {
        let mut palette = Palette::new(&greys());
        let before = all_full(&palette, 4);

        let added = palette.add(opaque(0x646464));

        assert_eq!(added, 4);
        assert_eq!(all_full(&palette, 4), before);
        assert!(!before.contains(&palette.full(added)));
    }

    #[test]
    fn an_added_colour_keeps_the_distance_where_there_is_room() {
        let mut palette = Palette::new(&[BLACK, WHITE]);

        let added = palette.add(opaque(0x101010));

        let added = Lab::from_rgb(palette.full(added));
        for other in [0, 1] {
            let distance = added.distance(Lab::from_rgb(palette.full(other)));
            assert!(distance > 0.16 - ROUNDING, "{distance} to {other}");
        }
    }

    #[test]
    fn dimmed_black_differs_from_black_and_from_the_ground() {
        let palette = Palette::new(&[BLACK, WHITE]);

        let lightness = |color| Lab::from_rgb(color).lightness;
        assert!((lightness(palette.dim(0)) - 0.32).abs() < ROUNDING);
        assert!((lightness(palette.dim(1)) - 0.95 * 0.6).abs() < ROUNDING);
        assert_ne!(palette.dim(0), palette.full(0));
    }

    #[test]
    fn dark_and_grey_filaments_are_lost_on_the_plate_and_colourful_ones_are_not() {
        let is_lost = |hex| Palette::new(&[opaque(hex)]).is_lost_on(PLATE_COLOR, 0);
        for hex in [0x000000, 0x262A30, 0x5C6570, 0x636363, 0x0A1A3A] {
            assert!(is_lost(hex), "{hex:06X}");
        }
        for hex in [0xF76707, 0xED1E24, 0x2EBDEF, 0xFFEB31, 0xB4B4B4, 0xFFFFFF] {
            assert!(!is_lost(hex), "{hex:06X}");
        }
    }

    #[test]
    fn an_unknown_index_shows_the_unknown_filament() {
        let palette = Palette::new(&[]);

        assert_eq!(palette.full(3), rgb(UNKNOWN_FILAMENT));
    }

    #[test]
    fn more_colours_than_indices_share_the_last_one() {
        let greys: Vec<Rgba> = (0..=u8::MAX).map(|level| [level, 0, 0, 0xFF]).collect();
        let mut palette = Palette::new(&greys);

        assert_eq!(palette.add(WHITE), u8::MAX);
    }
}
