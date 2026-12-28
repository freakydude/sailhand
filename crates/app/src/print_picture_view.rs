//! The print page's own picture of the print: what the core is asked for and which picture the page shows.

use sailhand_core::domain::print_picture::{PictureOrder, PixelSize};
use sailhand_core::sources::klipper::PrintState;

/// While printing, the next status shows a new picture: shown on its own, each would draw the window a second time.
pub fn shows_at_once(state: PrintState) -> bool {
    state != PrintState::Printing
}

pub struct PrintPictureView<I> {
    /// The setting.
    is_wanted: bool,
    /// The picture place in logical pixels; `None` until the print page was there.
    place: Option<(f32, f32)>,
    /// What the core has been told last; it starts without an order.
    ordered: Option<PictureOrder>,
    /// The newest picture with the name of its file.
    newest: Option<(String, I)>,
}

impl<I> Default for PrintPictureView<I> {
    fn default() -> Self {
        Self { is_wanted: false, place: None, ordered: None, newest: None }
    }
}

impl<I> PrintPictureView<I> {
    pub fn set_wanted(&mut self, wanted: bool) {
        self.is_wanted = wanted;
        if !wanted {
            self.newest = None;
        }
    }

    pub fn set_place(&mut self, width: f32, height: f32) {
        self.place = Some((width, height));
    }

    /// The size to order in pixels of the display; `None` without the setting or before the place is known.
    pub fn size(&self, scale: f32) -> Option<PixelSize> {
        let (width, height) = self.place.filter(|_| self.is_wanted)?;
        let pixels = |length: f32| (length * scale).round() as u32;
        let size = PixelSize { width: pixels(width), height: pixels(height) };
        (size.width > 0 && size.height > 0).then_some(size)
    }

    /// What to tell the core; `None` if it knows that already.
    pub fn news_for_core(&mut self, order: Option<PictureOrder>) -> Option<Option<PictureOrder>> {
        if order == self.ordered {
            return None;
        }
        self.ordered.clone_from(&order);
        Some(order)
    }

    /// Of the order the core keeps only the size for another printer, and the pictures are those of the last one.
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

    fn wanted() -> PrintPictureView<&'static str> {
        let mut view = PrintPictureView::default();
        view.set_wanted(true);
        view.set_place(272.0, 277.0);
        view
    }

    fn order(prepared: &str) -> Option<PictureOrder> {
        let size = PixelSize { width: 272, height: 277 };
        Some(PictureOrder {
            size,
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
        assert_eq!(view.size(1.0), None);
        assert_eq!(view.news_for_core(None), Some(None));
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
    fn the_size_is_that_of_the_place_in_pixels_of_the_display() {
        let mut view = wanted();
        assert_eq!(view.size(1.0), Some(PixelSize { width: 272, height: 277 }));
        assert_eq!(view.size(1.25), Some(PixelSize { width: 340, height: 346 }));

        view.set_place(0.0, 277.0);
        assert_eq!(view.size(1.0), None);
    }
}
