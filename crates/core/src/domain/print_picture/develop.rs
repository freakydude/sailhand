//! From the canvas to the finished picture: only here the ink of a pixel becomes a colour.

use super::filaments::Filaments;
use super::plate::{PLATE_COLOR, Plate, mixed};
use super::{Canvas, Ink, OVERSAMPLING, PictureImage, Shade};

/// Share of the full colour for what is still to be printed.
const PLANNED_TONE: f32 = 0.24;
/// The same on the plate, the rest is the colour of the plate.
const PLANNED_SHARE: f32 = 0.3;
/// Edge of a part that would get lost on the plate.
const EDGE_COLOR: [f32; 3] = [190.0, 196.0, 204.0];
const EDGE_SHARE: f32 = 0.7;
/// The lower part of the picture in which a stack that runs out fades.
const FADE_SHARE: f32 = 0.2;

/// Radii in pixels of the picture.
const DOT_RADIUS: f32 = 3.5;
const RING_RADIUS: f32 = 5.0;
const DOT_COLOR: [f32; 3] = [255.0; 3];
const RING_COLOR: [f32; 3] = [0.0; 3];

const CHANNELS: usize = 4;
const PIXELS_PER_POINT: f32 = (OVERSAMPLING * OVERSAMPLING) as f32;

/// What the picture shows besides the canvas; the default is the plain whole part.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Accents {
    /// [`Ink::layer`] of the current layer: its printed lines shine in the full colour.
    pub current_layer: Option<u16>,
    /// The stack runs out of the picture at the foot.
    pub fades_out: bool,
    /// The nozzle, in canvas pixels.
    pub nozzle: Option<[f32; 2]>,
    /// The bed under the print.
    pub plate: Option<Plate>,
}

/// The canvas at half its size, on the plate; clear where neither is.
pub(super) fn develop(canvas: &Canvas, filaments: &Filaments, accents: Accents) -> PictureImage {
    let [width, height] = [canvas.size().width, canvas.size().height].map(|side| side / OVERSAMPLING);
    let colors: Vec<[[f32; 3]; 2]> = filaments.shown().map(|pair| pair.map(|color| color.map(f32::from))).collect();
    // Only on the plate parts get lost; on clear ground the colours are far enough from black.
    let needs_edge: Vec<bool> = match accents.plate {
        Some(_) => filaments.lost_on(PLATE_COLOR).collect(),
        None => vec![false; colors.len()],
    };
    let mut pixels = Vec::with_capacity(width as usize * height as usize * CHANNELS);
    let mut points = vec![Point::default(); width as usize];
    for y in 0..height {
        points.fill(Point::default());
        for row in 0..OVERSAMPLING {
            let row = y * OVERSAMPLING + row;
            let inks = canvas.row(row);
            for (x, ink) in inks.enumerate().filter_map(|(x, ink)| Some((x, ink?))) {
                let filament = usize::from(ink.filament);
                let mut color = seen(&ink, colors[filament][usize::from(ink.dim)], &accents);
                if needs_edge[filament] && ink.shade != Shade::Planned && canvas.is_edge(x, row as usize) {
                    color = mixed(color, EDGE_COLOR, EDGE_SHARE);
                }
                points[x / OVERSAMPLING as usize].add(color);
            }
        }
        let opacity = if accents.fades_out { opacity_at(y, height) } else { 1.0 };
        pixels.extend(points.iter().enumerate().flat_map(|(x, point)| {
            let pixel = point.rgba(opacity);
            match accents.plate.filter(|_| pixel[3] < u8::MAX) {
                Some(plate) => on_plate(&plate, [x as u32, y], pixel),
                None => pixel,
            }
        }));
    }
    let mut image = PictureImage { width, height, pixels };
    if let Some(nozzle) = accents.nozzle {
        let centre = nozzle.map(|side| side / OVERSAMPLING as f32);
        paint_disc(&mut image, centre, RING_RADIUS, RING_COLOR);
        paint_disc(&mut image, centre, DOT_RADIUS, DOT_COLOR);
    }
    image
}

/// The colour of the filament as this ink shows it.
fn seen(ink: &Ink, filament: [f32; 3], accents: &Accents) -> [f32; 3] {
    let light = match ink.shade {
        Shade::Planned if accents.plate.is_some() => {
            return mixed(PLATE_COLOR.map(f32::from), filament, PLANNED_SHARE);
        }
        Shade::Planned => PLANNED_TONE,
        Shade::Lit(_) if accents.current_layer == Some(ink.layer) => 1.0,
        Shade::Lit(light) => light,
    };
    filament.map(|channel| channel * light)
}

/// `print` over the plate at this pixel of the picture.
fn on_plate(plate: &Plate, [x, y]: [u32; 2], print: [u8; CHANNELS]) -> [u8; CHANNELS] {
    let (color, cover) = plate.at([x, y].map(|side| (side as f32 + 0.5) * OVERSAMPLING as f32));
    let [red, green, blue] = color.map(to_channel);
    let mut pixel = [red, green, blue, to_channel(cover * 255.0)];
    let [above @ .., alpha] = print;
    if alpha > 0 {
        lay_over(&mut pixel, above.map(f32::from), f32::from(alpha) / 255.0);
    }
    pixel
}

fn opacity_at(y: u32, height: u32) -> f32 {
    let to_foot = (height - y) as f32 / height as f32;
    (to_foot / FADE_SHARE).min(1.0)
}

/// Sum of the canvas pixels behind one pixel of the picture.
#[derive(Clone, Copy, Default)]
struct Point {
    sum: [f32; 3],
    covered: f32,
}

impl Point {
    fn add(&mut self, color: [f32; 3]) {
        for (sum, channel) in self.sum.iter_mut().zip(color) {
            *sum += channel;
        }
        self.covered += 1.0;
    }

    fn rgba(&self, opacity: f32) -> [u8; CHANNELS] {
        if self.covered == 0.0 {
            return [0; CHANNELS];
        }
        let [red, green, blue] = self.sum.map(|sum| to_channel(sum / self.covered));
        [red, green, blue, to_channel(self.covered / PIXELS_PER_POINT * opacity * 255.0)]
    }
}

fn to_channel(value: f32) -> u8 {
    // The cast cuts off the fraction and saturates.
    (value + 0.5) as u8
}

/// Lays a disc with smooth edges over the picture; `centre` and `radius` in its pixels.
fn paint_disc(image: &mut PictureImage, centre: [f32; 2], radius: f32, color: [f32; 3]) {
    let [columns, rows] = [(centre[0], image.width), (centre[1], image.height)].map(|(middle, side)| {
        let first = (middle - radius - 1.0).max(0.0) as u32;
        first..((middle + radius + 2.0).max(0.0) as u32).min(side)
    });
    for y in rows {
        for x in columns.clone() {
            let distance = (x as f32 + 0.5 - centre[0]).hypot(y as f32 + 0.5 - centre[1]);
            let cover = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if cover > 0.0 {
                let start = (y as usize * image.width as usize + x as usize) * CHANNELS;
                lay_over(&mut image.pixels[start..start + CHANNELS], color, cover);
            }
        }
    }
}

fn lay_over(pixel: &mut [u8], color: [f32; 3], cover: f32) {
    let below = f32::from(pixel[3]) / 255.0 * (1.0 - cover);
    let alpha = cover + below;
    for (channel, above) in pixel.iter_mut().zip(color) {
        *channel = to_channel((above * cover + f32::from(*channel) * below) / alpha);
    }
    pixel[3] = to_channel(alpha * 255.0);
}

#[cfg(test)]
mod tests {
    use super::super::{FlatArea, Framing, Palette, PixelSize, ToolColour, View, flat};
    use super::*;
    use crate::color::Rgba;
    use crate::sources::klipper::{Bed, BedPoint};

    const SIZE: PixelSize = PixelSize { width: 40, height: 40 };
    const ORANGE: Rgba = [0xF7, 0x67, 0x07, 0xFF];

    fn filaments() -> Filaments {
        Filaments::new(&[ToolColour::Loaded(ORANGE)])
    }

    /// A canvas covered completely by one line.
    fn covered(shade: Shade, dim: bool) -> Canvas {
        let mut canvas = Canvas::new(SIZE);
        canvas.line([-50.0, 40.0], [130.0, 40.0], 60.0, 1.0, Ink { layer: 7, filament: 0, dim, shade });
        canvas
    }

    fn pixel(image: &PictureImage, x: usize, y: usize) -> [u8; 4] {
        image.pixels[(y * image.width as usize + x) * 4..][..4].try_into().unwrap()
    }

    fn times(color: [u8; 3], tone: f32) -> [u8; 4] {
        let [red, green, blue] = color.map(|channel| (f32::from(channel) * tone).round() as u8);
        [red, green, blue, 255]
    }

    #[test]
    fn planned_is_pale_printed_is_full_and_finished_is_lit() {
        let full = Palette::new(&[ORANGE]).full(0);
        let current = Accents { current_layer: Some(7), ..Accents::default() };
        let middle = |shade, accents| pixel(&develop(&covered(shade, false), &filaments(), accents), 20, 20);

        assert_eq!(middle(Shade::Planned, current), times(full, 0.24));
        assert_eq!(middle(Shade::Lit(0.6), current), times(full, 1.0));
        let finished = Accents { current_layer: Some(8), ..Accents::default() };
        assert_eq!(middle(Shade::Lit(0.6), finished), times(full, 0.6));
        assert_eq!(middle(Shade::Lit(0.6), Accents::default()), times(full, 0.6));
    }

    const BLACK: Rgba = [0, 0, 0, 0xFF];

    /// The middle of the picture lies in the middle of a square bed with this side in mm, away from grid lines.
    fn on_bed(side: f64) -> Accents {
        let area = FlatArea::around([[1.0, 1.0], [4.0, 4.0]].map(flat)).unwrap();
        let view = View::fit(area, 1.0, Framing::Fixed, SIZE);
        let point = |offset: f64| BedPoint { x: 2.5 + offset, y: 2.5 + offset };
        let bed = Bed { min: point(-side / 2.0), max: point(side / 2.0) };
        Accents { plate: Some(Plate::new(bed, view, 0)), ..Accents::default() }
    }

    /// A canvas with one line across the middle, 20 canvas pixels high.
    fn with_line(shade: Shade) -> Canvas {
        let mut canvas = Canvas::new(SIZE);
        canvas.line([-50.0, 40.0], [130.0, 40.0], 10.0, 1.0, Ink { layer: 7, filament: 0, dim: false, shade });
        canvas
    }

    #[test]
    fn the_ground_is_the_plate_and_beside_the_bed_clear() {
        let empty = Canvas::new(SIZE);
        let [red, green, blue] = PLATE_COLOR;
        let small = develop(&empty, &filaments(), on_bed(1.5));
        assert_eq!(pixel(&small, 20, 20), [red, green, blue, 255]);
        assert_eq!(pixel(&small, 0, 0), [0; 4]);
        let large = develop(&empty, &filaments(), on_bed(300.0));
        assert!(large.pixels.chunks(4).all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn only_a_filament_like_the_plate_gets_an_edge() {
        let columns = |color: Rgba, accents| {
            let filaments = Filaments::new(&[ToolColour::Loaded(color)]);
            let image = develop(&with_line(Shade::Lit(0.6)), &filaments, accents);
            [15, 20].map(|y| pixel(&image, 20, y))
        };
        let [edge, inside] = columns(BLACK, on_bed(300.0));
        assert_eq!(inside, times(Palette::new(&[BLACK]).full(0), 0.6));
        assert!(edge[0] > 2 * inside[0], "{edge:?} beside {inside:?}");

        let [edge, inside] = columns(ORANGE, on_bed(300.0));
        assert_eq!(edge, inside);
        let [edge, inside] = columns(BLACK, Accents::default());
        assert_eq!(edge, inside, "on black the lifted colour is enough");
    }

    #[test]
    fn planned_lines_are_pale_on_the_plate_without_an_edge() {
        let filaments = Filaments::new(&[ToolColour::Loaded(BLACK)]);
        let image = develop(&with_line(Shade::Planned), &filaments, on_bed(300.0));
        let full = Palette::new(&[BLACK]).full(0).map(f32::from);
        let [red, green, blue] = mixed(PLATE_COLOR.map(f32::from), full, 0.3).map(|channel| channel.round() as u8);
        assert_eq!([15, 20].map(|y| pixel(&image, 20, y)), [[red, green, blue, 255]; 2]);
    }

    #[test]
    fn support_and_brim_take_the_darker_colour() {
        let image = develop(&covered(Shade::Lit(1.0), true), &filaments(), Accents::default());
        assert_eq!(pixel(&image, 20, 20), times(Palette::new(&[ORANGE]).dim(0), 1.0));
    }

    #[test]
    fn empty_pixels_are_clear_and_edges_are_smooth() {
        let mut canvas = Canvas::new(SIZE);
        let ink = Ink { layer: 0, filament: 0, dim: false, shade: Shade::Lit(1.0) };
        // Rows 20 to 22 of the canvas: all of row 10 of the picture and half of row 11.
        canvas.line([-10.0, 21.5], [90.0, 21.5], 1.4, 1.0, ink);
        let image = develop(&canvas, &filaments(), Accents::default());

        assert_eq!((image.width, image.height, image.pixels.len()), (40, 40, 40 * 40 * 4));
        assert_eq!(pixel(&image, 20, 9), [0; 4]);
        assert_eq!(pixel(&image, 20, 10), times(Palette::new(&[ORANGE]).full(0), 1.0));
        assert_eq!(pixel(&image, 20, 11)[3], 128);
        assert_eq!(pixel(&image, 20, 11)[..3], pixel(&image, 20, 10)[..3], "the ground must not darken the edge");
        assert_eq!(pixel(&image, 20, 12), [0; 4]);
    }

    #[test]
    fn only_a_stack_that_runs_out_fades_in_the_lower_fifth() {
        let canvas = covered(Shade::Lit(0.6), false);
        let alphas = |fades_out| {
            let image = develop(&canvas, &filaments(), Accents { fades_out, ..Accents::default() });
            (0..40).map(|y| pixel(&image, 20, y)[3]).collect::<Vec<_>>()
        };
        assert!(alphas(false).iter().all(|alpha| *alpha == 255));
        let fading = alphas(true);
        assert!(fading[..=32].iter().all(|alpha| *alpha == 255));
        assert!(fading[32..].is_sorted_by(|above, below| above > below));
        assert_eq!((fading[36], fading[39]), (128, 32));
    }

    #[test]
    fn the_nozzle_is_a_white_dot_in_a_black_ring() {
        let canvas = covered(Shade::Lit(1.0), false);
        let plain = develop(&canvas, &filaments(), Accents::default());
        // In canvas pixels, so it lies at 20.5/10.5 of the picture.
        let dotted = develop(&canvas, &filaments(), Accents { nozzle: Some([41.0, 21.0]), ..Accents::default() });

        assert_eq!([0, 2, 3].map(|off| pixel(&dotted, 20 + off, 10)), [[255; 4]; 3]);
        assert_eq!(pixel(&dotted, 24, 10), [0, 0, 0, 255]);
        assert_eq!(pixel(&dotted, 26, 10), pixel(&plain, 26, 10));
        assert_eq!(pixel(&plain, 20, 10), pixel(&plain, 26, 10));
    }

    #[test]
    fn the_dot_stands_out_from_clear_ground_and_may_leave_the_picture() {
        let canvas = Canvas::new(SIZE);
        let image = develop(&canvas, &filaments(), Accents { nozzle: Some([0.0, 40.0]), ..Accents::default() });
        assert_eq!(pixel(&image, 0, 20), [255; 4]);
        assert_eq!(pixel(&image, 4, 20), [0, 0, 0, 248], "the smooth edge of the ring");
        assert_eq!(pixel(&image, 7, 20), [0; 4]);
        develop(&canvas, &filaments(), Accents { nozzle: Some([-500.0, 900.0]), ..Accents::default() });
    }
}
