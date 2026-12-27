//! Reads a file from its start, layer by layer, and asks for a block only when the last one is used up.

use super::frame::Extent;
use super::{BlockWanted, FileFacts};
use crate::sources::gcode_file::{ColourChange, GcodeReader, Layer, LayerTooLarge, Line, ReadOptions};

const BLOCK_BYTES: u32 = 1 << 20;
/// Read in one go; on a Raspberry Pi a few milliseconds.
const PORTION_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub(super) enum Reading {
    Layer(HeldLayer),
    Load(BlockWanted),
    /// A portion of the block is read, no layer is complete yet.
    Worked,
    /// The block asked for is not there yet.
    Waiting,
    End,
}

/// A layer taken out of the reader. Together with the one being read there are never more than two.
#[derive(Debug)]
pub(super) struct HeldLayer {
    layer: Layer,
    /// Height of its highest line in mm.
    pub top: f32,
    #[cfg(test)]
    _count: count::Alive,
}

impl HeldLayer {
    fn new(layer: Layer) -> Self {
        let top = layer.lines.iter().map(|line| line.z).fold(0.0, f32::max);
        Self {
            layer,
            top,
            #[cfg(test)]
            _count: count::Alive::new(),
        }
    }

    pub fn lines(&self) -> &[Line] {
        &self.layer.lines
    }

    /// Offset in the file after the last line.
    pub fn end(&self) -> u32 {
        self.layer.lines.last().map_or(0, |line| line.end)
    }

    pub fn is_first(&self) -> bool {
        self.layer.number == 1
    }

    /// As [`super::Ink::layer`] names it. Only neighbouring layers have to differ, so it may start over.
    pub fn mark(&self) -> u16 {
        (self.layer.number % (u32::from(u16::MAX) + 1)) as u16
    }
}

pub(super) struct Source {
    file: FileFacts,
    reader: GcodeReader,
    block: Vec<u8>,
    /// So much of the block is given to the reader.
    given: usize,
    /// Offset after the block.
    loaded: u64,
    asked: Option<BlockWanted>,
    /// The server has no more, whatever the metadata says.
    is_cut_off: bool,
    has_ended: bool,
    extent: Extent,
    layers: u32,
}

impl Source {
    pub fn new(file: FileFacts) -> Self {
        let options = ReadOptions {
            dialect: file.dialect,
            filament_diameter: file.filament_diameter,
            layer_height: file.layer_height,
        };
        Self {
            file,
            reader: GcodeReader::new(options),
            block: Vec::new(),
            given: 0,
            loaded: 0,
            asked: None,
            is_cut_off: false,
            has_ended: false,
            extent: Extent::default(),
            layers: 0,
        }
    }

    /// The next layer, or what stands in the way of it.
    pub fn read(&mut self) -> Result<Reading, LayerTooLarge> {
        if let Some(layer) = self.reader.next_layer()? {
            self.extent.add(&layer.lines, self.file.layer_height);
            self.layers += 1;
            return Ok(Reading::Layer(HeldLayer::new(layer)));
        }
        if self.has_ended {
            return Ok(Reading::End);
        }
        if self.given < self.block.len() {
            let end = (self.given + PORTION_BYTES).min(self.block.len());
            self.reader.push(&self.block[self.given..end]);
            self.given = end;
            return Ok(Reading::Worked);
        }
        self.block = Vec::new();
        self.given = 0;
        if self.is_cut_off || self.loaded >= self.file.size {
            self.reader.finish();
            self.has_ended = true;
            return Ok(Reading::Worked);
        }
        if self.asked.is_some() {
            return Ok(Reading::Waiting);
        }
        let rest = self.file.size - self.loaded;
        let wanted = BlockWanted {
            filename: self.file.filename.clone(),
            modified: self.file.modified,
            offset: self.loaded,
            length: u32::try_from(rest).unwrap_or(u32::MAX).min(BLOCK_BYTES),
        };
        self.asked = Some(wanted.clone());
        Ok(Reading::Load(wanted))
    }

    /// The answer to [`Reading::Load`]; other blocks are ignored. Without `data` it is asked for again.
    pub fn take(&mut self, wanted: &BlockWanted, data: Option<Vec<u8>>) {
        if self.asked.as_ref() != Some(wanted) {
            return;
        }
        self.asked = None;
        if let Some(data) = data {
            self.is_cut_off = data.is_empty();
            self.loaded += data.len() as u64;
            self.block = data;
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.asked.is_some()
    }

    /// So many layers are read.
    pub fn layers(&self) -> u32 {
        self.layers
    }

    /// What all layers so far take up; that of the whole file after [`Reading::End`].
    pub fn extent(&self) -> &Extent {
        &self.extent
    }

    pub fn outlines(&self) -> &[Vec<[f32; 2]>] {
        self.reader.outlines()
    }

    pub fn object_name(&self, line: &Line) -> Option<&str> {
        self.reader.object_name(line.object)
    }

    pub fn colour_changes(&self) -> &[ColourChange] {
        self.reader.colour_changes()
    }
}

/// Counts the layers alive in this thread, because memory must not grow with the file.
#[cfg(test)]
pub(super) mod count {
    use std::cell::Cell;

    thread_local! {
        static ALIVE: Cell<usize> = const { Cell::new(0) };
        static MOST: Cell<usize> = const { Cell::new(0) };
    }

    #[derive(Debug)]
    pub struct Alive;

    impl Alive {
        pub fn new() -> Self {
            ALIVE.update(|alive| alive + 1);
            MOST.update(|most| most.max(ALIVE.get()));
            Self
        }
    }

    impl Drop for Alive {
        fn drop(&mut self) {
            ALIVE.update(|alive| alive - 1);
        }
    }

    pub fn most_alive() -> usize {
        MOST.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::gcode_file::Dialect;
    use std::assert_matches;

    fn facts(size: u64) -> FileFacts {
        FileFacts {
            filename: "a.gcode".into(),
            size,
            modified: 1.0,
            dialect: Dialect::Generic,
            height: None,
            layer_height: Some(0.2),
            filament_diameter: 1.75,
        }
    }

    fn offset(reading: Result<Reading, LayerTooLarge>) -> Option<(u64, u32)> {
        match reading {
            Ok(Reading::Load(wanted)) => Some((wanted.offset, wanted.length)),
            _ => None,
        }
    }

    fn wanted(source: &Source) -> BlockWanted {
        source.asked.clone().unwrap()
    }

    #[test]
    fn a_block_is_asked_for_once_and_the_next_when_it_is_used_up() {
        let size = u64::from(BLOCK_BYTES) + 10;
        let mut source = Source::new(facts(size));
        assert_eq!(offset(source.read()), Some((0, BLOCK_BYTES)));
        assert_matches!(source.read(), Ok(Reading::Waiting));

        source.take(&wanted(&source), Some(vec![b'\n'; BLOCK_BYTES as usize]));
        for _ in 0..BLOCK_BYTES as usize / PORTION_BYTES {
            assert_matches!(source.read(), Ok(Reading::Worked));
        }
        assert_eq!(offset(source.read()), Some((u64::from(BLOCK_BYTES), 10)));
    }

    #[test]
    fn a_failed_block_is_asked_for_again_and_a_short_one_continued() {
        let mut source = Source::new(facts(100));
        assert_eq!(offset(source.read()), Some((0, 100)));
        source.take(&wanted(&source), None);
        assert_eq!(offset(source.read()), Some((0, 100)));

        source.take(&wanted(&source), Some(vec![b'\n'; 40]));
        assert_matches!(source.read(), Ok(Reading::Worked));
        assert_eq!(offset(source.read()), Some((40, 60)));
    }

    #[test]
    fn a_block_nobody_asked_for_is_ignored() {
        let mut source = Source::new(facts(100));
        assert_eq!(offset(source.read()), Some((0, 100)));
        let other = BlockWanted { modified: 2.0, ..wanted(&source) };
        source.take(&other, Some(vec![b'\n'; 100]));
        assert_matches!(source.read(), Ok(Reading::Waiting));
    }

    #[test]
    fn a_file_shorter_than_the_metadata_says_ends() {
        let mut source = Source::new(facts(100));
        assert!(offset(source.read()).is_some());
        source.take(&wanted(&source), Some(Vec::new()));
        assert_matches!(source.read(), Ok(Reading::Worked));
        assert_matches!(source.read(), Ok(Reading::End));
    }
}
