//! The pause after an MMU error (`FAKE_MMU_PAUSE`, and whatever else pauses the print): always a tangle of the selected
//! tool, which leaves the gate map as it is, in the words of Happy Hare v4.3.1.

use super::{
    BufferKind, HappyHare, SENSOR_COMPRESSION, SENSOR_PROPORTIONAL, SENSOR_TENSION, SINGLE_UNIT_BUFFER, SensorUnit,
};

/// How Happy Hare's hints end (`mmu_constants.py` L85).
const HINT_RELOAD: &str = "then reload the tool (MMU_RECOVER first if needed) and RESUME";
/// The last line of the dialog without a hint and `MSG=` lines (`DIALOG_RESUME_HINT`, `mmu_dialog.py`).
const RESUME_HINT: &str =
    "After fixing, press RESUME to continue printing (UNLOCK restores the nozzle temperature first)";
/// The extra line and button `FAKE_MMU_PAUSE` puts into the notice (assumed texts, as a print start macro would set
/// them with `MMU_ERROR_DIALOG MSG=` and `BUTTONS=`).
const NOTICE_MESSAGE: &str = "Spare spools are in the drawer under the printer";
const NOTICE_BUTTON: &str = "Purge|MMU_EJECT|secondary";

impl HappyHare {
    /// `_runout` in `mmu_controller.py` (L4949-5040): a buffer names the sensor that saw the tangle, an encoder cannot
    /// tell a clog from a tangle.
    pub(super) fn pause_reason(&self) -> String {
        if self.tool < 0 {
            return "Filament tangle on an unknown or bypass tool\nManual intervention is required".to_owned();
        }
        let tool = format!("T{} (gate {})", self.tool, self.gate);
        match self.tangle_sensor() {
            Some(sensor) => {
                format!("A tangle has been detected on {tool} by {sensor} and requires manual intervention")
            }
            None => format!("A clog/tangle has been detected on {tool} and requires manual intervention"),
        }
    }

    /// The hint beside [`Self::pause_reason`]; Happy Hare has none for an unknown or bypass tool.
    pub(super) fn pause_hint(&self) -> String {
        if self.tool < 0 {
            return String::new();
        }
        let gate = self.gate;
        let check = match self.tangle_sensor() {
            Some(_) => format!("Check the spool for gate {gate} for a tangle or snag"),
            None => format!("Check the nozzle and extruder for a clog and the spool for gate {gate} for a tangle"),
        };
        format!("{check}, {HINT_RELOAD}")
    }

    /// The sensor Happy Hare assigns a tangle to (`unit/mmu_sync_feedback.py` L690-702), with the full name its event
    /// carries: `<buffer>:<sensor>`, also with one unit (`unit/mmu_buffer.py` L63-96, L253-256).
    fn tangle_sensor(&self) -> Option<String> {
        let sensor = match self.buffer {
            BufferKind::Proportional => SENSOR_PROPORTIONAL,
            BufferKind::Compression => SENSOR_COMPRESSION,
            BufferKind::Tension => SENSOR_TENSION,
            BufferKind::None => return None,
        };
        let buffer = if self.has_units() { self.selected_buffer()? } else { SINGLE_UNIT_BUFFER };
        Some(format!("{buffer}:{sensor}"))
    }

    fn selected_buffer(&self) -> Option<&'static str> {
        let gate = usize::try_from(self.gate).ok()?;
        let holds_gate = |unit: &SensorUnit| (unit.first_gate..unit.first_gate + unit.gates).contains(&gate);
        self.sensor_units().into_iter().find(holds_gate)?.buffer
    }

    /// The console lines of the pause dialog, as `MmuErrorDialog.show_error` sends them (`extras/mmu/mmu_dialog.py`):
    /// the reason as a paragraph, the `MSG=` lines, then "Fix: <hint>", led by the unlock; footer buttons of `BUTTONS=`
    /// before RESUME and UNLOCK.
    pub(crate) fn pause_notice(&self, message: bool, extra_button: bool) -> Vec<String> {
        let mut lines = vec![
            "begin Happy Hare Pause Notice".to_owned(),
            format!("text {}", self.pause_reason().replace('\n', ". ")),
        ];
        if message {
            lines.push(format!("text {NOTICE_MESSAGE}"));
        }
        let hint = self.pause_hint();
        if !hint.is_empty() {
            lines.push(format!("text Fix: UNLOCK to restore heating, then {}", with_small_initial(&hint)));
        } else if !message {
            lines.push(format!("text {RESUME_HINT}"));
        }
        if extra_button {
            lines.push(format!("footer_button {NOTICE_BUTTON}"));
        }
        lines.extend([
            "footer_button RESUME|RESUME|warning".to_owned(),
            "footer_button UNLOCK|MMU_UNLOCK|primary".to_owned(),
            "show".to_owned(),
        ]);
        lines.into_iter().map(|line| format!("// action:prompt_{line}")).collect()
    }
}

fn with_small_initial(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_lowercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcode::MmuCommand;
    use crate::machine::SpoolmanMode;
    use serde_json::Value;

    fn paused(buffer: BufferKind, encoder: bool, gate: Option<usize>) -> (HappyHare, Value) {
        let mut hare = HappyHare::new(4, SpoolmanMode::Off).with_feedback(buffer, encoder);
        hare.apply(MmuCommand::Home, "standby").unwrap();
        if let Some(gate) = gate {
            hare.apply(MmuCommand::Select { gate }, "standby").unwrap();
        }
        let status = hare.status("paused")["mmu"].clone();
        (hare, status)
    }

    #[test]
    fn the_pause_names_the_selected_tool_and_gate() {
        let (hare, status) = paused(BufferKind::Proportional, false, Some(2));

        assert_eq!(
            status["reason_for_pause"],
            "A tangle has been detected on T2 (gate 2) by buffer:filament_proportional and requires manual intervention"
        );
        assert!(status["pause_hint"].as_str().unwrap().starts_with("Check the spool for gate 2 for a tangle or snag"));
        assert!(
            hare.pause_notice(false, false)
                .iter()
                .any(|line| { line.contains("text Fix: UNLOCK to restore heating, then check the spool for gate 2") })
        );
    }

    #[test]
    fn an_encoder_cannot_tell_a_clog_from_a_tangle() {
        let (_, status) = paused(BufferKind::None, true, Some(1));

        assert_eq!(
            status["reason_for_pause"],
            "A clog/tangle has been detected on T1 (gate 1) and requires manual intervention"
        );
    }

    #[test]
    fn without_a_tool_the_dialog_ends_with_the_general_hint() {
        let (hare, status) = paused(BufferKind::Proportional, false, None);

        assert_eq!(status["pause_hint"], "");
        assert!(hare.pause_notice(false, false).contains(&format!("// action:prompt_text {RESUME_HINT}")));
    }
}
