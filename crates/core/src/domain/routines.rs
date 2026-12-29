//! Routines: what a person starts on this display and Klipper then carries out on its own, the macros and the
//! calibrations. A message that came from one leads back to where it was started (Frank 2026-11-28).

use super::setup::{HelperId, StepId};
use crate::commands::Command;
use crate::sources::klipper::{CalibrationMode, Setup, ZReference};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Routine {
    /// A macro, by its name.
    Macro(String),
    /// A step of a setup helper, for the heater (or other target) it was run for.
    Setup { helper: HelperId, step: StepId, target: Option<String> },
}

impl Routine {
    fn setup(helper: HelperId, step: StepId) -> Option<Self> {
        Some(Self::Setup { helper, step, target: None })
    }
}

/// The routine a command of this display belongs to; `None` for everything else (moves, heaters, the console).
/// `mode` is the interactive mode Klipper waits in: accepting or aborting belongs to the helper that started it. With
/// an Eddy probe setting the Z zero the paper test is part of the Eddy probe helper.
pub fn routine_of(command: &Command, mode: Option<&CalibrationMode>, setup: &Setup) -> Option<Routine> {
    use HelperId::*;
    use StepId::*;
    match command {
        Command::RunMacro { name } => Some(Routine::Macro(name.clone())),
        Command::PidCalibrate { heater, .. } => {
            Some(Routine::Setup { helper: Heaters, step: Tune, target: Some(heater.clone()) })
        }
        Command::Level | Command::QuadGantryLevel | Command::ZTiltAdjust => Routine::setup(Leveling, Level),
        Command::CalculateScrewsTilt => Routine::setup(Leveling, MeasureScrews),
        Command::AdjustBedScrews | Command::ScrewAdjusted => Routine::setup(Leveling, AdjustScrews),
        Command::CalibrateBedMesh | Command::LoadBedMesh { .. } | Command::ClearBedMesh => {
            Routine::setup(BedMesh, MeasureMesh)
        }
        Command::SaveBedMesh { .. } | Command::RemoveBedMesh { .. } => Routine::setup(BedMesh, MeshProfiles),
        Command::ProbeCalibrate if setup.probe_beside_endstop() => Routine::setup(ZHeight, ProbePaperTest),
        Command::CalibrateZ | Command::ProbeCalibrate | Command::ZEndstopCalibrate | Command::TestZ { .. } => {
            z_offset_routine(setup.z_reference() == Some(ZReference::Eddy))
        }
        Command::ApplyZOffset
        | Command::ApplyZOffsetToProbe
        | Command::ApplyZOffsetToEndstop
        | Command::ApplyZOffsetToTap => Routine::setup(ZHeight, ApplyOffset),
        Command::CalibrateEddyDriveCurrent | Command::EddyDriveCurrent { .. } => {
            Routine::setup(EddyProbe, DriveCurrent)
        }
        Command::EddyCalibrate { .. } | Command::MoveToBedCentre { .. } => Routine::setup(EddyProbe, ZHeights),
        Command::EddyTapCalibrate { .. } => Routine::setup(EddyProbe, TapThreshold),
        Command::AcceptCalibration | Command::AbortCalibration => match mode? {
            // `manual_probe` does not tell who started it; beside a Z endstop the Eddy probe's calibration is the one
            // whose accepting can fail ("Failed calibration", `probe_eddy_current.py` l.290-292).
            CalibrationMode::ManualProbe { .. } => z_offset_routine(setup.eddy_probe.is_some()),
            CalibrationMode::BedScrews { .. } => Routine::setup(Leveling, AdjustScrews),
        },
        _ => None,
    }
}

/// Where a paper test belongs: the Eddy probe measures its Z heights itself.
fn z_offset_routine(eddy: bool) -> Option<Routine> {
    if eddy {
        Routine::setup(HelperId::EddyProbe, StepId::ZHeights)
    } else {
        Routine::setup(HelperId::ZHeight, StepId::PaperTest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Setup {
        Setup::default()
    }

    fn eddy_only() -> Setup {
        Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() }
    }

    fn setup(helper: HelperId, step: StepId) -> Option<Routine> {
        Routine::setup(helper, step)
    }

    fn manual_probe() -> CalibrationMode {
        CalibrationMode::ManualProbe { z: 1.0, lower: None, upper: None }
    }

    fn bed_screws() -> CalibrationMode {
        CalibrationMode::BedScrews { screw: "front left".into(), fine: false, accepted: 0, screws: 4 }
    }

    #[test]
    fn macros_calibrations_and_other_commands() {
        assert_eq!(
            routine_of(&Command::RunMacro { name: "HEAT_SOAK".into() }, None, &plain()),
            Some(Routine::Macro("HEAT_SOAK".into()))
        );
        assert_eq!(
            routine_of(&Command::PidCalibrate { heater: "extruder".into(), target: 230.0 }, None, &plain()),
            Some(Routine::Setup { helper: HelperId::Heaters, step: StepId::Tune, target: Some("extruder".into()) })
        );
        assert_eq!(
            routine_of(&Command::SaveConfig, None, &plain()),
            None,
            "Save config belongs to whatever is pending"
        );
        assert_eq!(routine_of(&Command::Home { x: true, y: true, z: true }, None, &plain()), None);
        assert_eq!(routine_of(&Command::CoolDown, None, &plain()), None);
    }

    #[test]
    fn calibration_commands_lead_to_their_helper_and_step() {
        let cases = [
            (Command::Level, setup(HelperId::Leveling, StepId::Level)),
            (Command::QuadGantryLevel, setup(HelperId::Leveling, StepId::Level)),
            (Command::ZTiltAdjust, setup(HelperId::Leveling, StepId::Level)),
            (Command::CalculateScrewsTilt, setup(HelperId::Leveling, StepId::MeasureScrews)),
            (Command::AdjustBedScrews, setup(HelperId::Leveling, StepId::AdjustScrews)),
            (Command::ScrewAdjusted, setup(HelperId::Leveling, StepId::AdjustScrews)),
            (Command::CalibrateBedMesh, setup(HelperId::BedMesh, StepId::MeasureMesh)),
            (Command::LoadBedMesh { profile: "default".into() }, setup(HelperId::BedMesh, StepId::MeasureMesh)),
            (Command::ClearBedMesh, setup(HelperId::BedMesh, StepId::MeasureMesh)),
            (Command::SaveBedMesh { profile: "default".into() }, setup(HelperId::BedMesh, StepId::MeshProfiles)),
            (Command::RemoveBedMesh { profile: "default".into() }, setup(HelperId::BedMesh, StepId::MeshProfiles)),
            (Command::CalibrateZ, setup(HelperId::ZHeight, StepId::PaperTest)),
            (Command::ProbeCalibrate, setup(HelperId::ZHeight, StepId::PaperTest)),
            (Command::ZEndstopCalibrate, setup(HelperId::ZHeight, StepId::PaperTest)),
            (Command::CalibrateEddyDriveCurrent, setup(HelperId::EddyProbe, StepId::DriveCurrent)),
            (Command::ApplyZOffsetToTap, setup(HelperId::ZHeight, StepId::ApplyOffset)),
        ];
        for (command, expected) in cases {
            assert_eq!(routine_of(&command, None, &plain()), expected, "{command:?}");
        }
    }

    #[test]
    fn with_an_eddy_probe_the_paper_test_leads_to_its_helper() {
        let eddy = setup(HelperId::EddyProbe, StepId::ZHeights);
        assert_eq!(routine_of(&Command::CalibrateZ, None, &eddy_only()), eddy);
        assert_eq!(routine_of(&Command::AcceptCalibration, Some(&manual_probe()), &eddy_only()), eddy);
    }

    #[test]
    fn beside_a_z_endstop_the_paper_test_is_z_heights_but_accepting_stays_with_the_eddy_probe() {
        let mut printer = eddy_only();
        printer.calibration.z_endstop = true;
        let paper = setup(HelperId::ZHeight, StepId::PaperTest);
        assert_eq!(routine_of(&Command::ZEndstopCalibrate, None, &printer), paper);
        let eddy = setup(HelperId::EddyProbe, StepId::ZHeights);
        assert_eq!(routine_of(&Command::AcceptCalibration, Some(&manual_probe()), &printer), eddy);
    }

    #[test]
    fn a_probe_beside_a_z_endstop_has_its_own_paper_test() {
        let mut printer = Setup { probe: true, ..Setup::default() };
        printer.calibration.z_endstop = true;
        let own = setup(HelperId::ZHeight, StepId::ProbePaperTest);
        assert_eq!(routine_of(&Command::ProbeCalibrate, None, &printer), own);
        let endstop = setup(HelperId::ZHeight, StepId::PaperTest);
        assert_eq!(routine_of(&Command::ZEndstopCalibrate, None, &printer), endstop);
    }

    #[test]
    fn accepting_and_aborting_belong_to_the_running_mode() {
        let paper = setup(HelperId::ZHeight, StepId::PaperTest);
        let screws = setup(HelperId::Leveling, StepId::AdjustScrews);
        assert_eq!(routine_of(&Command::AcceptCalibration, Some(&manual_probe()), &plain()), paper);
        assert_eq!(routine_of(&Command::AbortCalibration, Some(&manual_probe()), &plain()), paper);
        assert_eq!(routine_of(&Command::AcceptCalibration, Some(&bed_screws()), &plain()), screws);
        assert_eq!(routine_of(&Command::AbortCalibration, None, &plain()), None);
    }
}
