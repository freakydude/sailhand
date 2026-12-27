//! What a long command writes only once it has run for a while; the reply of the script waits just as long.

#[derive(Debug, Clone, Default)]
pub(crate) struct Deferred {
    /// Console lines, sent after the wait and before the reply.
    pub lines: Vec<String>,
    /// Simulated seconds the command runs.
    pub seconds: f64,
}

impl Deferred {
    pub fn add(&mut self, seconds: f64, lines: impl IntoIterator<Item = String>) {
        self.seconds += seconds;
        self.lines.extend(lines);
    }

    pub fn append(&mut self, other: Self) {
        self.add(other.seconds, other.lines);
    }
}
