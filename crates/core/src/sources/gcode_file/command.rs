//! One line of G-code, split into command and parameters as Klipper does (`klippy/gcode.py`).

/// `GCodeDispatch._process_commands`: words are runs of letters and `_`, or a single `*`; the command is the first word
/// with everything up to the second one. Case does not count, a line number (`N12`) is skipped.
#[derive(Debug, Clone, Copy)]
pub struct Command<'a> {
    name: &'a [u8],
    /// From the second word on.
    words: &'a [u8],
    /// Everything after the name.
    raw: &'a [u8],
    has_line_number: bool,
}

/// The parameters of a traditional command that matter here.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisWords {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
    pub e: Option<f64>,
    pub i: Option<f64>,
    pub j: Option<f64>,
    pub k: Option<f64>,
    pub r: Option<f64>,
}

/// The `NAME=value` parameters of a command with a long name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameters(Vec<(String, String)>);

impl<'a> Command<'a> {
    /// `None` without a command. `line` has no white space at its ends.
    pub fn split(line: &'a [u8]) -> Option<Self> {
        if !line.first().copied().is_some_and(starts_word) {
            return None;
        }
        let has_line_number = matches!(line[0], b'N' | b'n') && word_end(line, 0) == 1;
        let start = if has_line_number { next_word(line, 1) } else { 0 };
        if at_end(line, start) {
            return None;
        }
        let words = next_word(line, word_end(line, start));
        let name = line[start..words].trim_ascii_end();
        Some(Self { name, words: &line[words..], raw: &line[start + name.len()..], has_line_number })
    }

    /// The letter in upper case and the number of a command like `G1`; for a long name its first letter and the rest.
    pub fn letter_and_number(&self) -> (u8, &'a [u8]) {
        (self.name[0].to_ascii_uppercase(), &self.name[1..])
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name.as_bytes())
    }

    /// `None` if a value is not a number: Klipper refuses the command. Of a repeated word the last one counts.
    pub fn axis_words(&self) -> Option<AxisWords> {
        let mut axes = AxisWords::default();
        let mut at = 0;
        while !at_end(self.words, at) {
            let value = word_end(self.words, at);
            let axis = if value == at + 1 { axes.axis_mut(self.words[at]) } else { None };
            at = match axis {
                Some(axis) => {
                    let (number, next) = number_at(self.words, value)?;
                    *axis = Some(number);
                    next
                }
                None => next_word(self.words, value),
            };
        }
        Some(axes)
    }

    /// `GCodeDispatch._get_extended_params`; `None` if Klipper calls the command malformed.
    pub fn parameters(&self) -> Option<Parameters> {
        let raw = if self.has_line_number { without_checksum(self.raw) } else { self.raw };
        shell_words(raw)?
            .iter()
            .map(|word| word.split_once('=').map(|(name, value)| (name.to_uppercase(), value.to_owned())))
            .collect::<Option<Vec<_>>>()
            .map(Parameters)
    }
}

impl AxisWords {
    fn axis_mut(&mut self, letter: u8) -> Option<&mut Option<f64>> {
        match letter.to_ascii_uppercase() {
            b'X' => Some(&mut self.x),
            b'Y' => Some(&mut self.y),
            b'Z' => Some(&mut self.z),
            b'E' => Some(&mut self.e),
            b'I' => Some(&mut self.i),
            b'J' => Some(&mut self.j),
            b'K' => Some(&mut self.k),
            b'R' => Some(&mut self.r),
            _ => None,
        }
    }
}

impl Parameters {
    /// `name` in upper case; of a repeated parameter the last one counts.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().rev().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn starts_word(byte: u8) -> bool {
    is_name_byte(byte) || byte == b'*'
}

/// The end of the word that starts at `start`.
fn word_end(text: &[u8], start: usize) -> usize {
    if text[start] == b'*' {
        return start + 1;
    }
    text[start..].iter().position(|byte| !is_name_byte(*byte)).map_or(text.len(), |length| start + length)
}

/// The start of the next word from `from` on, else the end of the command.
fn next_word(text: &[u8], from: usize) -> usize {
    text[from..].iter().position(|byte| ends_value(*byte)).map_or(text.len(), |distance| from + distance)
}

fn ends_value(byte: u8) -> bool {
    starts_word(byte) || byte == b';'
}

/// A comment ends the command.
fn at_end(text: &[u8], at: usize) -> bool {
    text.get(at).is_none_or(|byte| *byte == b';')
}

/// `GCodeCommand.get_raw_command_parameters`: a checksum counts only in a line with a number.
fn without_checksum(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|byte| *byte == b'*') {
        Some(star) if star + 1 < raw.len() && raw[star + 1..].iter().all(u8::is_ascii_digit) => &raw[..star],
        _ => raw,
    }
}

/// The number that fills the text from `start` to the next word, and where that word starts.
fn number_at(text: &[u8], start: usize) -> Option<(f64, usize)> {
    if let Some((number, end)) = plain_number(text, start)
        && text.get(end).is_none_or(|byte| ends_value(*byte))
    {
        return Some((number, end));
    }
    let next = next_word(text, start);
    let number: f64 = std::str::from_utf8(text[start..next].trim_ascii()).ok()?.parse().ok()?;
    number.is_finite().then_some((number, next))
}

/// Up to this many digits fit into an `f64` without rounding, so that one division gives the exact result.
const EXACT_DIGITS: usize = 15;
const POWERS_OF_TEN: [f64; EXACT_DIGITS + 1] =
    [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];

/// The short way for numbers as slicers write them, which are most of the file; it halves the parsing time. Gives the
/// number and the end of the spaces behind it. What it cannot read is left to the standard library.
fn plain_number(text: &[u8], start: usize) -> Option<(f64, usize)> {
    let is_negative = text.get(start) == Some(&b'-');
    let mut at = start + usize::from(is_negative);
    let (mut value, mut digits, mut decimals, mut has_point) = (0u64, 0, 0, false);
    while let Some(byte) = text.get(at) {
        match byte {
            b'0'..=b'9' if digits < EXACT_DIGITS => {
                value = value * 10 + u64::from(byte - b'0');
                digits += 1;
                decimals += usize::from(has_point);
            }
            b'.' if !has_point => has_point = true,
            _ => break,
        }
        at += 1;
    }
    if digits == 0 {
        return None;
    }
    while text.get(at) == Some(&b' ') {
        at += 1;
    }
    let value = value as f64 / POWERS_OF_TEN[decimals];
    Some((if is_negative { -value } else { value }, at))
}

/// Python's `shlex.shlex(text, posix=True)` with `whitespace_split` and the comment signs `#` and `;`, as Klipper sets
/// it up. `None` if a quote or an escape is left open.
fn shell_words(text: &[u8]) -> Option<Vec<String>> {
    let text = String::from_utf8_lossy(text);
    let mut letters = text.chars();
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    while let Some(letter) = letters.next() {
        match letter {
            '#' | ';' => break,
            ' ' | '\t' | '\r' | '\n' => words.extend(word.take()),
            '\\' => word.get_or_insert_default().push(letters.next()?),
            '\'' | '"' => read_quoted(&mut letters, letter, word.get_or_insert_default())?,
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    Some(words)
}

/// Up to the closing quote. Only double quotes know escapes, and only of themselves and the backslash.
fn read_quoted(letters: &mut std::str::Chars, quote: char, word: &mut String) -> Option<()> {
    loop {
        match letters.next()? {
            letter if letter == quote => return Some(()),
            '\\' if quote == '"' => {
                let escaped = letters.next()?;
                if !matches!(escaped, '"' | '\\') {
                    word.push('\\');
                }
                word.push(escaped);
            }
            letter => word.push(letter),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_of(line: &str) -> Option<String> {
        Command::split(line.as_bytes()).map(|command| String::from_utf8_lossy(command.name).to_uppercase())
    }

    fn axes_of(line: &str) -> Option<AxisWords> {
        Command::split(line.as_bytes()).unwrap().axis_words()
    }

    fn parameter(line: &str, name: &str) -> Option<String> {
        Command::split(line.as_bytes()).unwrap().parameters()?.get(name).map(str::to_owned)
    }

    #[test]
    fn the_command_is_everything_before_the_second_word() {
        for (line, name) in [
            ("G1 X10", Some("G1")),
            ("g1x10y0e1", Some("G1")),
            ("N12 g1x10", Some("G1")),
            ("N12G1X10*55", Some("G1")),
            ("G01 X1", Some("G01")),
            ("G 1 X1", Some("G 1")),
            ("EXCLUDE_OBJECT_END NAME=a", Some("EXCLUDE_OBJECT_END")),
            ("SAVE_GCODE_STATE", Some("SAVE_GCODE_STATE")),
            ("T3;tool", Some("T3")),
            ("3 G1 X1", None),
            ("N12", None),
            (";G1 X1", None),
            ("", None),
        ] {
            assert_eq!(name_of(line).as_deref(), name, "{line}");
        }
    }

    #[test]
    fn axis_words_need_no_space_and_the_last_one_counts() {
        let axes = AxisWords { x: Some(10.5), y: Some(-0.25), e: Some(2.0), ..AxisWords::default() };
        assert_eq!(axes_of("G1 X10.5 Y-.25 E2 F3000 ; X99"), Some(axes));
        assert_eq!(axes_of("G1X1x 10.5Y-.25E 2."), Some(axes));
        assert_eq!(axes_of("G1 XY7"), Some(AxisWords::default()));
    }

    #[test]
    fn a_broken_number_spoils_the_command() {
        for line in ["G1 X", "G1 X-", "G1 X.", "G1 X1.2.3", "G1 X1-2", "G1 X1 2", "G1 X--1"] {
            assert_eq!(axes_of(line), None, "{line}");
        }
    }

    #[test]
    fn numbers_are_exact_however_long_they_are() {
        for text in ["0.1", "-119.999", "150.00700", "123456789012345", "0.30000000000000004", "123456789012345.678901"]
        {
            assert_eq!(number_at(text.as_bytes(), 0), Some((text.parse().unwrap(), text.len())), "{text}");
        }
        assert_eq!(number_at("9".repeat(400).as_bytes(), 0), None);
    }

    #[test]
    fn parameters_follow_shell_quoting() {
        for (line, value) in [
            ("X NAME=plain OTHER=1", Some("plain")),
            ("X name='my part'", Some("my part")),
            ("X NAME=\"it's; #1\"", Some("it's; #1")),
            ("X NAME=my' 'part", Some("my part")),
            (r"X NAME=my\ part", Some("my part")),
            (r#"X NAME="a\"b\c""#, Some(r#"a"b\c"#)),
            ("X NAME=a=b ; T3", Some("a=b")),
            ("X NAME=a#b", Some("a")),
            ("X NAME=a NAME=b", Some("b")),
            ("X NAME=", Some("")),
            ("X OTHER=1", None),
            ("X NAME=a word", None),
            ("X NAME='open", None),
        ] {
            assert_eq!(parameter(line, "NAME").as_deref(), value, "{line}");
        }
    }

    #[test]
    fn a_checksum_is_cut_only_after_a_line_number() {
        assert_eq!(parameter("N3 X NAME=a*71", "NAME").as_deref(), Some("a"));
        assert_eq!(parameter("X NAME=a*71", "NAME").as_deref(), Some("a*71"));
    }
}
