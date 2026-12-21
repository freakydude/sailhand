//! Colours as the sources give them: filament colours with red, green, blue and an alpha channel (`ff` opaque, `00`
//! clear), and the CSS colours of macro prompt buttons.

/// Red, green, blue, alpha.
pub type Rgba = [u8; 4];

/// Hex `RRGGBB` or `RRGGBBAA`, with or without `#`; without alpha the colour is opaque.
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let hex = text.trim().trim_start_matches('#');
    if !(hex.len() == 6 || hex.len() == 8) || !hex.is_ascii() {
        return None;
    }
    let channel = |index: usize| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok();
    let alpha = if hex.len() == 8 { channel(3)? } else { 0xff };
    Some([channel(0)?, channel(1)?, channel(2)?, alpha])
}

/// Any CSS colour (`#ff5722`, `ff5722`, `f52`, `orange`, `rgb(255 87 34)`, …), opaque: the colour of a macro prompt
/// button as Mainsail (`MacroPromptButton.vue`) and Fluidd (`parsePromptButtonColor` in `src/store/console/actions.ts`)
/// read it with TinyColor; both take the hex without `#` as Klipper cuts a line at `#`, and both drop the alpha.
pub fn parse_css(text: &str) -> Option<[u8; 3]> {
    let [red, green, blue, _] = csscolorparser::parse(text.trim()).ok()?.to_rgba8();
    Some([red, green, blue])
}

/// The colour without its alpha channel.
pub fn rgb([red, green, blue, _]: Rgba) -> [u8; 3] {
    [red, green, blue]
}

/// Fully clear: a transparent filament, whose colour is nothing to compare.
pub fn is_clear(color: Rgba) -> bool {
    color[3] == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_has_an_optional_alpha() {
        assert_eq!(parse_hex("#26A69A"), Some([0x26, 0xA6, 0x9A, 0xff]));
        assert_eq!(parse_hex("26a69a80"), Some([0x26, 0xA6, 0x9A, 0x80]));
        assert_eq!(parse_hex("#FFFFFF00").map(is_clear), Some(true));
        assert_eq!(parse_hex("12"), None);
        assert_eq!(parse_hex("zzzzzz"), None);
        assert_eq!(parse_hex("26a69a8"), None);
    }

    #[test]
    fn css_colours_with_or_without_hash_and_by_name() {
        assert_eq!(parse_css("ff5722"), Some([0xff, 0x57, 0x22]));
        assert_eq!(parse_css(" #E0E0E0 "), Some([0xe0, 0xe0, 0xe0]));
        assert_eq!(parse_css("f52"), Some([0xff, 0x55, 0x22]));
        assert_eq!(parse_css("Orange"), Some([0xff, 0xa5, 0x00]));
        assert_eq!(parse_css("rgb(255, 87, 34)"), Some([0xff, 0x57, 0x22]));
        assert_eq!(parse_css("ff572280"), Some([0xff, 0x57, 0x22]));
        assert_eq!(parse_css("primary"), None);
        assert_eq!(parse_css(""), None);
    }
}
