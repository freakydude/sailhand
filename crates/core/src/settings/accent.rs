//! The accent colour the user chose: one of the offered presets or an own hue. Which colours they stand for is the
//! app's business; the settings only keep the choice.

use serde::Serialize;
use std::fmt;
use std::str::FromStr;

/// Hues run from 0 to this, in degrees.
pub const MAX_HUE_DEGREES: u16 = 359;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccentPreset {
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Magenta,
}

impl AccentPreset {
    /// In the order of the colour wheel, as the settings offer them.
    pub const ALL: [Self; 7] =
        [Self::Red, Self::Orange, Self::Yellow, Self::Green, Self::Cyan, Self::Blue, Self::Magenta];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Magenta => "magenta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Accent {
    Preset(AccentPreset),
    /// Hue in degrees, 0 to [`MAX_HUE_DEGREES`].
    Hue(u16),
}

impl Default for Accent {
    fn default() -> Self {
        Self::Preset(AccentPreset::Cyan)
    }
}

impl fmt::Display for Accent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preset(preset) => formatter.write_str(preset.as_str()),
            Self::Hue(degrees) => write!(formatter, "{degrees}"),
        }
    }
}

impl FromStr for Accent {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let wanted = text.trim().to_ascii_lowercase();
        if let Some(preset) = AccentPreset::ALL.into_iter().find(|preset| preset.as_str() == wanted) {
            return Ok(Self::Preset(preset));
        }
        match wanted.parse::<u16>() {
            Ok(degrees) if degrees <= MAX_HUE_DEGREES => Ok(Self::Hue(degrees)),
            _ => Err(format!(
                "`{}` is neither a colour ({}) nor a hue from 0 to {MAX_HUE_DEGREES}",
                text.trim(),
                AccentPreset::ALL.map(AccentPreset::as_str).join(", ")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_hues_read_back_as_written() {
        for accent in AccentPreset::ALL.map(Accent::Preset).into_iter().chain([Accent::Hue(0), Accent::Hue(359)]) {
            assert_eq!(accent.to_string().parse::<Accent>(), Ok(accent));
        }
    }

    #[test]
    fn names_ignore_case_and_spaces() {
        assert_eq!(" Magenta ".parse::<Accent>(), Ok(Accent::Preset(AccentPreset::Magenta)));
        assert_eq!("205".parse::<Accent>(), Ok(Accent::Hue(205)));
    }

    #[test]
    fn hues_outside_the_wheel_and_unknown_names_are_refused() {
        for text in ["360", "-5", "12.5", "purple", ""] {
            let error = text.parse::<Accent>().expect_err(text);
            assert!(error.contains("red, orange, yellow, green, cyan, blue, magenta"), "{error}");
        }
    }

    #[test]
    fn cyan_is_the_standard() {
        assert_eq!(Accent::default(), Accent::Preset(AccentPreset::Cyan));
    }
}
