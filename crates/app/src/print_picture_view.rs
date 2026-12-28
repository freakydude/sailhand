//! The print page's own picture of the print: what the core is asked for and which picture the page shows.

use sailhand_core::domain::print_picture::{Covered, PictureOrder, PicturePlace, PixelSize};
use sailhand_core::sources::klipper::PrintState;

/// While printing, the next status shows a new picture: shown on its own, each would draw the window a second time.
pub fn shows_at_once(state: PrintState) -> bool {
    state != PrintState::Printing
}

/// Where the print page shows the picture, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSpot {
    pub width: f32,
    pub height: f32,
    /// Strips of it that the page covers.
    pub covered_top: f32,
    pub covered_right: f32,
}

pub struct PrintPictureView<I> {
    /// The setting.
    is_wanted: bool,
    /// `None` until the print page was there.
    spot: Option<PageSpot>,
    /// What the core has been told last; it starts without an order.
    ordered: Option<PictureOrder>,
    /// The newest picture with the name of its file.
    newest: Option<(String, I)>,
}

impl<I> Default for PrintPictureView<I> {
    fn default() -> Self {
        Self { is_wanted: false, spot: None, ordered: None, newest: None }
    }
}

impl<I> PrintPictureView<I> {
    pub fn set_wanted(&mut self, wanted: bool) {
        self.is_wanted = wanted;
        if !wanted {
            self.newest = None;
        }
    }

    pub fn set_spot(&mut self, spot: PageSpot) {
        self.spot = Some(spot);
    }

    /// The place to order a picture for, in pixels of the display; `None` without the setting or before the spot is
    /// known.
    pub fn place(&self, scale: f32) -> Option<PicturePlace> {
        let spot = self.spot.filter(|_| self.is_wanted)?;
        let pixels = |length: f32| (length * scale).round() as u32;
        let place = PicturePlace {
            size: PixelSize { width: pixels(spot.width), height: pixels(spot.height) },
            covered: Covered { top: pixels(spot.covered_top), right: pixels(spot.covered_right) },
        };
        (!place.is_empty()).then_some(place)
    }

    /// What to tell the core; `None` if it knows that already.
    pub fn news_for_core(&mut self, order: Option<PictureOrder>) -> Option<Option<PictureOrder>> {
        if order == self.ordered {
            return None;
        }
        self.ordered.clone_from(&order);
        Some(order)
    }

    /// Of the order the core keeps only the place for another printer, and the pictures are those of the last one.
    pub fn forget_printer(&mut self) {
        self.ordered = None;
        self.newest = None;
    }

    /// The newest picture of the core; `None`: it has no own one.
    pub fn store(&mut self, picture: Option<(String, I)>) {
        self.newest = picture.filter(|_| self.is_wanted);
    }

    /// The own picture for a page showing `filename`; without one the slicer's counts.
    pub fn picture_of(&self, filename: &str) -> Option<&I> {
        self.newest.as_ref().filter(|(name, _)| name == filename).map(|(_, picture)| picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOT: PageSpot = PageSpot { width: 596.0, height: 360.0, covered_top: 34.0, covered_right: 162.0 };

    fn wanted() -> PrintPictureView<&'static str> {
        let mut view = PrintPictureView::default();
        view.set_wanted(true);
        view.set_spot(SPOT);
        view
    }

    fn order(prepared: &str) -> Option<PictureOrder> {
        Some(PictureOrder {
            place: wanted().place(1.0)?,
            prepared: Some(prepared.into()),
            tool_colours: Vec::new(),
            bed: None,
            ahead: Vec::new(),
            is_ahead_resting: false,
        })
    }

    #[test]
    fn the_own_picture_of_the_file_on_the_page_counts_before_the_slicers() {
        let mut view = wanted();
        assert_eq!(view.picture_of("cube.gcode"), None);

        view.store(Some(("cube.gcode".into(), "own")));
        assert_eq!(view.picture_of("cube.gcode"), Some(&"own"));
    }

    #[test]
    fn a_picture_of_another_file_is_not_shown() {
        let mut view = wanted();
        view.store(Some(("cube.gcode".into(), "own")));

        assert_eq!(view.picture_of("benchy.gcode"), None);
        assert_eq!(view.picture_of(""), None);
    }

    #[test]
    fn without_an_own_picture_the_slicers_counts_again() {
        let mut view = wanted();
        view.store(Some(("cube.gcode".into(), "own")));
        view.store(None);

        assert_eq!(view.picture_of("cube.gcode"), None);
    }

    #[test]
    fn while_printing_a_picture_waits_for_the_next_status() {
        assert!(!shows_at_once(PrintState::Printing));
        for state in [PrintState::Standby, PrintState::Paused, PrintState::Complete, PrintState::Cancelled] {
            assert!(shows_at_once(state), "{state:?}");
        }
    }

    #[test]
    fn the_same_order_is_sent_once() {
        let mut view = wanted();
        assert_eq!(view.news_for_core(order("cube.gcode")), Some(order("cube.gcode")));
        assert_eq!(view.news_for_core(order("cube.gcode")), None);
        assert_eq!(view.news_for_core(order("benchy.gcode")), Some(order("benchy.gcode")));
    }

    #[test]
    fn another_printer_gets_the_order_again() {
        let mut view = wanted();
        view.news_for_core(order("cube.gcode"));
        view.store(Some(("cube.gcode".into(), "own")));

        view.forget_printer();

        assert_eq!(view.picture_of("cube.gcode"), None);
        assert_eq!(view.news_for_core(order("cube.gcode")), Some(order("cube.gcode")));
    }

    #[test]
    fn switching_off_removes_the_picture_at_once_and_ends_the_order() {
        let mut view = wanted();
        view.news_for_core(order("cube.gcode"));
        view.store(Some(("cube.gcode".into(), "own")));

        view.set_wanted(false);

        assert_eq!(view.picture_of("cube.gcode"), None);
        assert_eq!(view.place(1.0), None);
        assert_eq!(view.news_for_core(None), Some(None));
        // The page goes on telling where it would show one.
        view.set_spot(SPOT);
        assert_eq!(view.place(1.0), None);
        // One on its way does not come back.
        view.store(Some(("cube.gcode".into(), "late")));
        assert_eq!(view.picture_of("cube.gcode"), None);
    }

    #[test]
    fn switched_off_from_the_start_the_core_is_told_nothing() {
        let mut view = PrintPictureView::<&str>::default();
        view.set_wanted(false);

        assert_eq!(view.news_for_core(None), None);
    }

    #[test]
    fn the_place_is_that_of_the_page_in_pixels_of_the_display() {
        let mut view = wanted();
        let place = |width, height, top, right| PicturePlace {
            size: PixelSize { width, height },
            covered: Covered { top, right },
        };
        assert_eq!(view.place(1.0), Some(place(596, 360, 34, 162)));
        assert_eq!(view.place(1.25), Some(place(745, 450, 43, 203)));

        view.set_spot(PageSpot { width: 0.0, ..SPOT });
        assert_eq!(view.place(1.0), None);
        view.set_spot(PageSpot { covered_right: 596.0, ..SPOT });
        assert_eq!(view.place(1.0), None);
    }
}
