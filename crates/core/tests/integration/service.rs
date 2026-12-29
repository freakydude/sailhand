//! End-to-end test of the service against the fake Moonraker in the same process.

use crate::common::{self, WAIT_LIMIT, fast_config, serve_fake};
use fake_moonraker::access::{AccessConfig, HostCheck};
use fake_moonraker::machine::{MachineProfile, SpoolmanMode as FakeSpoolmanMode};
use fake_moonraker::server::Fake;
use futures_util::{SinkExt, StreamExt};
use sailhand_core::commands::{CommandError, SetupEffect};
use sailhand_core::credentials::Credential;
use sailhand_core::domain::active_spool::{ActiveSpoolMismatch, active_spool_mismatch};
use sailhand_core::domain::filament::{self, FilamentHandling};
use sailhand_core::domain::lane_filament::{SpoolDifference, lane_filament};
use sailhand_core::domain::load_path::{BufferSide, LOADED, head_path, load_path};
use sailhand_core::domain::machine_tree::{LaneId, MachineTree};
use sailhand_core::domain::{changer, heads, job_end, light, pause, spools};
use sailhand_core::service::{FlowRecording, ServiceFiles};
use sailhand_core::sources::PrinterStatus;
use sailhand_core::sources::happy_hare::commands::{Gates, ServoCommand};
use sailhand_core::sources::happy_hare::{GateAvailability, LoadedFilament, PathSensor, ServoPosition};
use sailhand_core::sources::klipper::tuning::TuningKey;
use sailhand_core::sources::klipper::{Axis, FanKind, KlippyState, Leveling, PrintState, WhiteChannel};
use sailhand_core::sources::moonraker_server::files::ThumbnailImage;
use sailhand_core::sources::moonraker_server::gcode_store::ConsoleKind;
use sailhand_core::sources::spoolman::SpoolmanState;
use sailhand_core::{
    Access, Command, ConnectionState, CredentialStore, Endpoint, Event, PrinterService, Query, ServiceChannels,
    Snapshot,
};
use serde_json::{Value, json};
use std::assert_matches;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

async fn start_fake() -> Endpoint {
    start_fake_with(MachineProfile::voron()).await
}

async fn start_fake_with(profile: MachineProfile) -> Endpoint {
    common::start_fake(profile, None).await
}

/// A fake that trusts nobody: user `test`, password `secret`, and its API key.
async fn start_guarded_fake() -> Endpoint {
    common::start_fake(MachineProfile::voron(), Some(AccessConfig::new("test", "secret"))).await
}

fn start_service(endpoint: Endpoint, credentials: CredentialStore) -> (PrinterService, ServiceChannels) {
    PrinterService::start(&tokio::runtime::Handle::current(), endpoint, credentials)
}

/// A credential file in a fresh folder, removed when the returned guard is dropped.
fn temporary_credentials() -> (tempfile::TempDir, CredentialStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = CredentialStore::new(dir.path().join("credentials.json"));
    (dir, store)
}

fn login_required(snapshot: &Snapshot) -> bool {
    snapshot.connection == ConnectionState::LoginRequired
}

async fn wait_for(channels: &mut ServiceChannels, condition: impl Fn(&Snapshot) -> bool) -> Snapshot {
    timeout(WAIT_LIMIT, async {
        loop {
            if condition(&channels.snapshots.borrow_and_update()) {
                return channels.snapshots.borrow().clone();
            }
            channels.snapshots.changed().await.expect("service stopped");
        }
    })
    .await
    .expect("condition not reached in time")
}

async fn next_event(channels: &mut ServiceChannels, matches: impl Fn(&Event) -> bool) -> Event {
    timeout(WAIT_LIMIT, async {
        loop {
            let event = channels.events.recv().await.expect("service stopped");
            if matches(&event) {
                return event;
            }
        }
    })
    .await
    .expect("event not received in time")
}

fn ready(snapshot: &Snapshot) -> bool {
    snapshot.connection == ConnectionState::Connected && snapshot.status.klippy_state == KlippyState::Ready
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_detects_capabilities_and_follows_state() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());

    let snapshot = wait_for(&mut channels, ready).await;
    let klipper = &snapshot.sources.klipper;
    assert_eq!(klipper.leveling, Some(Leveling::QuadGantry));
    assert!(klipper.has_macro("LOAD_FILAMENT"));
    assert!(!klipper.has_macro("_PURGE_HELPER"));
    let park = klipper.macro_details.get("PARK").expect("macro details are read when subscribing");
    assert!(park.params.iter().any(|param| param.name == "Z"));
    assert!(snapshot.sources.moonraker.power);
    assert!(snapshot.status.heater("heater_generic chamber").is_some());

    service.send(Command::SetHeaterTarget { heater: "extruder".into(), target: 200.0 });
    service.send(Command::Home { x: true, y: true, z: true });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.heater("extruder").is_some_and(|heater| heater.target == 200.0)
            && snapshot.status.motion.homed.all()
    })
    .await;
    assert_eq!(snapshot.status.motion.position[0], 0.0);

    service.send(Command::Jog { axis: Axis::X, distance: 25.0 });
    wait_for(&mut channels, |snapshot| snapshot.status.motion.position[0] == 25.0).await;

    // With a G-code offset every step moves by its distance, and quick steps build on each other before Klipper
    // reports the position back.
    service.send(Command::RunGcode { script: "SET_GCODE_OFFSET Z=-0.5".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.motion.gcode_position[2] == 0.5).await;
    for _ in 0..3 {
        service.send(Command::Jog { axis: Axis::Z, distance: 5.0 });
    }
    let moved = wait_for(&mut channels, |snapshot| snapshot.status.motion.gcode_position[2] == 15.5).await;
    assert_eq!(moved.status.motion.position[2], 15.0);
    service.send(Command::MoveTo { axis: Axis::Z, position: 2.0 });
    let typed = wait_for(&mut channels, |snapshot| snapshot.status.motion.gcode_position[2] == 2.0).await;
    assert_eq!(typed.status.motion.position[2], 1.5);
}

#[tokio::test(flavor = "multi_thread")]
async fn follows_happy_hare_gates_sensors_and_loading() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());

    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;
    assert_eq!(filament::handling(&snapshot.sources, &snapshot.status), FilamentHandling::Mmu);
    let mmu = snapshot.status.mmu.unwrap();
    assert_eq!((mmu.num_gates, mmu.filament), (4, LoadedFilament::Unloaded));
    assert!(mmu.is_supported());
    assert_eq!(mmu.gates[3].availability, GateAvailability::Empty);
    assert!(mmu.sensors.iter().all(|sensor| sensor.name != "mmu_pre_gate"));

    service.send(Command::MmuHome);
    wait_for(&mut channels, |snapshot| snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.homed)).await;
    // Commands reach the printer in the order they were sent, so no waiting between the two.
    service.send(Command::MmuSelectGate { gate: 1 });
    service.send(Command::MmuLoad);
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.filament == LoadedFilament::Loaded)
    })
    .await;

    let mmu = snapshot.status.mmu.unwrap();
    assert_eq!(mmu.gate, 1);
    let triggered =
        |name: &str| mmu.sensors.iter().find(|sensor| sensor.name == name).and_then(|sensor| sensor.triggered);
    assert_eq!((triggered("mmu_exit"), triggered("toolhead")), (Some(true), Some(true)));

    // While loaded, eject only unloads; a second eject empties the gate.
    service.send(Command::MmuEject { gate: None });
    wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.filament == LoadedFilament::Unloaded)
    })
    .await;
    service.send(Command::MmuEject { gate: None });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gates[1].availability == GateAvailability::Empty)
    })
    .await;
    assert_eq!(snapshot.status.mmu.unwrap().gate, 1);
}

/// The service commands: a preload fills the empty gate, a check of all gates keeps it, the servo goes down and the
/// motors off take the home.
#[tokio::test(flavor = "multi_thread")]
async fn runs_the_service_commands_of_happy_hare() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;
    assert_eq!(snapshot.status.mmu.unwrap().servo, Some(ServoPosition::Up));

    service.send(Command::MmuHome);
    service.send(Command::MmuPreload { gate: 3 });
    service.send(Command::MmuCheckGates { gates: Gates::All });
    service.send(Command::MmuServo { position: ServoCommand::Down });
    service.send(Command::MmuMotorsOff);
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.servo == Some(ServoPosition::Down) && !mmu.homed)
    })
    .await;
    assert!(snapshot.status.mmu.unwrap().gates.iter().all(|gate| gate.availability == GateAvailability::Available));
}

/// The commands of the gate dialog without Spoolman: material and colour go into Happy Hare's gate map and keep the
/// gate's temperature, and a gate is selected and loaded in one go.
#[tokio::test(flavor = "multi_thread")]
async fn sets_the_filament_of_a_gate_and_loads_it() {
    let endpoint = start_fake_with(MachineProfile::ercf(4)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;
    let temperature = snapshot.status.mmu.unwrap().gates[1].temperature;

    service.send(Command::MmuHome);
    service.send(Command::SetGateFilament { gate: 1, material: Some("PETG".into()), color: None });
    service.send(Command::SetGateFilament { gate: 1, material: None, color: Some([0xff, 0x80, 0x00]) });
    service.send(Command::MmuLoadGate { gate: 1 });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gate == 1 && mmu.filament == LoadedFilament::Loaded)
    })
    .await;
    let gate = &snapshot.status.mmu.unwrap().gates[1];
    assert_eq!((gate.material.as_str(), gate.color), ("PETG", Some([0xff, 0x80, 0x00, 0xff])));
    assert_eq!(gate.temperature, temperature);
}

/// A gate of the second unit on the second head: its load path reads the gate, the unit's shared exit and the
/// toolhead the unit names; the first head's toolhead stays free.
#[tokio::test(flavor = "multi_thread")]
async fn follows_the_load_path_of_a_unit_on_its_head() {
    let endpoint = start_fake_with(MachineProfile::toolchanger_mmu()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;

    service.send(Command::MmuHome);
    service.send(Command::LoadLane { lane: LaneId::Gate(5) });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gate == 5 && mmu.filament == LoadedFilament::Loaded)
    })
    .await;

    let path = load_path(&snapshot.status, &LaneId::Gate(5)).unwrap();
    assert_eq!((path.hub, path.toolhead, path.position), (PathSensor::Triggered, PathSensor::Triggered, Some(10)));
    let other = load_path(&snapshot.status, &LaneId::Gate(4)).unwrap();
    assert_eq!((other.entry, other.exit, other.position), (PathSensor::Triggered, PathSensor::Free, Some(0)));
    assert_eq!(load_path(&snapshot.status, &LaneId::Gate(1)).unwrap().hub, PathSensor::Absent);
    assert_eq!(head_path(&snapshot.status, "extruder1").toolhead, PathSensor::Triggered);
    assert_eq!(head_path(&snapshot.status, "extruder").toolhead, PathSensor::Free);
    assert!(filament::printer_sensors(&snapshot.status).all(|sensor| !sensor.object.contains(':')));
}

/// A lane of a Box Turtle loaded through the lane command: hub, toolhead switch and buffer on its way; AFC's switches
/// are not the printer's.
#[tokio::test(flavor = "multi_thread")]
async fn follows_the_load_path_of_an_afc_lane() {
    let endpoint = start_fake_with(MachineProfile::afc()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.afc.is_some()).await;

    service.send(Command::Home { x: true, y: true, z: true });
    service.send(Command::LoadLane { lane: LaneId::Afc("lane3".into()) });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.afc.as_ref().is_some_and(|afc| afc.current_load.as_deref() == Some("lane3"))
    })
    .await;

    let path = load_path(&snapshot.status, &LaneId::Afc("lane3".into())).unwrap();
    assert_eq!(
        (path.entry, path.exit, path.hub),
        (PathSensor::Triggered, PathSensor::Triggered, PathSensor::Triggered)
    );
    // The Box Turtle's buffer stands in for the switch before the extruder (`pin_tool_start: buffer`).
    assert_eq!((path.extruder, path.toolhead), (PathSensor::Absent, PathSensor::Triggered));
    assert_eq!((path.position, path.buffer), (Some(LOADED), Some(BufferSide::Tension)));
    assert!(filament::printer_sensors(&snapshot.status).all(|sensor| !sensor.object.contains("lane")));
}

/// Commands sent one after another must reach the printer in that order; a heater target is absolute, so a
/// swapped pair would leave the printer on the older value.
#[tokio::test(flavor = "multi_thread")]
async fn commands_reach_the_printer_in_the_order_they_were_sent() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    for target in 100..200 {
        service.send(Command::SetHeaterTarget { heater: "extruder".into(), target: f64::from(target) });
    }
    wait_for(&mut channels, |snapshot| snapshot.status.heater("extruder").is_some_and(|heater| heater.target == 199.0))
        .await;
    // A swapped command would arrive later and move the target away from the last one.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let snapshot = channels.snapshots.borrow().clone();
    assert_eq!(snapshot.status.heater("extruder").map(|heater| heater.target), Some(199.0));
}

#[tokio::test(flavor = "multi_thread")]
async fn quick_heater_steps_build_on_each_other() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    // Each step starts from the target the previous one set, even before Klipper reported it back.
    for _ in 0..4 {
        service.send(Command::StepHeater { heater: "extruder".into(), step: 10.0 });
    }

    wait_for(&mut channels, |snapshot| snapshot.status.heater("extruder").is_some_and(|heater| heater.target == 40.0))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn presets_and_cooling_down_act_on_every_heater() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::ApplyPreset { extruder: 210.0, bed: 60.0 });
    let targets = |snapshot: &Snapshot| {
        ["extruder", "heater_bed"].map(|name| snapshot.status.heater(name).map(|heater| heater.target))
    };
    wait_for(&mut channels, |snapshot| targets(snapshot) == [Some(210.0), Some(60.0)]).await;

    service.send(Command::CoolDown);
    wait_for(&mut channels, |snapshot| targets(snapshot) == [Some(0.0), Some(0.0)]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn intents_the_printer_cannot_carry_out_are_reported() {
    let endpoint = start_fake_with(MachineProfile::basic()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::Level);
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;

    assert_matches!(
        refused,
        Event::CommandFailed { command: Command::Level, error }
            if error.to_string().contains("neither quad gantry level nor Z tilt")
    );
}

/// The responses of a macro run up to its end, in the order the events came.
async fn macro_run_responses(channels: &mut ServiceChannels) -> (Vec<String>, Option<String>) {
    let started = next_event(channels, |event| matches!(event, Event::MacroRunStarted { .. })).await;
    let Event::MacroRunStarted { id, .. } = started else { unreachable!() };
    let mut responses = Vec::new();
    loop {
        match next_event(channels, |event| {
            matches!(event, Event::ConsoleLine(line) if line.kind == ConsoleKind::Response)
                || matches!(event, Event::MacroRunEnded { .. })
        })
        .await
        {
            Event::ConsoleLine(line) => responses.push(line.message),
            Event::MacroRunEnded { id: ended, error, .. } if ended == id => return (responses, error),
            _ => {}
        }
    }
}

/// Klipper reports no change of `save_variables` that Happy Hare made in place: the new value comes by query.
#[tokio::test(flavor = "multi_thread")]
async fn a_calibrated_gear_reaches_the_snapshot_without_a_notification() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    service.send(Command::MmuHome);
    service.send(Command::MmuSelectGate { gate: 0 });
    let gear = |snapshot: &Snapshot| {
        let mmu = snapshot.status.happy_hare()?;
        mmu.calibration.first()?.gear_of(usize::try_from(mmu.gate).ok()?)
    };
    let before = gear(&wait_for(&mut channels, |snapshot| gear(snapshot).is_some()).await).unwrap();

    let script = "MMU_CALIBRATE_GEAR LENGTH=100 MEASURED=98".to_owned();
    service.send(Command::SetupScript { script, effect: SetupEffect::Extrudes });

    let set = wait_for(&mut channels, |snapshot| gear(snapshot).is_some_and(|gear| gear != before)).await;
    let expected = before * 0.98;
    assert!((gear(&set).unwrap() - expected).abs() < 0.001, "{:?} instead of {expected}", gear(&set));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_macro_run_ends_after_every_response_it_caused() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    // Responses and the answer take different ways through the connection; the end must still come last.
    for _ in 0..20 {
        service.send(Command::RunMacro { name: "RESPOND MSG=one\nRESPOND MSG=two\nRESPOND MSG=three".into() });
        let (responses, error) = macro_run_responses(&mut channels).await;
        assert_eq!(responses, ["echo: one", "echo: two", "echo: three"]);
        assert_eq!(error, None);
    }

    service.send(Command::RunMacro { name: "RESPOND TYPE=wrong".into() });
    let (responses, error) = macro_run_responses(&mut channels).await;
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert!(error.is_some_and(|error| error.contains("RESPOND TYPE 'wrong' is invalid")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_waits_long_for_its_answer_is_reported_as_running_until_it_has_one() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    // Quick commands never show up as running.
    service.send(Command::SetHeaterTarget { heater: "extruder".into(), target: 100.0 });
    service.send(Command::RunGcode { script: "G4 P1500\nM104 S0".into() });
    let running = next_event(&mut channels, |event| {
        matches!(event, Event::CommandRunning { .. } | Event::CommandFinished { .. })
    })
    .await;
    let Event::CommandRunning { id, script_line, .. } = running else {
        panic!("expected a running command, got {running:?}")
    };
    assert_eq!(script_line.as_deref(), Some("G4 P1500"));

    let finished = next_event(&mut channels, |event| matches!(event, Event::CommandFinished { .. })).await;
    assert_eq!(finished, Event::CommandFinished { id });
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_the_spools_of_the_gates_from_spoolman() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let (_service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, ready).await;
    assert!(snapshot.sources.moonraker.spoolman);

    let Event::Spoolman(state) = next_event(&mut channels, |event| matches!(event, Event::Spoolman(_))).await else {
        unreachable!()
    };

    assert!(state.connected);
    // Gate 3 stays empty; the gates 0 to 2 have the spools 1, 7 (two colours) and 8 (three colours), and Moonraker
    // starts with spool 4 active.
    let mut ids: Vec<u32> = state.spools.keys().copied().collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 4, 7, 8]);
    assert_eq!(state.active_spool_id, Some(4));
    let spool = &state.spools[&7];
    assert_eq!(
        (spool.material.as_str(), spool.remaining_weight, spool.extruder_temp),
        ("PLA", Some(38.0), Some(215.0))
    );
    assert!(spool.is_low());
    assert_eq!((state.spools[&1].colors.len(), spool.colors.len(), state.spools[&8].colors.len()), (1, 2, 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_printer_without_spoolman_has_no_spoolman_component() {
    let endpoint = start_fake_with(MachineProfile::basic()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, ready).await;

    service.query(Query::Spoolman);
    service.query(Query::PowerDevices);

    assert!(!snapshot.sources.moonraker.spoolman);
    // The first event is that of the power devices: nothing was asked of a Spoolman that is not there.
    let first = next_event(&mut channels, |event| matches!(event, Event::Spoolman(_) | Event::PowerDevices(_))).await;
    assert_matches!(first, Event::PowerDevices(_));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moonraker_without_history_is_not_asked_for_it() {
    let endpoint = start_fake_with(MachineProfile::voron().without_history()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, ready).await;

    service.query(Query::PrintHistory);
    service.query(Query::PowerDevices);

    assert!(!snapshot.sources.moonraker.history);
    // No history event comes before (or instead of) that of the power devices, and the service keeps answering.
    let first =
        next_event(&mut channels, |event| matches!(event, Event::PrintHistory(_) | Event::PowerDevices(_))).await;
    assert_matches!(first, Event::PowerDevices(_));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_klipper_without_the_command_list_still_connects_and_works() {
    let endpoint = start_fake_with(MachineProfile::voron().without_gcode_help()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());

    let snapshot = wait_for(&mut channels, ready).await;

    // What only the command list tells stays unknown; what the configuration tells is still read.
    assert_eq!(snapshot.sources.klipper.tool_commands, None);
    assert!(!snapshot.sources.klipper.has_unselect_tool);
    assert!(snapshot.sources.klipper.has_macro("LOAD_FILAMENT"));
    service.send(Command::SetHeaterTarget { heater: "extruder".into(), target: 180.0 });
    wait_for(&mut channels, |snapshot| snapshot.status.heater("extruder").is_some_and(|heater| heater.target == 180.0))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_active_spool_is_set_and_reported_back() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::SetActiveSpool { spool_id: Some(6) });

    let state = loop {
        let Event::Spoolman(state) = next_event(&mut channels, |event| matches!(event, Event::Spoolman(_))).await
        else {
            unreachable!()
        };
        if state.active_spool_id == Some(6) {
            break state;
        }
    };
    assert_eq!(state.spools[&6].material, "PETG");
    let lanes = MachineTree::build(&PrinterStatus::default()).lanes(&state);
    assert_eq!(spools::active_spool(&lanes).map(|spool| spool.id), Some(6));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spool_is_assigned_to_a_gate_and_its_weight_is_corrected() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::AssignGateSpool { gate: 1, spool_id: Some(8) });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gates.get(1).is_some_and(|gate| gate.spool_id == Some(8)))
    })
    .await;
    assert_eq!(snapshot.status.mmu.unwrap().gates[1].spool_id, Some(8));

    service.send(Command::MeasureSpool { spool_id: 8, weight: 480.0 });
    next_event(&mut channels, |event| matches!(event, Event::SpoolmanChanged)).await;
    service.query(Query::Spoolman);
    loop {
        let Event::Spoolman(state) = next_event(&mut channels, |event| matches!(event, Event::Spoolman(_))).await
        else {
            unreachable!()
        };
        if state.spools.get(&8).is_some_and(|spool| spool.remaining_weight == Some(300.0)) {
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picker_list_is_most_recently_used_first() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.query(Query::SpoolList);
    let Event::SpoolList(spools) = next_event(&mut channels, |event| matches!(event, Event::SpoolList(_))).await else {
        unreachable!()
    };

    assert_eq!(spools.len(), 8);
    assert_eq!(spools[0].id, 8);
    assert_eq!(spools.last().map(|spool| spool.id), Some(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_file_comes_back_as_a_new_file_list_without_asking() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    // The list comes once on connecting, for the print page without a job.
    let Event::Files(on_connect) = next_event(&mut channels, |event| matches!(event, Event::Files(_))).await else {
        unreachable!()
    };
    assert!(on_connect.iter().any(|file| file.path == "calibration_cube.gcode"));

    service.send(Command::DeleteFile { path: "calibration_cube.gcode".into() });
    let Event::Files(files) = next_event(&mut channels, |event| matches!(event, Event::Files(_))).await else {
        unreachable!()
    };

    assert!(files.iter().all(|file| file.path != "calibration_cube.gcode"));
    assert!(files.iter().any(|file| file.path == "benchy.gcode"));
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_print_job_and_loads_file_details() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.query(Query::Files);
    let Event::Files(files) = next_event(&mut channels, |event| matches!(event, Event::Files(_))).await else {
        unreachable!()
    };
    assert!(files.iter().any(|file| file.path == "benchy.gcode"));

    service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Printing).await;
    let metadata = next_event(
        &mut channels,
        |event| matches!(event, Event::FileMetadata(meta) if meta.filename == "benchy.gcode"),
    )
    .await;
    let thumbnail = next_event(&mut channels, |event| matches!(event, Event::Thumbnail { .. })).await;
    assert_matches!(metadata, Event::FileMetadata(meta) if meta.estimated_time == Some(7200.0));
    // Of 32x32, 300x300 and 400x300 the square one fills the slot best.
    assert_matches!(thumbnail, Event::Thumbnail { image: ThumbnailImage::Rgba { width: 300, height: 300, .. }, .. });

    service.send(Command::RestartService { service: "klipper".into() });
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(refused, Event::CommandFailed { error, .. } if error.to_string().contains("print is running"));
    service.send(Command::Jog { axis: Axis::X, distance: 10.0 });
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(refused, Event::CommandFailed { error, .. } if error.to_string().contains("moving the machine"));

    service.send(Command::CancelPrint);
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Cancelled).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thumbnail_that_breaks_off_comes_later_and_the_metadata_does_not_wait_for_it() {
    let fake = Fake::new(fast_config());
    let endpoint = Endpoint::parse(&serve_fake(&fake).await.to_string()).unwrap();
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    fake.cut_next_thumbnail(1000);

    let since = Instant::now();
    service.query(Query::FileDetails { filename: "benchy.gcode".into() });

    next_event(&mut channels, |event| matches!(event, Event::FileMetadata(_))).await;
    assert!(since.elapsed() < Duration::from_secs(1), "metadata after {:?}", since.elapsed());
    next_event(&mut channels, |event| matches!(event, Event::Thumbnail { .. })).await;
    assert!(since.elapsed() > Duration::from_secs(1), "without a pause: {:?}", since.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_completed_print_is_cleared_to_standby_but_a_running_one_is_not() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Printing).await;

    service.send(Command::ClearPrint);
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(
        refused,
        Event::CommandFailed { command: Command::ClearPrint, error: CommandError::PrintRunning, .. }
    );

    service.send(Command::RunGcode { script: "FAKE_PRINT_PROGRESS PERCENT=100".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Complete).await;
    service.send(Command::ClearPrint);
    let cleared = wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Standby).await;
    assert_eq!(cleared.status.job.filename, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_layer_pause_pauses_and_the_history_tells_when_the_job_ended() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::StartPrint { filename: "calibration_cube.gcode".into() });
    let paused = pause_at_next_layer(&service, &mut channels).await;
    assert!(pause::interruption(&paused.status).is_some_and(|interruption| !interruption.failed));
    service.send(Command::Home { x: true, y: true, z: true });
    let refused =
        next_event(&mut channels, |event| matches!(event, Event::CommandFailed { command: Command::Home { .. }, .. }))
            .await;
    assert_matches!(
        refused,
        Event::CommandFailed { error, .. } if error.to_string().contains("resume from a wrong position")
    );

    service.send(Command::CancelPrint);
    let cancelled = wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Cancelled).await;
    let ended = timeout(WAIT_LIMIT, async {
        loop {
            if let Event::PrintHistory(history) = channels.events.recv().await.expect("service stopped")
                && let Some(end) = history.newest.and_then(|newest| job_end::ended_at(&cancelled.status.job, &newest))
            {
                return end;
            }
        }
    })
    .await
    .expect("history without the cancelled job");
    assert!(ended > 0.0);
}

/// A layer of the fake takes about 15 ms at its time scale, so on a busy machine the print can reach the next layer
/// before the command does; the service then refuses it (`LayerPassed`) and the test plans the pause again.
async fn pause_at_next_layer(service: &PrinterService, channels: &mut ServiceChannels) -> Snapshot {
    const ATTEMPTS: usize = 5;
    for _ in 0..ATTEMPTS {
        let printing = wait_for(channels, |snapshot| snapshot.status.job.current_layer.is_some()).await;
        let offer = pause::layer_pause_offer(&printing.sources, &printing.status).expect("layer pause offered");
        let layer = offer.current_layer + 1;
        service.send(Command::PauseAtLayer { layer });
        let reached = wait_for(channels, |snapshot| {
            snapshot.status.job.state == PrintState::Paused
                || snapshot.status.job.current_layer.is_some_and(|current| current > layer)
        })
        .await;
        if reached.status.job.state == PrintState::Paused {
            return reached;
        }
    }
    panic!("the print never paused at its next layer");
}

#[tokio::test(flavor = "multi_thread")]
async fn loads_the_last_completed_print_of_each_file() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.query(Query::PrintHistory);
    let Event::PrintHistory(history) = next_event(&mut channels, |event| matches!(event, Event::PrintHistory(_))).await
    else {
        unreachable!()
    };

    // The newer cancelled job of the benchy does not count.
    assert_eq!(history.last_prints["benchy.gcode"].print_duration, 7_650.0);
    assert!(!history.last_prints.contains_key("long_job.gcode"));
    assert_eq!(history.newest.map(|job| job.status).as_deref(), Some("cancelled"));
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_errors_and_recovers_from_emergency_stop() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::RunGcode { script: "G1 X10".into() });
    let failure = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(failure, Event::CommandFailed { error, .. } if error.to_string() == "Must home axis first");

    service.send(Command::EmergencyStop);
    let snapshot = wait_for(&mut channels, |snapshot| snapshot.status.klippy_state == KlippyState::Shutdown).await;
    assert!(snapshot.status.klippy_message.contains("M112"));

    service.send(Command::FirmwareRestart);
    wait_for(&mut channels, ready).await;
}

/// RESTART from "ready" sends no shutdown; the subscription is dropped by the disconnect and must be renewed.
#[tokio::test(flavor = "multi_thread")]
async fn restart_from_ready_subscribes_again() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    let extruder_target = |target: f64| {
        move |snapshot: &Snapshot| {
            ready(snapshot) && snapshot.status.heater("extruder").is_some_and(|heater| heater.target == target)
        }
    };
    service.send(Command::SetHeaterTarget { heater: "extruder".into(), target: 200.0 });
    wait_for(&mut channels, extruder_target(200.0)).await;

    // The fake's restart resets the printer: a target of 0 can only come from the subscription after the restart.
    service.send(Command::FirmwareRestart);
    wait_for(&mut channels, extruder_target(0.0)).await;

    service.send(Command::Home { x: true, y: true, z: true });
    wait_for(&mut channels, |snapshot| snapshot.status.motion.homed.all()).await;
}

/// After a shutdown mid-print `print_stats` still reports the print, but it is lost; the restart must not be refused.
#[tokio::test(flavor = "multi_thread")]
async fn firmware_restart_after_shutdown_during_a_print() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Printing).await;

    service.send(Command::EmergencyStop);
    let snapshot = wait_for(&mut channels, |snapshot| snapshot.status.klippy_state == KlippyState::Shutdown).await;
    assert!(snapshot.status.job.state.is_active());

    service.send(Command::FirmwareRestart);
    wait_for(&mut channels, ready).await;
}

/// The System tabs show the host's updates and power devices; after another printer was chosen they must be that
/// printer's without anyone asking.
#[tokio::test(flavor = "multi_thread")]
async fn updates_and_power_devices_arrive_after_each_connection() {
    let first = start_fake().await;
    let second = start_fake().await;
    let (service, mut channels) = start_service(first, CredentialStore::in_memory());
    host_lists_arrive(&mut channels).await;

    service.connect_to(second.clone());
    wait_for(&mut channels, |snapshot| snapshot.endpoint == second.display() && ready(snapshot)).await;
    host_lists_arrive(&mut channels).await;
}

/// A command still waiting for its answer when another printer is chosen fails with the old connection; that is no
/// news for the printer chosen next, so it is not reported.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_cut_off_by_choosing_another_printer_is_not_reported() {
    let first = start_fake().await;
    let second = start_fake().await;
    let (service, mut channels) = start_service(first, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;
    // The fake answers a dwell only after it (in real time), so the command is still waiting at the switch.
    service.send(Command::RunGcode { script: "G4 P30000".into() });
    next_event(&mut channels, |event| matches!(event, Event::ConsoleLine(_))).await;

    service.connect_to(second.clone());
    wait_for(&mut channels, |snapshot| snapshot.endpoint == second.display() && ready(snapshot)).await;

    let reported = timeout(Duration::from_millis(500), async {
        loop {
            if let Some(Event::CommandFailed { command, error }) = channels.events.recv().await {
                return (command, error);
            }
        }
    })
    .await;
    assert!(reported.is_err(), "reported after the switch: {reported:?}");
}

/// Waits for the updates and the power devices, in whatever order they come.
async fn host_lists_arrive(channels: &mut ServiceChannels) {
    let (mut updates, mut power) = (false, false);
    while !(updates && power) {
        match next_event(channels, |event| matches!(event, Event::Updates(_) | Event::PowerDevices(_))).await {
            Event::Updates(_) => updates = true,
            _ => power = true,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_host_functions() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.query(Query::PowerDevices);
    let Event::PowerDevices(devices) = next_event(&mut channels, |event| matches!(event, Event::PowerDevices(_))).await
    else {
        unreachable!()
    };
    assert_eq!(devices.len(), 2);

    service.query(Query::Updates);
    let Event::Updates(updates) = next_event(&mut channels, |event| matches!(event, Event::Updates(_))).await else {
        unreachable!()
    };
    assert!(updates.iter().any(|update| update.name == "klipper" && update.has_update()));

    service.send(Command::RunGcode { script: "M104 S10".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.heater("extruder").is_some_and(|heater| heater.target == 10.0))
        .await;
    service.query(Query::ConsoleHistory);
    // The session loads the history once on connecting as well (for an open macro prompt); that one may come first.
    next_event(
        &mut channels,
        |event| matches!(event, Event::ConsoleHistory(lines) if lines.iter().any(|line| line.message == "M104 S10")),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn multi_line_responses_arrive_as_one_message_with_line_breaks() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::RunGcode { script: "HELP".into() });
    let Event::ConsoleLine(line) =
        next_event(&mut channels, |event| matches!(event, Event::ConsoleLine(line) if line.message.contains('\n')))
            .await
    else {
        unreachable!()
    };
    assert_eq!(line.kind, ConsoleKind::Response);
    assert!(line.message.lines().count() > 1);

    service.query(Query::ConsoleHistory);
    let Event::ConsoleHistory(lines) =
        next_event(&mut channels, |event| matches!(event, Event::ConsoleHistory(_))).await
    else {
        unreachable!()
    };
    assert!(lines.iter().any(|stored| stored.message == line.message));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_macro_appears_in_the_console_like_a_typed_command() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::RunMacro { name: "G28".into() });
    let Event::ConsoleLine(line) =
        next_event(&mut channels, |event| matches!(event, Event::ConsoleLine(line) if line.message == "G28")).await
    else {
        unreachable!()
    };
    assert_eq!(line.kind, ConsoleKind::Command);
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnects_on_request_although_the_connection_is_alive() {
    let endpoint = start_fake().await;
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.reconnect();
    wait_for(&mut channels, |snapshot| snapshot.connection == ConnectionState::Connecting).await;
    wait_for(&mut channels, ready).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_print_keeps_its_height_across_a_reconnect() {
    let endpoint = start_fake().await;
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.send(Command::StartPrint { filename: "calibration_cube.gcode".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.height.is_some()).await;
    service.send(Command::PausePrint);
    let paused = wait_for(&mut channels, |snapshot| {
        snapshot.status.job.state == PrintState::Paused && snapshot.status.job.height.is_some()
    })
    .await;

    // The live pad keeps above this height; Klipper reports it nowhere, so a reconnect must not lose it.
    service.reconnect();
    wait_for(&mut channels, |snapshot| snapshot.connection == ConnectionState::Connecting).await;
    let again =
        wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.job.state == PrintState::Paused).await;
    assert_eq!(again.status.job.height, paused.status.job.height);
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_disconnected_when_server_is_missing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = Endpoint::parse(&listener.local_addr().unwrap().to_string()).unwrap();
    drop(listener);
    let (_service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());

    wait_for(&mut channels, |snapshot| snapshot.connection == ConnectionState::Disconnected).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fans_lights_sensors_and_tuning_values_follow_the_printer() {
    let endpoint = start_fake().await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, ready).await;

    let klipper = &snapshot.sources.klipper;
    assert!(klipper.fans.iter().any(|fan| fan == "fan_generic nevermore"));
    assert_eq!(light::detect(&snapshot.sources), Some("neopixel chamber"));
    assert_eq!(snapshot.sources.wled_strips, ["wled enclosure"]);
    assert_eq!(klipper.white_channel("neopixel chamber"), WhiteChannel::All);
    assert_eq!(klipper.white_channel("neopixel status"), WhiteChannel::None);
    assert!(snapshot.sources.led_effects.iter().any(|effect| effect == "led_effect rainbow"));
    assert_eq!(klipper.tuning.get(TuningKey::MaxAccel, "extruder"), Some(3000.0));
    assert!(
        snapshot
            .status
            .sensors
            .iter()
            .any(|sensor| sensor.object == "tmc2240 stepper_x" && sensor.temperature.is_none())
    );
    assert_eq!(snapshot.status.fans[0].kind, FanKind::Part);

    service.send(Command::ToggleLight { light: "neopixel chamber".into() });
    service.send(Command::SetFanSpeed { fan: "fan_generic exhaust".into(), speed: 0.5 });
    service.send(Command::SetLedEffect { effect: "rainbow".into(), on: true });
    service.send(Command::StepTuning { key: TuningKey::MaxAccel, direction: 1.0 });
    service.send(Command::SetLight { led: "wled enclosure".into(), level: 0.5 });
    let changed = wait_for(&mut channels, |snapshot| {
        let light_off = snapshot.status.leds.iter().any(|led| led.object == "neopixel chamber" && !led.on);
        let strip_dimmed = snapshot
            .status
            .leds
            .iter()
            .any(|led| led.object == "wled enclosure" && led.on && led.level == Some(128.0 / 255.0));
        let exhaust =
            snapshot.status.fans.iter().any(|fan| fan.object == "fan_generic exhaust" && fan.rpm == Some(1400.0));
        let effect = snapshot.status.led_effects.iter().any(|effect| effect.name == "rainbow" && effect.enabled);
        light_off && strip_dimmed && exhaust && effect && snapshot.status.motion.max_accel == 3500.0
    })
    .await;
    assert_eq!(changed.status.motion.max_accel, 3500.0);

    // The fake samples once per simulated second; ask until the first samples are there.
    timeout(WAIT_LIMIT, async {
        loop {
            service.query(Query::TemperatureHistory);
            let event = next_event(&mut channels, |event| matches!(event, Event::TemperatureHistory(_))).await;
            let Event::TemperatureHistory(history) = event else { unreachable!() };
            if history
                .get("extruder")
                .is_some_and(|series| !series.temperatures.is_empty() && !series.targets.is_empty())
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("temperature history not filled in time");
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_in_keeps_the_login_and_logs_out() {
    let endpoint = start_guarded_fake().await;
    let (_dir, credentials) = temporary_credentials();
    let (service, mut channels) = start_service(endpoint.clone(), credentials.clone());

    wait_for(&mut channels, login_required).await;
    service.log_in("test", "wrong");
    let failed = next_event(&mut channels, |event| matches!(event, Event::LoginFailed(_))).await;
    assert_eq!(failed, Event::LoginFailed("Invalid Password".to_owned()));
    service.log_in("test", "secret");
    let snapshot = wait_for(&mut channels, ready).await;
    assert_eq!(snapshot.access, Access::User("test".to_owned()));
    assert_matches!(
        credentials.credential(&endpoint),
        Some(Credential::Login { username, .. }) if username == "test"
    );

    // A new start gets in with the stored refresh token, without the password.
    drop(service);
    let (service, mut channels) = start_service(endpoint.clone(), credentials.clone());
    let snapshot = wait_for(&mut channels, ready).await;
    assert_eq!(snapshot.access, Access::User("test".to_owned()));

    service.log_out();
    wait_for(&mut channels, login_required).await;
    assert_eq!(credentials.credential(&endpoint), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_without_metadata_is_reported_as_such() {
    let (service, mut channels) = start_service(start_fake().await, CredentialStore::in_memory());
    wait_for(&mut channels, ready).await;

    service.query(Query::FileDetails { filename: "unread.gcode".into() });

    let event = next_event(&mut channels, |event| matches!(event, Event::FileWithoutMetadata { .. })).await;
    assert_eq!(event, Event::FileWithoutMetadata { filename: "unread.gcode".into() });
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_opens_the_connection_and_the_thumbnails() {
    let endpoint = start_guarded_fake().await;
    let (_dir, credentials) = temporary_credentials();
    credentials.store(&endpoint, Some(Credential::ApiKey { api_key: AccessConfig::API_KEY.to_owned() })).unwrap();
    let (service, mut channels) = start_service(endpoint, credentials);

    let snapshot = wait_for(&mut channels, ready).await;
    assert_eq!(snapshot.access, Access::ApiKey);
    service.query(Query::FileDetails { filename: "benchy.gcode".into() });
    let thumbnail = next_event(&mut channels, |event| matches!(event, Event::Thumbnail { .. })).await;
    assert_matches!(thumbnail, Event::Thumbnail { image: ThumbnailImage::Rgba { .. }, .. });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_logged_in_display_fetches_thumbnails_with_a_one_time_token() {
    let endpoint = start_guarded_fake().await;
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());

    wait_for(&mut channels, login_required).await;
    service.log_in("test", "secret");
    wait_for(&mut channels, ready).await;
    service.query(Query::FileDetails { filename: "benchy.gcode".into() });

    next_event(&mut channels, |event| matches!(event, Event::Thumbnail { .. })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_key_asks_for_a_login_but_does_not_lock_out_a_trusted_display() {
    let wrong = Some(Credential::ApiKey { api_key: "guess".to_owned() });
    let guarded = start_guarded_fake().await;
    let (_guarded_dir, credentials) = temporary_credentials();
    credentials.store(&guarded, wrong.clone()).unwrap();
    let (_service, mut channels) = start_service(guarded, credentials);
    wait_for(&mut channels, login_required).await;

    // Moonraker refuses a wrong key even from a trusted client; the display then goes on without it.
    let trusting =
        common::start_fake(MachineProfile::voron(), Some(AccessConfig::new("test", "secret").trusting())).await;
    let (_trusting_dir, credentials) = temporary_credentials();
    credentials.store(&trusting, wrong).unwrap();
    let (_service, mut channels) = start_service(trusting, credentials);
    let snapshot = wait_for(&mut channels, ready).await;
    assert_eq!(snapshot.access, Access::Open);
}

/// The address of the fake with `localhost` in capitals instead of `127.0.0.1`.
fn under_capital_localhost(endpoint: &Endpoint) -> Endpoint {
    Endpoint::parse(&endpoint.display().replace("127.0.0.1", "LOCALHOST")).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_token_counts_for_an_address_in_capitals() {
    let endpoint = under_capital_localhost(&start_guarded_fake().await);
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());

    wait_for(&mut channels, login_required).await;
    service.log_in("test", "secret");
    wait_for(&mut channels, ready).await;
    service.query(Query::FileDetails { filename: "benchy.gcode".into() });

    next_event(&mut channels, |event| matches!(event, Event::Thumbnail { .. })).await;
}

async fn refuse_every_request(stream: TcpStream) {
    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
    while let Some(Ok(message)) = socket.next().await {
        let Ok(text) = message.to_text() else { continue };
        let Ok(request) = serde_json::from_str::<Value>(text) else { continue };
        let refusal = json!({
            "jsonrpc": "2.0", "id": request["id"], "error": { "code": -32602, "message": "Unauthorized" },
        });
        if socket.send(Message::text(refusal.to_string())).await.is_err() {
            return;
        }
    }
}

/// An address in front of the fake: the first connection refuses every request, like one that Moonraker 0.11.0 took the
/// trust from (`sources/compat/moonraker.rs`); the later ones reach the fake.
async fn refuse_the_first_connection(fake: &Endpoint) -> Endpoint {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let fake = fake.socket_address();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        tokio::spawn(refuse_every_request(stream));
        loop {
            let (mut display, _) = listener.accept().await.unwrap();
            let mut moonraker = TcpStream::connect(&fake).await.unwrap();
            tokio::spawn(async move { tokio::io::copy_bidirectional(&mut display, &mut moonraker).await });
        }
    });
    Endpoint::parse(&address.to_string()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_key_does_not_lock_out_a_trusted_display_whose_connection_lost_the_trust() {
    let access = AccessConfig::new("test", "secret").trusting();
    let fake = common::start_fake(MachineProfile::voron(), Some(access)).await;
    let endpoint = refuse_the_first_connection(&fake).await;
    let wrong = Credential::ApiKey { api_key: "guess".to_owned() };
    let (_dir, credentials) = temporary_credentials();
    credentials.store(&endpoint, Some(wrong.clone())).unwrap();

    let (_service, mut channels) = start_service(endpoint.clone(), credentials.clone());
    let snapshot = wait_for(&mut channels, ready).await;

    assert_eq!(snapshot.access, Access::Open);
    assert_eq!(credentials.credential(&endpoint), Some(wrong));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_login_says_why_moonraker_does_not_trust_the_display() {
    let hosts = HostCheck::Trusted(vec!["127.0.0.1".to_owned()]);
    let access = AccessConfig::new("test", "secret").trusting().checking_hosts(hosts);
    let trusted = common::start_fake(MachineProfile::voron(), Some(access)).await;

    let (_service, mut channels) = start_service(under_capital_localhost(&trusted), CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| snapshot.login_reason.is_some()).await;
    assert_eq!(snapshot.connection, ConnectionState::LoginRequired);
    assert_eq!(snapshot.login_reason.as_deref(), Some("Unauthorized Host domain"));

    let (_service, mut channels) = start_service(trusted, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, ready).await;
    assert_eq!(snapshot.login_reason, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_moonraker_does_not_allow_is_not_unreachable() {
    let hosts = HostCheck::Strict(vec!["127.0.0.1".to_owned()]);
    let access = AccessConfig::new("test", "secret").trusting().checking_hosts(hosts);
    let allowed = common::start_fake(MachineProfile::voron(), Some(access)).await;

    let (service, mut channels) = start_service(under_capital_localhost(&allowed), CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| snapshot.connection == ConnectionState::AddressRefused).await;

    service.connect_to(allowed);
    wait_for(&mut channels, ready).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_fail_while_moonraker_wants_a_login() {
    let endpoint = start_guarded_fake().await;
    let (service, mut channels) = start_service(endpoint, CredentialStore::in_memory());

    wait_for(&mut channels, login_required).await;
    service.send(Command::Home { x: true, y: true, z: true });

    next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
}

/// Head, gate or AFC lane, unit, extruder and whether it is in use, for each lane of the tree.
type LaneSummary = (Option<String>, Option<usize>, Option<String>, Option<String>, String, bool);

/// AFC gives its lanes their `T<n>` only in `PREP`, 2 s after the start (`config/AFC.cfg` L122-128, main dd4adc8);
/// true without AFC.
fn afc_prepared(snapshot: &Snapshot) -> bool {
    snapshot.status.afc.as_ref().is_none_or(|afc| afc.lanes.iter().all(|lane| !lane.tools.is_empty()))
}

async fn tree_of(profile: MachineProfile, lanes: usize) -> (Vec<LaneSummary>, Snapshot) {
    let endpoint = start_fake_with(profile).await;
    let (_service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let has_lanes = |snapshot: &Snapshot| {
        ready(snapshot)
            && snapshot
                .tree
                .lanes(&Default::default())
                .iter()
                .filter(|lane| lane.gate.is_some() || lane.name.is_some())
                .count()
                == lanes
            && afc_prepared(snapshot)
    };
    let snapshot = wait_for(&mut channels, has_lanes).await;
    let summary = snapshot
        .tree
        .lanes(&Default::default())
        .into_iter()
        .map(|lane| (lane.head, lane.gate, lane.name, lane.unit_name, lane.extruder, lane.active))
        .collect();
    (summary, snapshot)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gates_of_two_happy_hare_units_are_named_with_their_unit() {
    let (lanes, _) = tree_of(MachineProfile::happy_hare_units(), 8).await;

    assert!(lanes.iter().all(|lane| lane.0.is_none() && lane.4 == "extruder"));
    let units: Vec<_> = lanes.iter().map(|lane| lane.3.as_deref()).collect();
    assert_eq!(units, [[Some("ERCF"); 4], [Some("Tradrack"); 4]].concat());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_happy_hare_unit_feeds_the_head_of_its_extruder() {
    let (lanes, snapshot) = tree_of(MachineProfile::toolchanger_mmu(), 8).await;

    assert_eq!(snapshot.tree.carriages[0].heads.len(), 2);
    let heads: Vec<_> = lanes.iter().map(|lane| (lane.0.as_deref(), lane.4.as_str())).collect();
    assert_eq!(heads, [[(Some("T0"), "extruder"); 4], [(Some("T1"), "extruder1"); 4]].concat());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lanes_of_a_box_turtle_feed_the_one_nozzle() {
    let (lanes, snapshot) = tree_of(MachineProfile::afc(), 4).await;

    let names: Vec<_> = lanes.iter().map(|lane| (lane.2.as_deref(), lane.5)).collect();
    assert_eq!(names, [(Some("lane1"), false), (Some("lane2"), true), (Some("lane3"), false), (Some("lane4"), false)]);
    let tree_lanes = snapshot.tree.lanes(&Default::default());
    assert_eq!(tree_lanes.iter().map(|lane| lane.empty).collect::<Vec<_>>(), [false, false, false, true]);
    assert_eq!(tree_lanes[2].spool_holder(), Some(spools::SpoolHolder::Tool(2)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_heads_of_afcs_tool_changer_each_carry_their_lane() {
    let (lanes, snapshot) = tree_of(MachineProfile::afc_toolchanger(), 4).await;

    let heads = &snapshot.tree.carriages[0].heads;
    assert_eq!(heads.iter().map(|head| head.active).collect::<Vec<_>>(), [false, true, false, false]);
    let placed: Vec<_> = lanes.iter().map(|lane| (lane.0.as_deref(), lane.2.as_deref(), lane.4.as_str())).collect();
    assert_eq!(
        placed,
        [
            (Some("e0"), Some("e0"), "extruder"),
            (Some("e1"), Some("e1"), "extruder1"),
            (Some("e2"), Some("e2"), "extruder2"),
            (Some("e3"), Some("e3"), "extruder3"),
        ]
    );
}

/// Drop on AFC's tool changer: Klipper lists `AFC_UNSELECT_TOOL`, the head leaves the shuttle and keeps its lane.
#[tokio::test(flavor = "multi_thread")]
async fn drops_the_head_of_afcs_tool_changer() {
    let endpoint = start_fake_with(MachineProfile::afc_toolchanger()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let mounted =
        |snapshot: &Snapshot| snapshot.status.afc.as_ref().is_some_and(|afc| afc.heads.iter().any(|head| head.mounted));
    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && mounted(snapshot)).await;
    assert_eq!(heads::drop_command(&snapshot.sources.klipper, &snapshot.status), Some("AFC_UNSELECT_TOOL"));

    service.send(Command::DropHead);
    let snapshot = wait_for(&mut channels, |snapshot| snapshot.status.afc.is_some() && !mounted(snapshot)).await;

    let afc = snapshot.status.afc.unwrap();
    assert_eq!(afc.current_load, None);
    assert!(afc.lane("e1").is_some_and(|lane| lane.in_tool));
}

/// AFC's service on a Box Turtle: a load stopped past the hub leaves the error and the hub switch triggered; "Back to
/// hub" pulls the lane back, "Clear error" ends the error state.
#[tokio::test(flavor = "multi_thread")]
async fn pulls_an_afc_lane_back_to_its_hub_and_clears_the_error() {
    let endpoint = start_fake_with(MachineProfile::afc()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.afc.is_some()).await;
    let hub_switch = |snapshot: &Snapshot| snapshot.status.afc.as_ref().and_then(|afc| afc.hub("Turtle_1")?.switch);

    service.send(Command::RunGcode { script: "FAKE_AFC_ERROR LANE=lane3".into() });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.afc.as_ref().is_some_and(|afc| afc.error && afc.current_load.is_none())
    })
    .await;
    let offered = changer::afc_service(&snapshot.status).unwrap();
    assert!(offered.hub_returns.iter().any(|entry| entry.lane == "lane3" && !entry.hub_clear));

    service.send(Command::AfcResetLane { lane: "lane3".into() });
    let snapshot = wait_for(&mut channels, |snapshot| hub_switch(snapshot) == Some(false)).await;
    let offered = changer::afc_service(&snapshot.status).unwrap();
    assert!(offered.hub_returns.iter().all(|entry| entry.hub_clear));

    service.send(Command::AfcResetFailure);
    let snapshot = wait_for(&mut channels, |snapshot| snapshot.status.afc.as_ref().is_some_and(|afc| !afc.error)).await;
    assert_eq!(snapshot.status.afc.unwrap().state, "Idle");
}

/// The next state of Spoolman that `condition` accepts.
async fn spoolman_until(channels: &mut ServiceChannels, condition: impl Fn(&SpoolmanState) -> bool) -> SpoolmanState {
    loop {
        let Event::Spoolman(state) = next_event(channels, |event| matches!(event, Event::Spoolman(_))).await else {
            unreachable!()
        };
        if condition(&state) {
            return *state;
        }
    }
}

fn happy_hare_in(mode: FakeSpoolmanMode) -> MachineProfile {
    MachineProfile::happy_hare(4).with_spoolman_mode(mode).expect("Happy Hare takes every mode")
}

fn gate_spool(snapshot: &Snapshot, gate: usize) -> Option<u32> {
    snapshot.status.mmu.as_ref().and_then(|mmu| mmu.gates.get(gate)).and_then(|gate| gate.spool_id)
}

#[tokio::test(flavor = "multi_thread")]
async fn in_pull_a_gate_gets_its_spool_through_spoolman_and_keeps_its_values() {
    let endpoint = start_fake_with(happy_hare_in(FakeSpoolmanMode::Pull)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;

    service.send(Command::AssignLaneSpool { lane: LaneId::Gate(3), spool_id: Some(4) });
    wait_for(&mut channels, |snapshot| gate_spool(snapshot, 3) == Some(4)).await;

    service.send(Command::SetLaneFilament { lane: LaneId::Gate(3), material: Some("PETG".into()), color: None });
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(refused, Event::CommandFailed { error: CommandError::GateValuesFromSpoolman, .. });
}

#[tokio::test(flavor = "multi_thread")]
async fn in_off_the_gates_keep_no_spools_and_the_gate_in_use_holds_the_active_spool() {
    let endpoint = start_fake_with(happy_hare_in(FakeSpoolmanMode::Off)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;

    service.send(Command::AssignLaneSpool { lane: LaneId::Gate(0), spool_id: Some(4) });
    let refused = next_event(&mut channels, |event| matches!(event, Event::CommandFailed { .. })).await;
    assert_matches!(refused, Event::CommandFailed { error: CommandError::NoGateSpools, .. });

    service.send(Command::MmuHome);
    service.send(Command::MmuSelectGate { gate: 2 });
    let snapshot =
        wait_for(&mut channels, |snapshot| snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gate == 2)).await;
    service.send(Command::SetActiveSpool { spool_id: Some(6) });
    let state = spoolman_until(&mut channels, |state| state.active_spool_id == Some(6)).await;

    let lanes = MachineTree::build(&snapshot.status).lanes(&state);
    let in_use = lanes.iter().find(|lane| lane.active).expect("gate 2 is selected");
    assert_eq!(in_use.spool_holder(), Some(spools::SpoolHolder::ActiveSpool));
    assert_eq!(spools::active_spool(&lanes).map(|spool| spool.id), Some(6));
    assert!(lane_filament(in_use, &snapshot.status).spool_differences.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gate_whose_copy_differs_from_its_spool_takes_the_values_again() {
    let endpoint = start_fake_with(happy_hare_in(FakeSpoolmanMode::Push)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;
    let state = spoolman_until(&mut channels, |state| state.spools.contains_key(&7)).await;

    // The fake starts with gate 1 holding PETG in orange, though its spool 7 is a two-colour PLA.
    let lanes = MachineTree::build(&snapshot.status).lanes(&state);
    let differences = lane_filament(&lanes[1], &snapshot.status).spool_differences;
    assert!(differences.iter().any(|difference| matches!(difference, SpoolDifference::Material { .. })));

    service.send(Command::RefreshLaneSpool { lane: LaneId::Gate(1) });
    let snapshot = wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.gates[1].material == "PLA")
    })
    .await;
    let lanes = MachineTree::build(&snapshot.status).lanes(&state);
    let filament = lane_filament(&lanes[1], &snapshot.status);
    assert!(filament.spool_differences.is_empty(), "{:?}", filament.spool_differences);
    assert_eq!(filament.colors.len(), 2, "the copy agrees, so the tile shows both colours of the spool");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_spool_in_the_loaded_gate_is_booked_on_once_it_is_set_as_the_active_spool() {
    let endpoint = start_fake_with(happy_hare_in(FakeSpoolmanMode::Push)).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    wait_for(&mut channels, |snapshot| ready(snapshot) && snapshot.status.mmu.is_some()).await;

    service.send(Command::MmuHome);
    service.send(Command::MmuLoadGate { gate: 0 });
    wait_for(&mut channels, |snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.filament == LoadedFilament::Loaded)
    })
    .await;
    spoolman_until(&mut channels, |state| state.active_spool_id == Some(1)).await;

    // Happy Hare sets the active spool only when loading, not when the loaded gate gets another spool.
    service.send(Command::AssignLaneSpool { lane: LaneId::Gate(0), spool_id: Some(4) });
    let snapshot = wait_for(&mut channels, |snapshot| gate_spool(snapshot, 0) == Some(4)).await;
    let state = spoolman_until(&mut channels, |state| state.spools.contains_key(&4)).await;
    let lanes = MachineTree::build(&snapshot.status).lanes(&state);
    assert_eq!(
        active_spool_mismatch(&snapshot.status, &lanes, &state),
        Some(ActiveSpoolMismatch { lane_spool: 4, active_spool: Some(1) })
    );

    service.send(Command::SetActiveSpool { spool_id: Some(4) });
    let state = spoolman_until(&mut channels, |state| state.active_spool_id == Some(4)).await;
    assert_eq!(active_spool_mismatch(&snapshot.status, &lanes, &state), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn afc_without_spoolman_counts_its_own_grams() {
    let profile = MachineProfile::afc().without_spoolman().expect("AFC runs without Spoolman");
    let endpoint = start_fake_with(profile).await;
    let (_service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| {
        ready(snapshot) && snapshot.status.afc.as_ref().is_some_and(|afc| afc.lanes.iter().any(|lane| lane.filled))
    })
    .await;
    assert!(!snapshot.sources.moonraker.spoolman);

    let lanes = MachineTree::build(&snapshot.status).lanes(&SpoolmanState::default());
    let filled = lanes.iter().find(|lane| lane.name.is_some() && !lane.empty).expect("a filled lane");
    let left = lane_filament(filled, &snapshot.status).left.expect("AFC reports its weight");
    assert!(left.estimated && left.grams > 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spool_for_the_active_head_is_also_booked_on() {
    let endpoint = start_fake_with(MachineProfile::toolchanger()).await;
    let (service, mut channels) =
        PrinterService::start(&tokio::runtime::Handle::current(), endpoint, CredentialStore::in_memory());
    let snapshot = wait_for(&mut channels, |snapshot| ready(snapshot) && !snapshot.status.tool_spools.is_empty()).await;
    let active_tool = snapshot.status.tool_spools.iter().find(|spool| spool.active).expect("one head is active").tool;

    service.send(Command::AssignToolSpool { tool: active_tool, spool_id: Some(6) });
    spoolman_until(&mut channels, |state| state.active_spool_id == Some(6)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_print_is_recorded_in_a_file_of_its_own_when_asked_to() {
    let endpoint = start_fake_with(MachineProfile::happy_hare(4)).await;
    let directory = tempfile::tempdir().unwrap();
    let recording = FlowRecording { directory: directory.path().to_owned(), printer: "fake".into() };
    let (service, mut channels) = PrinterService::start_with_files(
        &tokio::runtime::Handle::current(),
        endpoint,
        CredentialStore::in_memory(),
        ServiceFiles { recording: Some(recording), ..ServiceFiles::default() },
    );
    wait_for(&mut channels, ready).await;

    service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Printing).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    service.send(Command::CancelPrint);
    wait_for(&mut channels, |snapshot| snapshot.status.job.state == PrintState::Cancelled).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let files: Vec<_> = std::fs::read_dir(directory.path()).unwrap().flatten().map(|entry| entry.path()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    if let Ok(copy) = std::env::var("FLOW_RECORD_COPY") {
        std::fs::write(copy, &text).unwrap();
    }
    assert!(text.lines().any(|line| line.starts_with("# file: benchy.gcode")), "{text}");
    assert!(text.lines().any(|line| line.starts_with("# job_id: ") && !line.ends_with("unknown")), "{text}");
    assert!(text.lines().any(|line| line.contains(",row,")));
    assert!(text.trim_end().ends_with(",end,cancelled"));
}
