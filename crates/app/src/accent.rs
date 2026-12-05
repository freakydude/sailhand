//! The colours behind the accent the user chose. Presets are hand-picked; an own hue keeps the lightness of the old
//! orange in OKLCH, so every hue stays as readable. Contrast after WCAG 2.2 (1.4.3, 1.4.11).

use sailhand_core::settings::{Accent, AccentPreset};

pub type Rgb = [u8; 3];

/// What `Theme` needs for one accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentColors {
    pub accent: Rgb,
    pub pressed: Rgb,
    /// Text and icons on an accent fill.
    pub on_accent: Rgb,
}

/// A colour of `theme.slint` with its own meaning, which the accent should not look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Error,
    Warning,
    Success,
    Info,
}

/// Values of `theme.slint` (a test compares them).
const DANGER: Rgb = [0xff, 0x6b, 0x6b];
const WARNING: Rgb = [0xfc, 0xc4, 0x19];
const SUCCESS: Rgb = [0x51, 0xcf, 0x66];
const INFO: Rgb = [0x4d, 0xab, 0xf7];
const BACKGROUND: Rgb = [0x12, 0x14, 0x17];
const WHITE: Rgb = [0xff, 0xff, 0xff];

/// OKLCH lightness and chroma of the former orange `#fd7e14`, and the lightness of its pressed shade `#e8590c`.
const HUE_LIGHTNESS: f64 = 0.727;
const HUE_CHROMA: f64 = 0.183;
const HUE_PRESSED_LIGHTNESS: f64 = 0.644;
/// Closer than this in OKLCH hue, the accent counts as near a signal colour.
const CLASH_DEGREES: f64 = 20.0;
/// Points of the slider track: 0°, 30°, …, 360°.
pub const TRACK_POINTS: usize = 13;

/// Accent and pressed shade of each preset, hand-picked from the OKLCH wheel (design 2026-12-05).
fn preset_colors(preset: AccentPreset) -> (Rgb, Rgb) {
    match preset {
        AccentPreset::Red => ([0xff, 0x65, 0x5a], [0xe1, 0x48, 0x41]),
        AccentPreset::Orange => ([0xfd, 0x7e, 0x14], [0xe8, 0x59, 0x0c]),
        AccentPreset::Yellow => ([0xed, 0xd2, 0x00], [0xcf, 0xb7, 0x00]),
        AccentPreset::Green => ([0x5e, 0xcb, 0x43], [0x41, 0xb0, 0x21]),
        AccentPreset::Cyan => ([0x00, 0xc8, 0xd8], [0x00, 0xab, 0xb9]),
        AccentPreset::Blue => ([0x50, 0x97, 0xff], [0x28, 0x7b, 0xee]),
        AccentPreset::Magenta => ([0xe6, 0x5f, 0xde], [0xd1, 0x4b, 0xca]),
    }
}

pub fn colors(accent: Accent) -> AccentColors {
    let (accent, pressed) = match accent {
        Accent::Preset(preset) => preset_colors(preset),
        Accent::Hue(degrees) => {
            let hue = f64::from(degrees);
            (from_hue(HUE_LIGHTNESS, hue), from_hue(HUE_PRESSED_LIGHTNESS, hue))
        }
    };
    AccentColors { accent, pressed, on_accent: readable_on(accent) }
}

pub fn preset_color(preset: AccentPreset) -> Rgb {
    preset_colors(preset).0
}

/// Where the slider stands for this accent, in degrees.
pub fn hue_degrees(accent: Accent) -> f64 {
    match accent {
        Accent::Preset(preset) => oklch_hue(preset_color(preset)),
        Accent::Hue(degrees) => f64::from(degrees),
    }
}

/// The signal colour whose hue lies close to the accent's, if any.
pub fn clash(accent: Accent) -> Option<Signal> {
    let hue = oklch_hue(colors(accent).accent);
    [(Signal::Error, DANGER), (Signal::Warning, WARNING), (Signal::Success, SUCCESS), (Signal::Info, INFO)]
        .into_iter()
        .map(|(signal, color)| (signal, hue_distance(hue, oklch_hue(color))))
        .filter(|(_, distance)| *distance < CLASH_DEGREES)
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(signal, _)| signal)
}

/// The colours the slider runs through, at 0°, 30°, …, 360°.
pub fn hue_track() -> [Rgb; TRACK_POINTS] {
    let step = 360.0 / (TRACK_POINTS - 1) as f64;
    std::array::from_fn(|index| from_hue(HUE_LIGHTNESS, index as f64 * step))
}

/// Dark text unless white reads better.
fn readable_on(fill: Rgb) -> Rgb {
    if contrast(fill, BACKGROUND) >= contrast(fill, WHITE) { BACKGROUND } else { WHITE }
}

/// The colour of this lightness and hue with the chroma of the old orange, reduced as far as sRGB requires.
fn from_hue(lightness: f64, hue: f64) -> Rgb {
    let fits =
        |chroma: f64| oklch_to_linear(lightness, chroma, hue).iter().all(|channel| (0.0..=1.0).contains(channel));
    let chroma = if fits(HUE_CHROMA) {
        HUE_CHROMA
    } else {
        let (mut inside, mut outside) = (0.0, HUE_CHROMA);
        for _ in 0..30 {
            let middle = (inside + outside) / 2.0;
            if fits(middle) { inside = middle } else { outside = middle }
        }
        inside
    };
    oklch_to_linear(lightness, chroma, hue).map(|channel| (to_srgb(channel) * 255.0).round() as u8)
}

/// Björn Ottosson, "A perceptual color space for image processing" (2020): OKLab to linear sRGB.
fn oklch_to_linear(lightness: f64, chroma: f64, hue: f64) -> [f64; 3] {
    let (a, b) = (chroma * hue.to_radians().cos(), chroma * hue.to_radians().sin());
    let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
}

/// The same source, linear sRGB to OKLab, as the hue angle in degrees.
fn oklch_hue(color: Rgb) -> f64 {
    let [r, g, b] = color.map(to_linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
    let b = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

fn hue_distance(left: f64, right: f64) -> f64 {
    let distance = (left - right).abs() % 360.0;
    distance.min(360.0 - distance)
}

fn to_linear(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(channel: f64) -> f64 {
    let value = channel.clamp(0.0, 1.0);
    if value <= 0.003_130_8 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

/// WCAG 2.2 contrast ratio.
fn contrast(left: Rgb, right: Rgb) -> f64 {
    let luminance = |[r, g, b]: Rgb| 0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b);
    let (light, dark) = (luminance(left).max(luminance(right)), luminance(left).min(luminance(right)));
    (light + 0.05) / (dark + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACE_RAISED: Rgb = [0x2a, 0x2f, 0x36];
    /// WCAG 1.4.3 for text: accent text stands on raised surfaces, dark text on accent fills.
    const TEXT_CONTRAST: f64 = 4.5;

    fn theme_color(name: &str) -> Rgb {
        let theme = include_str!("../../ui/ui/theme.slint");
        let line = theme
            .lines()
            .find(|line| line.trim_start().contains(&format!("property <color> {name}:")))
            .unwrap_or_else(|| panic!("{name} not in theme.slint"));
        let hex = line.split('#').nth(1).expect("hex value")[..6].to_owned();
        let channel = |index: usize| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).unwrap();
        [channel(0), channel(1), channel(2)]
    }

    #[test]
    fn signal_and_ground_colours_match_the_theme() {
        assert_eq!(theme_color("danger"), DANGER);
        assert_eq!(theme_color("warning"), WARNING);
        assert_eq!(theme_color("success"), SUCCESS);
        assert_eq!(theme_color("info"), INFO);
        assert_eq!(theme_color("background"), BACKGROUND);
        assert_eq!(theme_color("surface-raised"), SURFACE_RAISED);
    }

    #[test]
    fn the_theme_defaults_are_the_standard_accent() {
        let standard = colors(Accent::default());
        assert_eq!(theme_color("accent"), standard.accent);
        assert_eq!(theme_color("accent-pressed"), standard.pressed);
        assert_eq!(theme_color("on-accent"), standard.on_accent);
    }

    #[test]
    fn every_preset_and_every_hue_is_readable() {
        let accents = AccentPreset::ALL.map(Accent::Preset).into_iter().chain((0..360).map(Accent::Hue));
        for accent in accents {
            let colors = colors(accent);
            assert!(contrast(colors.accent, SURFACE_RAISED) >= TEXT_CONTRAST, "{accent} on raised surfaces");
            assert!(contrast(colors.on_accent, colors.accent) >= TEXT_CONTRAST, "text on {accent}");
            assert!(contrast(colors.on_accent, colors.pressed) >= TEXT_CONTRAST, "text on pressed {accent}");
        }
    }

    #[test]
    fn the_hue_of_the_old_orange_gives_the_old_orange() {
        let [r, g, b] = colors(Accent::Hue(51)).accent;
        let [old_r, old_g, old_b] = preset_color(AccentPreset::Orange);
        let near = |left: u8, right: u8| left.abs_diff(right) <= 4;
        assert!(near(r, old_r) && near(g, old_g) && near(b, old_b), "{:?}", [r, g, b]);
    }

    #[test]
    fn red_yellow_green_and_blue_are_close_to_a_signal_the_others_not() {
        let clash_of = |preset| clash(Accent::Preset(preset));
        assert_eq!(clash_of(AccentPreset::Red), Some(Signal::Error));
        assert_eq!(clash_of(AccentPreset::Yellow), Some(Signal::Warning));
        assert_eq!(clash_of(AccentPreset::Green), Some(Signal::Success));
        assert_eq!(clash_of(AccentPreset::Blue), Some(Signal::Info));
        for preset in [AccentPreset::Orange, AccentPreset::Cyan, AccentPreset::Magenta] {
            assert_eq!(clash_of(preset), None, "{preset:?}");
        }
        assert_eq!(clash(Accent::Hue(300)), None);
        assert_eq!(clash(Accent::Hue(150)), Some(Signal::Success));
    }

    #[test]
    fn the_slider_stands_on_the_hue_of_a_preset() {
        assert!((hue_degrees(Accent::Preset(AccentPreset::Cyan)) - 205.0).abs() < 2.0);
        assert_eq!(hue_degrees(Accent::Hue(42)), 42.0);
    }

    #[test]
    fn the_track_closes_the_wheel() {
        let track = hue_track();
        assert_eq!(track[0], track[TRACK_POINTS - 1]);
    }
}
