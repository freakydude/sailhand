//! How far the current layer is printed. Klipper reads the file ahead of the nozzle by about a second, so the place of
//! the nozzle among the lines read last decides, not the position in the file alone.

use crate::sources::gcode_file::Line;

/// The nozzle is on one of so many lines before the position in the file.
const LINES_READ_AHEAD: usize = 200;
/// In mm. Farther away from all of them the nozzle travels, and the position in the file counts.
const ON_A_LINE: f32 = 1.0;
/// In mm. Between the lines of a sparse infill the nozzle is still on the part; the prime tower and the place where it
/// parks are farther away.
const ON_THE_PART: f32 = 3.0;
/// In mm. Walls of two layers lie above each other, so the nozzle is equally close to both.
const SAME_PLACE: f32 = 0.2;

/// Where the print is, seen from two layers that follow each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// So many lines of the current layer are printed.
    Current(usize),
    /// The current layer is finished.
    Next,
}

/// How many of the `lines` of a layer are printed: up to the one closest to the nozzle. Never less than `already`.
pub fn printed(lines: &[Line], file_position: u64, nozzle: [f32; 2], already: usize) -> usize {
    let read = lines_read(lines, file_position);
    printed_within(lines, read, LINES_READ_AHEAD, nozzle).map_or(read, |(count, _)| count).max(already)
}

/// [`printed`] while Klipper may already read the `next` layer; empty at the end of the file.
pub fn front(current: &[Line], next: &[Line], file_position: u64, nozzle: [f32; 2], already: usize) -> Front {
    let read_of_next = lines_read(next, file_position);
    if read_of_next == 0 {
        return Front::Current(printed(current, file_position, nozzle, already));
    }
    // Behind the end of the next layer nobody knows what else was read; one layer too far is close enough.
    if read_of_next >= next.len().min(LINES_READ_AHEAD) {
        return Front::Next;
    }
    let on_current = printed_within(current, current.len(), LINES_READ_AHEAD - read_of_next, nozzle);
    let on_next = printed_within(next, read_of_next, read_of_next, nozzle);
    match (on_current, on_next) {
        // A layer takes longer than what Klipper reads ahead, so of two equal places the later one is right.
        (Some((_, here)), Some((_, there))) if there <= here + SAME_PLACE => Front::Next,
        (Some((count, _)), _) => Front::Current(count.max(already)),
        (None, _) => Front::Next,
    }
}

/// Whether the nozzle is above what these lines build.
pub fn is_on_part(lines: &[Line], nozzle: [f32; 2]) -> bool {
    lines.iter().any(|line| distance_squared(line, nozzle) <= ON_THE_PART * ON_THE_PART)
}

fn lines_read(lines: &[Line], file_position: u64) -> usize {
    lines.partition_point(|line| u64::from(line.end) <= file_position)
}

/// The number of lines up to the closest one among the last `window` of the first `read`, and its distance in mm;
/// `None` if the nozzle is on none of them. Of equally close lines the first counts: progress can catch up, but not go
/// back.
fn printed_within(lines: &[Line], read: usize, window: usize, nozzle: [f32; 2]) -> Option<(usize, f32)> {
    let first = read.saturating_sub(window);
    let mut closest = None;
    let mut smallest = ON_A_LINE * ON_A_LINE;
    for (index, line) in lines.iter().enumerate().take(read).skip(first) {
        let distance = distance_squared(line, nozzle);
        if distance < smallest {
            smallest = distance;
            closest = Some(index + 1);
        }
    }
    closest.map(|count| (count, smallest.sqrt()))
}

fn distance_squared(line: &Line, point: [f32; 2]) -> f32 {
    let along = [line.to[0] - line.from[0], line.to[1] - line.from[1]];
    let offset = [point[0] - line.from[0], point[1] - line.from[1]];
    let length_squared = along[0] * along[0] + along[1] * along[1];
    let share = if length_squared > 0.0 {
        ((offset[0] * along[0] + offset[1] * along[1]) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gap = [offset[0] - share * along[0], offset[1] - share * along[1]];
    gap[0] * gap[0] + gap[1] * gap[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::gcode_file::{LineKind, NO_OBJECT};

    /// Lines of 1 mm in a row along X, 10 bytes each; the first ends at `first_end`.
    fn row(count: usize, first_end: u32, y: f32) -> Vec<Line> {
        let line = |index: usize| Line {
            from: [index as f32, y],
            to: [index as f32 + 1.0, y],
            z: 0.2,
            width: 0.4,
            end: first_end + 10 * index as u32,
            object: NO_OBJECT,
            tool: 0,
            kind: LineKind::Part,
        };
        (0..count).map(line).collect()
    }

    #[test]
    fn the_line_closest_to_the_nozzle_is_the_last_printed_one() {
        let lines = row(100, 10, 0.0);
        assert_eq!(printed(&lines, 500, [30.5, 0.2], 0), 31);
    }

    #[test]
    fn a_line_after_the_position_in_the_file_does_not_count() {
        let lines = row(100, 10, 0.0);
        // The end of line 50 is 0.4 mm away, line 51 is under the nozzle but not read yet.
        assert_eq!(printed(&lines, 500, [50.4, 0.0], 0), 50);
    }

    #[test]
    fn only_the_last_200_lines_before_the_position_count() {
        let lines = row(1000, 10, 0.0);
        assert_eq!(printed(&lines, 9000, [701.5, 0.0], 0), 702);
        assert_eq!(printed(&lines, 9000, [600.5, 0.0], 0), 900);
    }

    #[test]
    fn away_from_the_lines_the_position_in_the_file_counts() {
        let lines = row(100, 10, 0.0);
        assert_eq!(printed(&lines, 500, [30.5, 1.1], 0), 50);
        assert_eq!(printed(&lines, 0, [30.5, 0.0], 0), 0);
        assert_eq!(printed(&[], 500, [30.5, 0.0], 0), 0);
    }

    #[test]
    fn progress_never_goes_back() {
        let lines = row(100, 10, 0.0);
        assert_eq!(printed(&lines, 500, [30.5, 0.0], 40), 40);
        assert_eq!(printed(&lines, 100, [90.0, 50.0], 40), 40);
    }

    #[test]
    fn the_layer_ends_when_the_nozzle_is_on_the_next_one() {
        let (current, next) = (row(50, 10, 0.0), row(50, 510, 5.0));
        let front = |position, nozzle| front(&current, &next, position, nozzle, 3);

        assert_eq!(front(500, [49.5, 0.0]), Front::Current(50));
        // Klipper reads the next layer, the nozzle is still on this one.
        assert_eq!(front(600, [45.5, 0.0]), Front::Current(46));
        assert_eq!(front(600, [2.5, 5.0]), Front::Next);
        assert_eq!(front(600, [2.5, 40.0]), Front::Next);
        assert_eq!(front(1000, [45.5, 0.0]), Front::Next, "the next layer is read completely");
    }

    #[test]
    fn where_two_layers_lie_above_each_other_the_nozzle_is_on_the_next_one() {
        let (current, next) = (row(50, 10, 0.0), row(50, 510, 0.0));
        assert_eq!(front(&current, &next, 530, [2.5, 0.0], 0), Front::Next);
        assert_eq!(front(&current, &next, 530, [2.5, 0.1], 0), Front::Next);
        assert_eq!(front(&current, &next, 530, [48.5, 0.0], 0), Front::Current(49));
    }

    #[test]
    fn a_layer_is_done_when_200_lines_of_the_next_one_are_read() {
        let (current, next) = (row(300, 10, 0.0), row(300, 3010, 0.0));
        assert_eq!(front(&current, &next, 3000 + 1000, [250.5, 0.0], 0), Front::Current(251));
        assert_eq!(front(&current, &next, 3000 + 2000, [250.5, 0.0], 0), Front::Next);
    }

    #[test]
    fn at_the_end_of_the_file_the_last_layer_stays() {
        let current = row(50, 10, 0.0);
        assert_eq!(front(&current, &[], 5000, [100.0, 100.0], 0), Front::Current(50));
    }

    #[test]
    fn beside_the_lines_the_nozzle_is_not_on_the_part() {
        let lines = row(10, 10, 0.0);
        assert!(is_on_part(&lines, [5.0, 2.5]));
        assert!(!is_on_part(&lines, [5.0, 3.5]));
        assert!(!is_on_part(&[], [5.0, 0.0]));
    }
}
