//! What happens to a file while it is printed and the file itself does not say: which filaments are in and which objects
//! are left out, each from a place in the file on.

use super::ToolColour;
use super::filaments::Filaments;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Exclusion {
    /// In upper case, as [`crate::sources::gcode_file::GcodeReader::object_name`] answers.
    object: String,
    /// Lines that end behind this offset are not printed.
    from: u32,
}

#[derive(Debug, Clone)]
pub(super) struct Course {
    pub filaments: Filaments,
    exclusions: Vec<Exclusion>,
    revision: u32,
}

impl Course {
    pub fn new(tool_colours: &[ToolColour]) -> Self {
        Self { filaments: Filaments::new(tool_colours), exclusions: Vec::new(), revision: 0 }
    }

    /// Counts what may change lines that are drawn already.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Other colours from the start on; true if one differs.
    pub fn replace_filaments(&mut self, tool_colours: &[ToolColour]) -> bool {
        let differs = self.filaments.replace(tool_colours);
        self.revision += u32::from(differs);
        differs
    }

    /// As [`Filaments::replace_known`].
    pub fn replace_known_filaments(&mut self, tool_colours: &[ToolColour]) {
        self.revision += u32::from(self.filaments.replace_known(tool_colours));
    }

    /// As [`Filaments::change`].
    pub fn change_filaments(&mut self, tool_colours: &[ToolColour], offset: u32) {
        self.revision += u32::from(self.filaments.change(tool_colours, offset));
    }

    /// The objects Klipper leaves out now; those that are new are left out behind `offset`. One that is no longer
    /// among them prints again (`EXCLUDE_OBJECT RESET=1`).
    pub fn exclude(&mut self, objects: &[String], offset: u32) {
        let before = self.exclusions.len();
        self.exclusions.retain(|known| objects.iter().any(|object| object.to_uppercase() == known.object));
        let mut has_changed = self.exclusions.len() != before;
        for object in objects.iter().map(|object| object.to_uppercase()) {
            if !self.exclusions.iter().any(|known| known.object == object) {
                self.exclusions.push(Exclusion { object, from: offset });
                has_changed = true;
            }
        }
        self.revision += u32::from(has_changed);
    }

    /// Whether a line of `object` that ends at the offset `end` is left out.
    pub fn leaves_out(&self, object: Option<&str>, end: u32) -> bool {
        self.exclusions.iter().any(|exclusion| end > exclusion.from && object == Some(&exclusion.object))
    }

    /// All lines of the file, with the filaments as they were at the start.
    pub fn is_plain(&self) -> bool {
        self.runs_like(&Self::new(&[]))
    }

    /// Lines drawn with these filaments and without exclusions.
    pub fn plain(filaments: Filaments) -> Self {
        Self { filaments, exclusions: Vec::new(), revision: 0 }
    }

    /// Whether the same lines come out in the same filaments; their colours may differ.
    pub fn runs_like(&self, other: &Self) -> bool {
        self.exclusions == other.exclusions && self.filaments.changed_like(&other.filaments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: ToolColour = ToolColour::Loaded([0xED, 0x1E, 0x24, 0xFF]);
    const BLUE: ToolColour = ToolColour::Loaded([0x2E, 0xBD, 0xEF, 0xFF]);

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn an_exclusion_counts_from_its_place_in_the_file_on() {
        let mut course = Course::new(&[]);
        course.exclude(&names(&["PART_A"]), 100);
        course.exclude(&names(&["PART_A", "part_b"]), 200);

        assert_eq!([100, 101].map(|end| course.leaves_out(Some("PART_A"), end)), [false, true]);
        assert_eq!([200, 201].map(|end| course.leaves_out(Some("PART_B"), end)), [false, true]);
        assert!(!course.leaves_out(None, 300));
        assert_eq!(course.revision(), 2);
    }

    #[test]
    fn an_object_taken_back_prints_again() {
        let mut course = Course::new(&[]);
        course.exclude(&names(&["PART_A"]), 100);
        course.exclude(&[], 200);
        assert!(!course.leaves_out(Some("PART_A"), 300));
        assert_eq!(course.revision(), 2);
    }

    #[test]
    fn exclusions_and_changes_make_a_course_differ_but_not_the_first_colours() {
        let plain = Course::new(&[]);
        assert!(Course::new(&[RED]).runs_like(&plain));

        let mut excluded = plain.clone();
        excluded.exclude(&names(&["PART_A"]), 100);
        assert!(!excluded.runs_like(&plain));

        let mut changed = plain.clone();
        changed.change_filaments(&[RED], 100);
        assert!(changed.runs_like(&plain), "it was in from the start");
        changed.change_filaments(&[BLUE], 200);
        assert!(!changed.runs_like(&plain));
    }

    #[test]
    fn the_same_again_is_no_change() {
        let mut course = Course::new(&[RED]);
        course.exclude(&names(&["PART_A"]), 100);
        let revision = course.revision();
        course.exclude(&names(&["PART_A"]), 200);
        course.change_filaments(&[RED], 200);
        course.replace_filaments(&[RED]);
        course.replace_known_filaments(&[ToolColour::Unknown]);
        assert_eq!(course.revision(), revision);
    }
}
