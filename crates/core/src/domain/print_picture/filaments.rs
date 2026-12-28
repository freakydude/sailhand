//! Which filament each tool prints with, from which place in the file on. A change of filament leaves the colour of what
//! is printed as it was.

use super::{Palette, ToolColour, UNKNOWN_FILAMENT};
use crate::color::Rgba;
use crate::sources::gcode_file::ColourChange;
use serde::{Deserialize, Serialize};

/// [`super::Ink::filament`] can name so many.
const MOST_SPANS: usize = u8::MAX as usize + 1;

/// One tool with one filament, from a place in the file on. Its index is the one in [`super::Ink::filament`], so its
/// colour can still change after its lines are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    tool: u8,
    /// Holds for the lines that end behind this offset.
    from: u32,
    color: Rgba,
    /// Planned by the slicer, not seen on the printer.
    from_file: bool,
    /// In the palette.
    shown: u8,
}

/// A [`Span`] without what only the printer knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct FileSpan {
    tool: u8,
    from: u32,
    /// Of a change the slicer planned; the others have the colour of the spool.
    color: Option<Rgba>,
}

#[derive(Debug, Clone)]
pub(super) struct Filaments {
    /// Per tool, as they were at the start.
    first: Vec<ToolColour>,
    /// Per tool, as the printer has them now, as far as it is known.
    now: Vec<ToolColour>,
    spans: Vec<Span>,
    palette: Palette,
    /// So many colour changes of the file are taken over.
    changes_taken: usize,
}

impl Filaments {
    pub fn new(tool_colours: &[ToolColour]) -> Self {
        let mut filaments = Self {
            first: Vec::new(),
            now: Vec::new(),
            spans: Vec::new(),
            palette: Palette::new(&[]),
            changes_taken: 0,
        };
        filaments.replace(tool_colours);
        filaments
    }

    /// What [`from_file_spans`](Self::from_file_spans) needs to give drawn lines their filaments again. Only for
    /// filaments the printer did not change.
    pub fn file_spans(&self) -> Vec<FileSpan> {
        let spans = self.spans.iter();
        spans
            .map(|span| FileSpan { tool: span.tool, from: span.from, color: span.from_file.then_some(span.color) })
            .collect()
    }

    /// With the indices of these spans; [`replace`](Self::replace) brings the colours of the spools.
    pub fn from_file_spans(spans: &[FileSpan]) -> Self {
        let mut filaments = Self::new(&[]);
        for span in spans {
            let color = span.color.unwrap_or(UNKNOWN_FILAMENT);
            filaments.begin_span(span.tool, span.from, color, span.color.is_some());
        }
        filaments.changes_taken = spans.iter().filter(|span| span.color.is_some()).count();
        filaments
    }

    pub fn first(&self) -> &[ToolColour] {
        &self.first
    }

    /// Other colours from the start on, also for what is drawn already; true if one differs.
    pub fn replace(&mut self, tool_colours: &[ToolColour]) -> bool {
        let colors = |tools: &[ToolColour]| tools.iter().map(|tool| tool.color()).collect::<Vec<_>>();
        let differs = colors(&self.first) != colors(tool_colours);
        self.first = tool_colours.to_vec();
        self.now = tool_colours.to_vec();
        if differs {
            self.recolour_start();
        }
        differs
    }

    /// As [`replace`](Self::replace), but a spool that is only no longer known keeps its colour.
    pub fn replace_known(&mut self, tool_colours: &[ToolColour]) -> bool {
        let of_tool = |tools: &[ToolColour], tool| tools.get(tool).copied().unwrap_or(ToolColour::Unknown);
        let count = self.now.len().max(tool_colours.len());
        let followed: Vec<ToolColour> =
            (0..count).map(|tool| of_tool(&self.now, tool).followed_by(of_tool(tool_colours, tool))).collect();
        self.replace(&followed)
    }

    /// The printer names other colours while it prints at `offset`; true if the picture changes. Only another spool or
    /// gate in place of a known one is a change of filament, for the lines behind `offset`. The first one a tool gets
    /// was in from the start; a tool whose colour is no longer known keeps its last one.
    pub fn change(&mut self, tool_colours: &[ToolColour], offset: u32) -> bool {
        let count = self.now.len().max(tool_colours.len());
        self.now.resize(count, ToolColour::Unknown);
        self.first.resize(count, ToolColour::Unknown);
        let (mut has_changed, mut is_corrected) = (false, false);
        for (tool, named) in (0..=u8::MAX).zip(tool_colours) {
            let index = usize::from(tool);
            let before = self.now[index];
            let now = before.followed_by(*named);
            let Some(color) = now.color().filter(|_| now != before) else { continue };
            self.now[index] = now;
            if matches!(before, ToolColour::Loaded(_)) {
                self.begin_span(tool, offset, color, false);
                has_changed = true;
            } else {
                self.first[index] = now;
                is_corrected |= before.color() != Some(color);
            }
        }
        if is_corrected {
            self.recolour_start();
        }
        has_changed || is_corrected
    }

    /// The changes the slicer planned, in the order of the file; each is taken over once, however often it is read.
    pub fn take_planned(&mut self, changes: &[ColourChange]) {
        for change in changes.iter().skip(self.changes_taken) {
            self.begin_span(change.tool, change.offset, change.color, true);
        }
        self.changes_taken = self.changes_taken.max(changes.len());
    }

    /// The file is another one now. The indices change, so nothing drawn may be left.
    pub fn forget_planned(&mut self) {
        self.spans.retain(|span| !span.from_file);
        self.changes_taken = 0;
    }

    /// Whether the printer changed its filaments at the same places.
    pub fn changed_like(&self, other: &Self) -> bool {
        self.changes_on_printer().eq(other.changes_on_printer())
    }

    /// The index for [`super::Ink::filament`] of a line that `tool` prints and that ends at the offset `end`.
    pub fn index(&mut self, tool: u8, end: u32) -> u8 {
        let matching = self.spans.iter().enumerate().filter(|(_, span)| span.tool == tool && span.from < end);
        let index = match matching.max_by_key(|(_, span)| span.from) {
            Some((index, _)) => index,
            None => {
                self.begin_span(tool, 0, UNKNOWN_FILAMENT, false);
                self.spans.len() - 1
            }
        };
        u8::try_from(index).unwrap_or(u8::MAX)
    }

    /// Per index the colour of the part and the darker one of support, skirt and brim.
    pub fn shown(&self) -> impl Iterator<Item = [[u8; 3]; 2]> + '_ {
        self.spans.iter().map(|span| [self.palette.full(span.shown), self.palette.dim(span.shown)])
    }

    /// Per index as in [`Self::shown`]: whether the filament needs an edge on this ground, see
    /// [`Palette::is_lost_on`].
    pub fn lost_on(&self, ground: [u8; 3]) -> impl Iterator<Item = bool> + '_ {
        self.spans.iter().map(move |span| self.palette.is_lost_on(ground, span.shown))
    }

    /// Gives the spans from the start on the colours of `first`. All indices stay.
    fn recolour_start(&mut self) {
        let colors: Vec<Option<Rgba>> = self.first.iter().map(|tool| tool.color()).collect();
        for span in self.spans.iter_mut().filter(|span| span.from == 0) {
            span.color = colors.get(usize::from(span.tool)).copied().flatten().unwrap_or(UNKNOWN_FILAMENT);
        }
        let known: Vec<Rgba> = colors.iter().copied().flatten().collect();
        self.palette = Palette::new(&known);
        for span in &mut self.spans {
            span.shown = self.palette.add(span.color);
        }
        for (tool, color) in (0..=u8::MAX).zip(colors) {
            let has_span = self.spans.iter().any(|span| span.tool == tool && span.from == 0);
            if let (Some(color), false) = (color, has_span) {
                self.begin_span(tool, 0, color, false);
            }
        }
    }

    fn changes_on_printer(&self) -> impl Iterator<Item = (u8, u32, Rgba)> + '_ {
        let seen = self.spans.iter().filter(|span| span.from > 0 && !span.from_file);
        seen.map(|span| (span.tool, span.from, span.color))
    }

    fn begin_span(&mut self, tool: u8, from: u32, color: Rgba, from_file: bool) {
        if self.spans.len() < MOST_SPANS {
            let shown = self.palette.add(color);
            self.spans.push(Span { tool, from, color, from_file, shown });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ToolColour::{Loaded, Sliced, Unknown, Unused};
    use super::*;

    const RED: Rgba = [0xED, 0x1E, 0x24, 0xFF];
    const BLUE: Rgba = [0x2E, 0xBD, 0xEF, 0xFF];
    const YELLOW: Rgba = [0xFF, 0xEB, 0x31, 0xFF];

    fn full(filaments: &mut Filaments, tool: u8, end: u32) -> [u8; 3] {
        let index = usize::from(filaments.index(tool, end));
        filaments.shown().nth(index).unwrap()[0]
    }

    fn alone(colors: &[Rgba], index: u8) -> [u8; 3] {
        Palette::new(colors).full(index)
    }

    #[test]
    fn only_the_filaments_of_the_print_are_adapted_to_each_other() {
        let grey = [0x5C, 0x65, 0x70, 0xFF];
        let mut filaments = Filaments::new(&[Unused, Loaded(grey), Unknown]);
        assert_eq!(full(&mut filaments, 1, 10), alone(&[grey], 0), "unknown tools must not push it away");
    }

    #[test]
    fn a_tool_without_a_colour_gets_one_when_it_prints() {
        let mut filaments = Filaments::new(&[Loaded(RED)]);
        let before = full(&mut filaments, 0, 10);
        assert_eq!(filaments.shown().count(), 1);
        assert_ne!(full(&mut filaments, 5, 10), before);
        assert_eq!(filaments.shown().count(), 2);
        assert_eq!(filaments.index(5, 99), 1, "the same one for all its lines");
        assert_eq!(full(&mut filaments, 0, 10), before);
    }

    #[test]
    fn a_change_leaves_the_lines_before_it() {
        let mut filaments = Filaments::new(&[Loaded(RED), Loaded(BLUE)]);
        let before = [filaments.index(0, 100), filaments.index(1, 100)];
        let red = full(&mut filaments, 0, 100);
        filaments.change(&[Loaded(YELLOW), Loaded(BLUE)], 100);

        assert_eq!([filaments.index(0, 100), filaments.index(1, 101)], before);
        assert_ne!(filaments.index(0, 101), before[0]);
        assert_eq!(full(&mut filaments, 0, 100), red);
        assert_eq!(full(&mut filaments, 0, 101), alone(&[RED, BLUE, YELLOW], 2));
    }

    #[test]
    fn a_colour_that_gets_unknown_stays() {
        let mut filaments = Filaments::new(&[Loaded(RED)]);
        for lost in [Unknown, Sliced(YELLOW), Unused] {
            assert!(!filaments.change(&[lost], 100), "{lost:?}");
        }
        assert_eq!(filaments.index(0, 200), 0);
        assert!(!filaments.change(&[Loaded(RED)], 200), "it is known again");
        assert!(filaments.change(&[Loaded(BLUE)], 300));
        assert_eq!((filaments.index(0, 300), filaments.index(0, 301)), (0, 1));
    }

    #[test]
    fn the_first_spool_of_a_tool_was_in_from_the_start() {
        let mut filaments = Filaments::new(&[Sliced(RED), Loaded(BLUE), Unknown]);
        let indices = [filaments.index(0, 100), filaments.index(1, 100), filaments.index(2, 100)];
        filaments.take_planned(&[ColourChange { offset: 50, tool: 0, color: BLUE }]);
        assert!(filaments.change(&[Loaded(YELLOW), Loaded(BLUE), Loaded(RED)], 100));

        assert_eq!([filaments.index(0, 10), filaments.index(1, 200), filaments.index(2, 200)], indices);
        assert_eq!(full(&mut filaments, 0, 10), alone(&[YELLOW, BLUE, RED], 0));
        assert_eq!(full(&mut filaments, 0, 200), alone(&[YELLOW, BLUE, RED], 1), "the file still plans blue");
        assert_eq!(full(&mut filaments, 2, 10), alone(&[YELLOW, BLUE, RED], 2));
        assert!(filaments.changed_like(&Filaments::new(&[])));
        assert_eq!(filaments.first(), [Loaded(YELLOW), Loaded(BLUE), Loaded(RED)]);
    }

    #[test]
    fn a_spool_of_the_colour_in_the_file_changes_nothing_but_counts_from_now_on() {
        let mut filaments = Filaments::new(&[Sliced(RED)]);
        assert!(!filaments.change(&[Loaded(RED)], 100));
        assert!(!filaments.change(&[Sliced(YELLOW)], 200));
        assert!(filaments.change(&[Loaded(BLUE)], 300));
        assert_eq!((filaments.index(0, 300), filaments.index(0, 301)), (0, 1));
    }

    #[test]
    fn before_the_print_shows_a_known_spool_gives_way_to_another_but_not_to_an_outage() {
        let mut filaments = Filaments::new(&[Loaded(RED), Loaded(BLUE)]);
        assert!(!filaments.replace_known(&[Sliced(YELLOW)]));
        assert!(filaments.replace_known(&[Loaded(YELLOW), Unused]));
        assert_eq!(filaments.first(), [Loaded(YELLOW), Unused]);
    }

    #[test]
    fn a_planned_change_counts_until_the_printer_has_another_colour() {
        let mut filaments = Filaments::new(&[Loaded(RED)]);
        let planned = [ColourChange { offset: 100, tool: 0, color: BLUE }];
        filaments.take_planned(&planned);
        filaments.take_planned(&planned);
        assert_eq!(filaments.shown().count(), 2, "read twice, it is still one change");
        filaments.change(&[Loaded(YELLOW)], 200);
        assert_eq!([100, 101, 200, 201].map(|end| filaments.index(0, end)), [0, 1, 1, 2]);
    }

    #[test]
    fn replaced_colours_keep_the_indices() {
        let mut filaments = Filaments::new(&[Loaded(RED), Unknown]);
        let indices = [filaments.index(0, 1), filaments.index(1, 1)];
        filaments.replace(&[Loaded(BLUE), Loaded(YELLOW), Loaded(RED)]);

        assert_eq!([filaments.index(0, 1), filaments.index(1, 1)], indices);
        assert_eq!(full(&mut filaments, 1, 1), alone(&[BLUE, YELLOW, RED], 1));
        assert_eq!(full(&mut filaments, 2, 1), alone(&[BLUE, YELLOW, RED], 2));
    }

    #[test]
    fn what_the_file_plans_is_no_change_on_the_printer() {
        let mut filaments = Filaments::new(&[Loaded(RED)]);
        let other = filaments.clone();
        filaments.take_planned(&[ColourChange { offset: 100, tool: 0, color: BLUE }]);
        assert!(filaments.changed_like(&other));
        filaments.change(&[Loaded(YELLOW)], 200);
        assert!(!filaments.changed_like(&other));
    }

    #[test]
    fn more_changes_than_indices_do_no_harm() {
        let mut filaments = Filaments::new(&[Loaded(RED)]);
        for offset in 1..400 {
            let color = if offset % 2 == 0 { BLUE } else { YELLOW };
            filaments.change(&[Loaded(color)], offset);
        }
        assert_eq!(filaments.index(0, 1000), u8::MAX);
        assert_eq!(filaments.index(7, 1000), u8::MAX);
    }
}
