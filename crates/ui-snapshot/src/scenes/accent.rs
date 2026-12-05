//! Settings › Colours with another accent: a preset close to the error colour (hint) and an own hue from the slider;
//! afterwards back to the standard.

use crate::session::Session;
use sailhand::{AccentClash, Navigation, Page, SettingsSection, Theme, UiSettings};
use slint::ComponentHandle;

/// Index of red and of cyan, the standard, among the offered accents.
const RED: i32 = 0;
const CYAN: i32 = 4;
const OWN_HUE_DEGREES: f32 = 285.0;

pub(super) fn accent_choices(session: &mut Session) -> Result<(), String> {
    session.window.global::<Navigation>().set_settings_section(SettingsSection::Colours);
    let standard = session.window.global::<Theme>().get_accent();

    session.window.global::<UiSettings>().invoke_accent_preset_chosen(RED);
    session.show_page(Page::Settings, "settings-accent-red")?;
    let ui = session.window.global::<UiSettings>();
    if ui.get_accent_preset() != RED || ui.get_accent_clash() != AccentClash::Error {
        return Err("red accent: expected the red swatch chosen and the hint about the error colour".into());
    }
    if session.window.global::<Theme>().get_accent() == standard {
        return Err("red accent: the theme kept its colour".into());
    }

    session.window.global::<UiSettings>().invoke_accent_hue_chosen(OWN_HUE_DEGREES);
    session.show_page(Page::Settings, "settings-accent-hue")?;
    let ui = session.window.global::<UiSettings>();
    if ui.get_accent_preset() != -1 || ui.get_accent_clash() != AccentClash::None {
        return Err("own hue: expected no swatch chosen and no hint".into());
    }

    session.window.global::<UiSettings>().invoke_accent_preset_chosen(CYAN);
    if session.window.global::<Theme>().get_accent() != standard {
        return Err("cyan: the theme did not return to the standard accent".into());
    }
    Ok(())
}
