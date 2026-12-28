//! Draws lines into a buffer that keeps the highest one per pixel, so the order of drawing does not matter. How pixels
//! are stored and filled stays in here; nothing outside may depend on it.

use super::PixelSize;
use std::ops::Range;

/// What a line leaves on the pixels it covers. The colour is worked out only when the picture is developed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub layer: u16,
    /// Index of the colour.
    pub filament: u8,
    /// Support, skirt and brim are darker than the part.
    pub dim: bool,
    pub shade: Shade,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shade {
    /// Still to be printed.
    Planned,
    /// Printed, with the light of [`super::View::light`]; kept in steps of 1/255.
    Lit(f32),
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    /// In 0.01 mm. Above 655 mm all heights count as equal, there the later line wins.
    height: u16,
    layer: u16,
    filament: u8,
    /// [`PLANNED`] or the light in steps of 1/255.
    shade: u8,
    cover: Cover,
}

// The canvas of an 800x480 display stays at about 2.5 MB.
const _: () = assert!(size_of::<Pixel>() <= 8);

#[derive(Clone, Copy, Default, PartialEq)]
enum Cover {
    #[default]
    Empty,
    Full,
    Dim,
}

const PLANNED: u8 = 0;
/// Of a pixel in [`Canvas::planes`].
const PLANE_BYTES: usize = 4;
const HEIGHT_STEPS_PER_MM: f32 = 100.0;
const LIGHT_STEPS: f32 = 255.0;

/// In canvas pixels. An edge is this wide ...
const EDGE_WIDTH: usize = 2;
/// ... and has at least this much empty ground beside it; smaller holes have no edge.
const SMALLEST_GAP: usize = 10;

impl Cover {
    const ALL: [Self; 3] = [Self::Empty, Self::Full, Self::Dim];
}

impl Pixel {
    fn new(z: f32, ink: Ink) -> Self {
        Self {
            // Rounded by the cast, which also saturates: a height below the bed counts as 0.
            height: (z * HEIGHT_STEPS_PER_MM + 0.5) as u16,
            layer: ink.layer,
            filament: ink.filament,
            shade: match ink.shade {
                Shade::Planned => PLANNED,
                Shade::Lit(light) => ((light * LIGHT_STEPS + 0.5) as u8).max(PLANNED + 1),
            },
            cover: if ink.dim { Cover::Dim } else { Cover::Full },
        }
    }

    fn ink(self) -> Option<Ink> {
        (self.cover != Cover::Empty).then(|| Ink {
            layer: self.layer,
            filament: self.filament,
            dim: self.cover == Cover::Dim,
            shade: match self.shade {
                PLANNED => Shade::Planned,
                light => Shade::Lit(f32::from(light) / LIGHT_STEPS),
            },
        })
    }
}

pub struct Canvas {
    width: usize,
    height: usize,
    /// Row by row, used as a ring so that scrolling only touches the rows that come in.
    pixels: Vec<Pixel>,
    /// Where the top row of the canvas lies in the ring.
    top: usize,
    shift: i32,
}

impl Canvas {
    /// An empty canvas for a picture of this size, itself twice as large in both directions.
    pub fn new(size: PixelSize) -> Self {
        let PixelSize { width, height } = size.oversampled();
        let (width, height) = (width as usize, height as usize);
        Self { width, height, pixels: vec![Pixel::default(); width * height], top: 0, shift: 0 }
    }

    /// Draws a line with round ends. Both ends are given as [`super::View::place`] answers, `radius` as
    /// [`super::View::radius`] does; the canvas adds its own shift. `z` in mm decides on each pixel: a line covers
    /// what is lower or equally high, because the higher point is always the nearer one.
    pub fn line(&mut self, from: [f32; 2], to: [f32; 2], radius: f32, z: f32, ink: Ink) {
        let shift = self.shift as f32;
        let capsule = Capsule::new([from[0], from[1] + shift], [to[0], to[1] + shift], radius);
        if centres_within(capsule.extent(0), self.width).is_empty() {
            return;
        }
        let pixel = Pixel::new(z, ink);
        for y in centres_within(capsule.extent(1), self.height) {
            let columns = centres_within(capsule.cut(y as f32 + 0.5), self.width);
            if columns.is_empty() {
                continue;
            }
            for below in &mut self.row_mut(y)[columns] {
                if pixel.height >= below.height {
                    *below = pixel;
                }
            }
        }
    }

    /// Moves what is drawn until it lies `shift` rows below its [`super::View::place`]. Rows that leave the canvas
    /// are lost, rows that come in are empty.
    pub fn scroll_to(&mut self, shift: i32) {
        let down = i64::from(shift) - i64::from(self.shift);
        self.shift = shift;
        let rows = usize::try_from(down.unsigned_abs()).unwrap_or(usize::MAX);
        if rows >= self.height {
            self.pixels.fill(Pixel::default());
            return;
        }
        let incoming = if down >= 0 {
            self.top = (self.top + self.height - rows) % self.height;
            0..rows
        } else {
            self.top = (self.top + rows) % self.height;
            self.height - rows..self.height
        };
        for y in incoming {
            self.row_mut(y).fill(Pixel::default());
        }
    }

    /// The canvas as an RGBA image, twice as wide: in every row first height and layer of all pixels, then the rest of
    /// them. So like stands next to like, which packs best.
    pub(super) fn planes(&self) -> Vec<u8> {
        let mut planes = Vec::with_capacity(self.pixels.len() * 2 * PLANE_BYTES);
        for y in 0..self.height {
            let row = &self.pixels[self.row_range(y)];
            for pixel in row {
                planes.extend(pixel.height.to_be_bytes());
                planes.extend(pixel.layer.to_be_bytes());
            }
            for pixel in row {
                planes.extend([pixel.filament, pixel.shade, pixel.cover as u8, u8::MAX]);
            }
        }
        planes
    }

    /// The canvas for a picture of this size from its [`planes`](Self::planes); `None` if they are none of it or name
    /// a filament from `filaments` on.
    pub(super) fn from_planes(size: PixelSize, planes: &[u8], filaments: usize) -> Option<Self> {
        let mut canvas = Self::new(size);
        let row_bytes = canvas.width * PLANE_BYTES;
        if planes.len() != canvas.pixels.len() * 2 * PLANE_BYTES || canvas.pixels.is_empty() {
            return None;
        }
        let rows = planes.chunks_exact(2 * row_bytes).zip(canvas.pixels.chunks_exact_mut(canvas.width));
        for (planes, pixels) in rows {
            let (places, looks) = planes.split_at(row_bytes);
            let halves = places.as_chunks::<PLANE_BYTES>().0.iter().zip(looks.as_chunks::<PLANE_BYTES>().0);
            for (pixel, (place, [filament, shade, cover, _])) in pixels.iter_mut().zip(halves) {
                let cover = *Cover::ALL.get(usize::from(*cover))?;
                if cover != Cover::Empty && usize::from(*filament) >= filaments {
                    return None;
                }
                *pixel = Pixel {
                    height: u16::from_be_bytes([place[0], place[1]]),
                    layer: u16::from_be_bytes([place[2], place[3]]),
                    filament: *filament,
                    shade: *shade,
                    cover,
                };
            }
        }
        Some(canvas)
    }

    /// Twice the size of the picture.
    pub fn size(&self) -> PixelSize {
        PixelSize { width: self.width as u32, height: self.height as u32 }
    }

    /// The pixels of a row from left to right, `None` where nothing is drawn. Rows count from the top of the canvas as
    /// it is now, so a [`super::View::place`] lies [`super::View::shift`] rows further down. Panics below the last row.
    pub fn row(&self, y: u32) -> impl ExactSizeIterator<Item = Option<Ink>> + '_ {
        self.pixels[self.row_range(y as usize)].iter().map(|pixel| pixel.ink())
    }

    /// Whether a drawn pixel lies at the edge of what is drawn, seen along its row and its column. The border of the canvas
    /// is no edge. `x` and `y` count as in [`Self::row`].
    pub fn is_edge(&self, x: usize, y: usize) -> bool {
        const DIRECTIONS: [[isize; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
        DIRECTIONS.iter().any(|[right, down]| {
            (EDGE_WIDTH..EDGE_WIDTH + SMALLEST_GAP).all(|steps| {
                let steps = steps as isize;
                let place = x.checked_add_signed(right * steps).zip(y.checked_add_signed(down * steps));
                place.is_some_and(|(x, y)| self.is_empty_at(x, y))
            })
        })
    }

    /// False outside of the canvas.
    fn is_empty_at(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.pixels[self.row_range(y)][x].cover == Cover::Empty
    }

    fn row_mut(&mut self, y: usize) -> &mut [Pixel] {
        let range = self.row_range(y);
        &mut self.pixels[range]
    }

    fn row_range(&self, y: usize) -> Range<usize> {
        assert!(y < self.height, "row {y} of {}", self.height);
        let row = self.top + y;
        let start = if row < self.height { row } else { row - self.height } * self.width;
        start..start + self.width
    }
}

/// The pixels, out of `count` from 0 on, whose centre lies in the interval.
fn centres_within([low, high]: [f32; 2], count: usize) -> Range<usize> {
    // Casts instead of `floor` and `ceil`, which are slow library calls on some targets. They cut off the fraction and
    // saturate, so what lies left of or above the canvas becomes 0.
    let first = low - 0.5;
    let whole = first as usize;
    let start = if whole as f32 >= first { whole } else { whole.saturating_add(1) };
    start..((high + 0.5) as usize).min(count)
}

/// All points within `radius` of a line. It is convex, so every row cuts it in one interval.
struct Capsule {
    from: [f32; 2],
    to: [f32; 2],
    radius: f32,
    along: [f32; 2],
    length: f32,
}

/// In pixels; below it the round ends alone are the line, and a direction is not worth dividing by.
const NO_LENGTH: f32 = 1e-4;

impl Capsule {
    fn new(from: [f32; 2], to: [f32; 2], radius: f32) -> Self {
        let along = [to[0] - from[0], to[1] - from[1]];
        let length = (along[0] * along[0] + along[1] * along[1]).sqrt();
        Self { from, to, radius, along, length }
    }

    fn extent(&self, axis: usize) -> [f32; 2] {
        let (from, to) = (self.from[axis], self.to[axis]);
        [from.min(to) - self.radius, from.max(to) + self.radius]
    }

    /// Where the row at the height `y` lies inside: the hull of its cuts with both round ends and the band between.
    fn cut(&self, y: f32) -> [f32; 2] {
        hull(hull(self.end_cut(self.from, y), self.end_cut(self.to, y)), self.band_cut(y))
    }

    fn end_cut(&self, centre: [f32; 2], y: f32) -> [f32; 2] {
        let off = y - centre[1];
        let half_squared = self.radius * self.radius - off * off;
        if half_squared < 0.0 {
            return NOTHING;
        }
        let half = half_squared.sqrt();
        [centre[0] - half, centre[0] + half]
    }

    /// The band holds the points beside the line: at most `radius` away from it and between its ends.
    fn band_cut(&self, y: f32) -> [f32; 2] {
        if self.length < NO_LENGTH {
            return NOTHING;
        }
        let [dx, dy] = self.along;
        let off = y - self.from[1];
        let reach = self.radius * self.length;
        let beside = solve(dy, off * dx - reach, off * dx + reach);
        let between = solve(dx, -off * dy, self.length * self.length - off * dy);
        let (low, high) = (beside[0].max(between[0]), beside[1].min(between[1]));
        if low <= high { [self.from[0] + low, self.from[0] + high] } else { NOTHING }
    }
}

/// An interval without points; leaves a [`hull`] unchanged.
const NOTHING: [f32; 2] = [f32::INFINITY, f32::NEG_INFINITY];

fn hull(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// All x with `low <= factor * x <= high`.
fn solve(factor: f32, low: f32, high: f32) -> [f32; 2] {
    /// Across a canvas such a slope stays far below a pixel.
    const NO_SLOPE: f32 = 1e-6;
    if factor.abs() < NO_SLOPE {
        return if low <= 0.0 && high >= 0.0 { [f32::NEG_INFINITY, f32::INFINITY] } else { NOTHING };
    }
    let (a, b) = (low / factor, high / factor);
    [a.min(b), a.max(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PixelSize = PixelSize { width: 20, height: 15 };
    const WIDTH: usize = 40;
    const HEIGHT: usize = 30;

    fn ink(layer: u16) -> Ink {
        Ink { layer, filament: 3, dim: false, shade: Shade::Lit(1.0) }
    }

    fn rows(canvas: &Canvas) -> Vec<Vec<Option<Ink>>> {
        (0..canvas.size().height).map(|y| canvas.row(y).collect()).collect()
    }

    fn is_empty(canvas: &Canvas) -> bool {
        rows(canvas).iter().flatten().all(Option::is_none)
    }

    fn distance(point: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
        let along = [to[0] - from[0], to[1] - from[1]];
        let offset = [point[0] - from[0], point[1] - from[1]];
        let length_squared = along[0] * along[0] + along[1] * along[1];
        let share = if length_squared == 0.0 {
            0.0
        } else {
            ((offset[0] * along[0] + offset[1] * along[1]) / length_squared).clamp(0.0, 1.0)
        };
        (offset[0] - share * along[0]).hypot(offset[1] - share * along[1])
    }

    #[test]
    fn a_new_canvas_is_empty_and_twice_the_size() {
        let canvas = Canvas::new(SIZE);
        assert_eq!(canvas.size(), PixelSize { width: 40, height: 30 });
        let rows = rows(&canvas);
        assert_eq!((rows.len(), rows[0].len()), (HEIGHT, WIDTH));
        assert!(is_empty(&canvas));
    }

    #[test]
    fn a_line_fills_the_pixels_whose_centre_is_within_its_radius() {
        let lines = [
            ("flat", [5.0, 10.2], [30.0, 10.2]),
            ("almost flat", [5.0, 10.2], [30.0, 10.2001]),
            ("steep", [12.3, 4.0], [12.3, 25.0]),
            ("almost steep", [12.3, 25.0], [12.4, 4.0]),
            ("diagonal", [6.1, 5.3], [31.7, 24.9]),
            ("other diagonal", [31.7, 5.3], [6.1, 24.9]),
            ("very short", [15.2, 15.7], [15.21, 15.69]),
            ("a point", [15.2, 15.7], [15.2, 15.7]),
            ("across the left edge", [-12.0, 8.1], [9.0, 14.3]),
            ("across the right and lower edge", [30.4, 20.0], [55.0, 47.0]),
            ("across the whole canvas", [-30.0, -25.0], [70.0, 60.0]),
            ("along the upper edge", [3.0, -0.8], [33.0, -0.4]),
        ];
        for (name, from, to) in lines {
            for radius in [0.6, 1.7, 6.3] {
                let mut canvas = Canvas::new(SIZE);
                canvas.line(from, to, radius, 1.0, ink(1));
                let rows = rows(&canvas);
                for (y, row) in rows.iter().enumerate() {
                    for (x, pixel) in row.iter().enumerate() {
                        let gap = distance([x as f32 + 0.5, y as f32 + 0.5], from, to) - radius;
                        // On the very edge rounding may decide either way.
                        if gap.abs() > 1e-3 {
                            assert_eq!(pixel.is_some(), gap < 0.0, "{name}, radius {radius}, pixel {x}/{y}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn crossing_lines_look_the_same_in_either_order() {
        let low = ([4.0, 4.0], [34.0, 24.0], 0.2, ink(1));
        let high = ([34.0, 4.0], [4.0, 24.0], 0.4, ink(2));
        let draw = |lines: [([f32; 2], [f32; 2], f32, Ink); 2]| {
            let mut canvas = Canvas::new(SIZE);
            for (from, to, z, ink) in lines {
                canvas.line(from, to, 2.0, z, ink);
            }
            rows(&canvas)
        };
        let drawn = draw([low, high]);
        assert_eq!(drawn, draw([high, low]));
        assert_eq!(drawn[14][19], Some(ink(2)));
        assert_eq!(drawn[4][4], Some(ink(1)));
    }

    #[test]
    fn at_the_same_height_the_later_line_wins() {
        let mut canvas = Canvas::new(SIZE);
        let planned = Ink { shade: Shade::Planned, ..ink(1) };
        canvas.line([5.0, 10.0], [30.0, 10.0], 1.0, 0.2, planned);
        canvas.line([5.0, 10.0], [15.0, 10.0], 1.0, 0.2, ink(1));
        let row: Vec<_> = canvas.row(10).collect();
        assert_eq!((row[8], row[25]), (Some(ink(1)), Some(planned)));
    }

    #[test]
    fn heights_differ_from_a_hundredth_of_a_millimetre_on() {
        let mut canvas = Canvas::new(SIZE);
        canvas.line([5.0, 10.0], [30.0, 10.0], 1.0, 300.01, ink(2));
        canvas.line([5.0, 10.0], [30.0, 10.0], 1.0, 300.0, ink(1));
        assert_eq!(canvas.row(10).nth(15), Some(Some(ink(2))));
    }

    #[test]
    fn the_ink_can_be_read_back() {
        let inks = [
            Ink { layer: u16::MAX, filament: u8::MAX, dim: true, shade: Shade::Planned },
            Ink { layer: 0, filament: 0, dim: false, shade: Shade::Planned },
            Ink { layer: 700, filament: 4, dim: true, shade: Shade::Lit(0.6) },
        ];
        for ink in inks {
            let mut canvas = Canvas::new(SIZE);
            canvas.line([5.0, 10.0], [30.0, 10.0], 1.0, 0.0, ink);
            assert_eq!(canvas.row(10).nth(15), Some(Some(ink)));
        }
    }

    #[test]
    fn lines_outside_leave_the_canvas_empty() {
        let mut canvas = Canvas::new(SIZE);
        for (from, to) in [
            ([-20.0, 5.0], [-3.0, 25.0]),
            ([43.0, 5.0], [60.0, 25.0]),
            ([5.0, -20.0], [35.0, -3.0]),
            ([5.0, 33.0], [35.0, 50.0]),
            ([-20.0, 15.0], [15.0, -20.0]),
        ] {
            canvas.line(from, to, 2.0, 1.0, ink(1));
        }
        assert!(is_empty(&canvas));
    }

    #[test]
    fn scrolling_keeps_what_stays_inside_and_empties_what_comes_in() {
        let mut canvas = Canvas::new(SIZE);
        canvas.line([-5.0, -5.0], [45.0, 35.0], 6.0, 1.0, ink(1));
        canvas.line([20.0, -5.0], [20.0, 35.0], 1.0, 2.0, ink(2));
        let before = rows(&canvas);

        canvas.scroll_to(7);
        let down = rows(&canvas);
        assert_eq!(down[7..], before[..HEIGHT - 7]);
        assert!(down[..7].iter().flatten().all(Option::is_none));

        canvas.scroll_to(7);
        assert_eq!(rows(&canvas), down);

        canvas.scroll_to(2);
        let up = rows(&canvas);
        assert_eq!(up[2..HEIGHT - 5], before[..HEIGHT - 7]);
        assert!(up[HEIGHT - 5..].iter().flatten().all(Option::is_none));

        canvas.scroll_to(2 + HEIGHT as i32);
        assert!(is_empty(&canvas));
    }

    #[test]
    fn lines_follow_the_scrolled_canvas() {
        let mut canvas = Canvas::new(SIZE);
        canvas.line([5.0, 5.5], [30.0, 5.5], 0.6, 1.0, ink(1));
        canvas.scroll_to(12);
        canvas.line([5.0, 4.5], [30.0, 4.5], 0.6, 1.2, ink(2));
        let layers: Vec<_> = rows(&canvas).iter().map(|row| row[15].map(|ink| ink.layer)).collect();
        assert_eq!((layers[16], layers[17]), (Some(2), Some(1)));
        assert_eq!(layers.iter().flatten().count(), 2);
    }

    #[test]
    fn an_edge_needs_open_ground_beside_it() {
        let mut canvas = Canvas::new(PixelSize { width: 40, height: 40 });
        // Rows 30 to 39, and after a hole of four rows 44 to 49; columns up to the right border.
        canvas.line([30.0, 35.0], [200.0, 35.0], 5.0, 1.0, ink(1));
        canvas.line([30.0, 47.0], [200.0, 47.0], 3.0, 1.0, ink(1));
        for scrolled in [0, 7] {
            canvas.scroll_to(scrolled);
            let edges: Vec<usize> =
                (30..40).chain(44..50).filter(|y| canvas.is_edge(60, y + scrolled as usize)).collect();
            assert_eq!(edges, [30, 31, 48, 49], "scrolled by {scrolled}");
        }
        assert!(!canvas.is_edge(79, 42), "the border of the canvas is no edge");
    }

    #[test]
    fn an_empty_picture_takes_lines_and_scrolling() {
        let mut canvas = Canvas::new(PixelSize { width: 0, height: 0 });
        canvas.line([-5.0, -5.0], [5.0, 5.0], 2.0, 1.0, ink(1));
        canvas.scroll_to(3);
        assert_eq!(canvas.size(), PixelSize { width: 0, height: 0 });
    }
}
