//! End-to-end tests of the calibration commands of Happy Hare and AFC: what a client sees on the wire.

use fake_moonraker::machine::MachineProfile;
use fake_moonraker::server::{ServerConfig, serve};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const WAIT_LIMIT: Duration = Duration::from_secs(10);
/// Long enough for several status ticks.
const QUIET: Duration = Duration::from_millis(150);

struct Client {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
    /// Console lines and status updates since the last `take`.
    console: Vec<String>,
    updates: Vec<Value>,
}

impl Client {
    async fn start(profile: MachineProfile) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let config = ServerConfig {
            time_scale: 1000.0,
            status_interval: Duration::from_millis(20),
            profile,
            ..ServerConfig::default()
        };
        tokio::spawn(serve(listener, config));
        let (socket, _) = connect_async(format!("ws://{address}/websocket")).await.unwrap();
        Self { socket, next_id: 0, console: Vec::new(), updates: Vec::new() }
    }

    fn note(&mut self, message: &Value) {
        match message["method"].as_str() {
            Some("notify_gcode_response") => self.console.push(message["params"][0].as_str().unwrap().to_owned()),
            Some("notify_status_update") => self.updates.push(message["params"][0].clone()),
            _ => {}
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.socket.send(Message::text(request.to_string())).await.unwrap();
        loop {
            let frame = timeout(WAIT_LIMIT, self.socket.next()).await.unwrap().unwrap().unwrap();
            let Message::Text(text) = frame else { continue };
            let message: Value = serde_json::from_str(text.as_str()).unwrap();
            if message["id"] == id {
                return message;
            }
            self.note(&message);
        }
    }

    /// Runs a script that has to succeed and returns the console lines that came before its reply.
    async fn script(&mut self, script: &str) -> Vec<String> {
        self.console.clear();
        let reply = self.request("printer.gcode.script", json!({ "script": script })).await;
        assert_eq!(reply["result"], "ok", "{script}: {reply}");
        std::mem::take(&mut self.console)
    }

    async fn listen(&mut self) {
        while let Ok(Some(Ok(Message::Text(text)))) = timeout(QUIET, self.socket.next()).await {
            let message = serde_json::from_str(text.as_str()).unwrap();
            self.note(&message);
        }
    }

    async fn query(&mut self, object: &str) -> Value {
        let params = json!({ "objects": { object: null } });
        self.request("printer.objects.query", params).await["result"]["status"][object].clone()
    }

    async fn subscribe(&mut self, objects: &[&str]) {
        let objects: serde_json::Map<String, Value> =
            objects.iter().map(|object| ((*object).to_owned(), Value::Null)).collect();
        self.request("printer.objects.subscribe", json!({ "objects": objects })).await;
    }
}

fn contains(lines: &[String], part: &str) -> bool {
    lines.iter().any(|line| line.contains(part))
}

#[tokio::test]
async fn happy_hare_saves_values_that_only_a_query_shows() {
    let mut client = Client::start(MachineProfile::ercf(4)).await;
    client.subscribe(&["save_variables", "mmu"]).await;
    let before = client.query("save_variables").await["variables"].clone();
    assert_eq!(before["mmu_unit0_gear_rotation_distances"][2], -1);

    client.script("MMU_HOME\nMMU_SELECT GATE=2").await;
    let lines = client.script("MMU_CALIBRATE_GEAR LENGTH=100 MEASURED=99").await;
    assert_eq!(
        lines,
        [
            "// MMU gear stepper for gate 2 'rotation_distance' calculated to be 22.5044 (currently: 22.7317)",
            "// Calibrated rotation distance (22.5044) has been saved for gate 2",
        ]
    );
    client.listen().await;
    assert!(client.updates.iter().all(|update| update.get("save_variables").is_none()), "{:?}", client.updates);
    let after = client.query("save_variables").await["variables"].clone();
    assert_eq!(after["mmu_unit0_gear_rotation_distances"][2], 22.5044);

    let lines = client.script("MMU_CALIBRATE_BOWDEN").await;
    assert!(contains(&lines, "// Calibrated bowden length (1652.3mm) has been saved for gates 0-3"), "{lines:?}");
    let after = client.query("save_variables").await["variables"].clone();
    assert_eq!(after["mmu_unit0_bowden_lengths"], json!([1652.3, 1652.3, 1652.3, 1652.3]));
}

#[tokio::test]
async fn happy_hare_refuses_in_the_console_and_the_call_ends_well() {
    let mut client = Client::start(MachineProfile::ercf(4)).await;
    assert_eq!(
        client.script("MMU_CALIBRATE_GEAR MEASURED=99").await,
        ["!! Operation not possible. No MMU gate selected"]
    );
    client.script("MMU_HOME\nMMU_SELECT GATE=0\nMMU_LOAD").await;
    assert_eq!(client.script("MMU_CALIBRATE_BOWDEN").await, ["!! Operation not possible. Filament is loaded"]);
    assert_eq!(client.script("MMU_CALIBRATE_ENCODER").await, ["!! No encoder fitted to unit0"]);
}

#[tokio::test]
async fn happy_hare_calibrates_the_encoder_and_the_other_gates_with_it() {
    let profile = MachineProfile { encoder: true, ..MachineProfile::ercf(4) };
    let mut client = Client::start(profile).await;
    let settings = client.query("configfile").await["settings"].clone();
    assert_eq!(settings["mmu_unit unit0"]["encoder"], json!(["unit0"]));
    let help = client.request("printer.gcode.help", json!({})).await["result"].clone();
    assert!(help.get("MMU_CALIBRATE_GATE").is_some() && help.get("MMU_TEST_MOVE").is_some());

    client.script("MMU_HOME\nMMU_SELECT GATE=0").await;
    let lines = client.script("MMU_CALIBRATE_ENCODER").await;
    assert!(contains(&lines, "// Encoder calibration has been saved"), "{lines:?}");
    assert_eq!(client.query("save_variables").await["variables"]["mmu_unit0_encoder_resolution"], 1.023);

    let lines = client.script("MMU_CALIBRATE_GATE GATE=2").await;
    assert!(contains(&lines, "has been saved for gate 2"), "{lines:?}");
    let lines = client.script("MMU_CALIBRATE_GATE ALL=1 UNIT=unit0").await;
    assert!(contains(&lines, "!! MMU issue: Calibration for gate 3 failed"), "the last gate is empty: {lines:?}");
}

/// Loads the toolhead off, which the Box Turtle of the fake starts with.
async fn unloaded_afc() -> Client {
    let mut client = Client::start(MachineProfile::afc()).await;
    client.script("TOOL_UNLOAD").await;
    client
}

#[tokio::test]
async fn afc_refuses_with_the_toolhead_loaded() {
    let mut client = Client::start(MachineProfile::afc()).await;
    assert_eq!(
        client.script("CALIBRATE_AFC LANE=lane1").await,
        [
            "// action:prompt_end",
            "current afc lane2 is not None, cannot calibrate",
            "!! Tool must be unloaded to calibrate system",
        ]
    );
}

#[tokio::test]
async fn afc_writes_its_lines_and_opens_the_completion_prompt_before_the_reply() {
    let mut client = unloaded_afc().await;
    assert_eq!(client.query("AFC").await["td1_present"], true);
    let lines = client.script("CALIBRATE_AFC BOWDEN=lane1").await;
    assert_eq!(
        lines,
        [
            "// action:prompt_end",
            "No lanes selected to calibrate dist_hub",
            "Starting AFC distance Calibrations",
            "Calibrating Bowden Length with lane1",
            "afc_bowden_length: New: 1731.5 Old: 1725.0\n<span class=info--text>Saved afc_bowden_length:1731.5 in \
             AFC_hub Turtle_1 section to configuration file</span>",
            "afc_unload_bowden_length: New: 1731.5 Old: 1725.0\n<span class=info--text>Saved \
             afc_unload_bowden_length:1731.5 in AFC_hub Turtle_1 section to configuration file</span>",
            "Bowden length calibration Done!",
            "// action:prompt_begin AFC Calibration",
            "// action:prompt_text Calibration was completed for Bowden_length: lane1.",
            "// action:prompt_text Would you like to do more calibrations?",
            "// action:prompt_button Yes|AFC_Calibration|primary",
            "// action:prompt_button No|AFC_HAPPY_P STEP='AFC Calibration'|info",
            "// action:prompt_footer_button Cancel|RESPOND TYPE=command MSG=action:prompt_end|warning",
            "// action:prompt_show",
        ]
    );
    assert_eq!(client.query("AFC_hub Turtle_1").await["afc_bowden_length"], 1731.5);

    let lines = client.script("CALIBRATE_AFC LANE=lane1").await;
    assert!(contains(&lines, "lane1 dist_hub: New: 152.5 Old: 155.0\n"), "{lines:?}");
    assert_eq!(client.query("AFC_stepper lane1").await["dist_hub"], 152.5);

    let lines = client.script("CALIBRATE_AFC TD1=lane1 DISTANCE=50").await;
    assert!(contains(&lines, "td1_bowden_length: New: 1600.0 Old: 1675.0"), "{lines:?}");
    assert!(contains(&lines, "// action:prompt_begin TD-1 Calibration"));

    let lines = client.script("AFC_HAPPY_P STEP='AFC Calibration'").await;
    assert_eq!(lines[0], "// action:prompt_begin AFC Calibration Completed");
    assert_eq!(lines.last().unwrap(), "// action:prompt_end");
}

#[tokio::test]
async fn a_failed_afc_calibration_leaves_the_hub_triggered_until_the_lane_is_reset() {
    for (command, title, distance) in [
        ("CALIBRATE_AFC LANE=lane1", "AFC Calibration Failed", "255.0"),
        ("CALIBRATE_AFC BOWDEN=lane1", "AFC Bowden Calibration Failed", "2225.0"),
        ("CALIBRATE_AFC TD1=lane1 DISTANCE=50", "TD-1 Calibration Failed", "1750.0"),
    ] {
        let mut client = unloaded_afc().await;
        client.script("FAKE_AFC_CALIBRATION_FAIL").await;
        let lines = client.script(command).await;
        assert!(lines.iter().any(|line| line.starts_with("!! ")), "{lines:?}");
        assert!(contains(&lines, &format!("// action:prompt_begin {title}")), "{lines:?}");
        let reset = format!("AFC_LANE_RESET LANE=lane1 DISTANCE={distance}");
        assert!(contains(&lines, &format!("// action:prompt_button Reset lane|{reset}|primary")), "{lines:?}");
        assert_eq!(client.query("AFC_hub Turtle_1").await["state"], true);

        let lines = client.script(&reset).await;
        assert_eq!(lines[0], "// action:prompt_end");
        assert_eq!(client.query("AFC_hub Turtle_1").await["state"], false);
    }
}
