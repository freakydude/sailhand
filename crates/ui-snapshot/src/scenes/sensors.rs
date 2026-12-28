//! Switching filament sensors: Klipper's own from the dialog of the Extruder tab, and those of Happy Hare from
//! Changer › Sensors, with the gate dialog and the path showing them off.

use crate::session::Session;
use sailhand::{Actions, ChangerTab, Dialogs, FilamentTab, MmuDialogs, Navigation, Page, Printer};
use slint::{ComponentHandle, Model};

/// Where taps land in the 800x480 layout: the card "Filament sensors" of the Extruder tab, and the first row of the
/// dialog it opens. The dialog sits in the middle of the content area and is as high as its rows: the first row spans
/// y 238-290 with the two sensors of `voron` and 266-318 with the one of `basic`; 278 hits both.
const SENSORS_CARD: (f32, f32) = (300.0, 300.0);
const DIALOG_FIRST_ROW: (f32, f32) = (430.0, 278.0);

/// The sensor Klipper's list shows first, as Klipper's status reports it.
fn first_enabled(session: &Session, object: &str) -> Option<bool> {
    let snapshot = session.presenter.snapshot();
    let sensor = snapshot.status.filament_sensors.iter().find(|sensor| sensor.object == object)?;
    Some(sensor.enabled)
}

fn switch(session: &mut Session, object: &str, enable: bool) -> Result<(), String> {
    session.window.global::<Actions>().invoke_set_filament_sensor(object.into(), enable);
    let what = format!("{object} {}", if enable { "on" } else { "off" });
    let object = object.to_owned();
    session.wait_until(&what, move |snapshot| {
        snapshot.status.filament_sensors.iter().any(|sensor| sensor.object == object && sensor.enabled == enable)
    })
}

/// A tap on the card opens the dialog, a tap on a row switches that sensor off; `Printer.filament-sensors` shows it.
/// Without a sensor of Klipper's own (a printer with Happy Hare) nothing happens, nor on a printer with swappable
/// heads: it has no such card, its sensors are on Changer › Sensors.
pub(super) fn klipper_sensors(session: &mut Session) -> Result<(), String> {
    let Some(first) = session.window.global::<Printer>().get_filament_sensors().row_data(0) else { return Ok(()) };
    if session.window.global::<Printer>().get_heads().row_count() > 0 {
        return Ok(());
    }
    let object = first.object.to_string();
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Extruder);
    session.show_page(Page::Filament, "filament-extruder")?;
    let reference = session.has_reference_layout();
    if reference {
        let (x, y) = SENSORS_CARD;
        session.tap(x, y);
        session.pump(std::time::Duration::from_millis(300));
        if !session.window.global::<Dialogs>().get_filament_sensors_open() {
            return Err("a tap on the card Filament sensors does not open its dialog".into());
        }
        let (x, y) = DIALOG_FIRST_ROW;
        session.tap(x, y);
    } else {
        session.window.global::<Dialogs>().set_filament_sensors_open(true);
        session.window.global::<Actions>().invoke_set_filament_sensor(object.as_str().into(), false);
    }
    session.wait_until("the first sensor switched off", |snapshot| {
        snapshot.status.filament_sensors.iter().any(|sensor| !sensor.enabled)
    })?;
    session.pump(std::time::Duration::from_millis(300));
    let shown = session.window.global::<Printer>().get_filament_sensors();
    if shown.iter().all(|sensor| sensor.enabled) {
        return Err("Printer.filament-sensors does not show the switched-off sensor".into());
    }
    session.capture("filament-sensors")?;
    session.window.global::<Dialogs>().set_filament_sensors_open(false);
    let off = shown.iter().find(|sensor| !sensor.enabled).map(|sensor| sensor.object.to_string());
    if let Some(off) = off.filter(|off| first_enabled(session, off) == Some(false)) {
        switch(session, &off, true)?;
    }
    Ok(())
}

/// Changer › Sensors of Happy Hare, then the entry sensor of gate 0 off: the tab, the gate dialog and the path of that
/// gate show it as off. Switched back at the end.
pub(super) fn mmu_sensors(session: &mut Session) -> Result<(), String> {
    if !session.window.global::<Printer>().get_has_path_sensors() {
        return Ok(());
    }
    const ENTRY: &str = "filament_switch_sensor mmu_entry_0";
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Sensors);
    session.show_page(Page::Changer, "changer-mmu-sensors")?;
    switch(session, ENTRY, false)?;
    session.pump(std::time::Duration::from_millis(300));
    let gates = session.window.global::<Printer>().get_path_sensors_gates();
    if gates.row_data(0).is_none_or(|row| row.first.enabled) {
        return Err("Changer › Sensors does not show the entry sensor of gate 0 off".into());
    }
    session.capture("changer-mmu-sensors-off")?;
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
    session.window.global::<MmuDialogs>().set_gate_row(0);
    session.show_page(Page::Filament, "filament-mmu-gate-sensor-off")?;
    let entry = session.window.global::<Printer>().get_mmu_gates().row_data(0).map(|gate| gate.entry_sensor);
    if entry.as_ref().map(slint::SharedString::as_str) != Some("off") {
        return Err(format!("the gate dialog shows the entry sensor as {entry:?}, not off"));
    }
    session.window.global::<MmuDialogs>().set_gate_row(-1);
    session.window.global::<Actions>().invoke_lane_tapped(0);
    session.show_page(Page::Filament, "filament-mmu-path-sensor-off")?;
    switch(session, ENTRY, true)
}
