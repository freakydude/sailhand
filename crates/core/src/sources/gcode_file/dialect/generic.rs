//! An unknown slicer: only the commands count, no comment says anything.

use super::Mark;

pub(super) fn read_comment(_comment: &str) -> Option<Mark> {
    None
}
