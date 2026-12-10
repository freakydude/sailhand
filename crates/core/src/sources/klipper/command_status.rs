//! What Klipper's status holds once a command has finished: the fields a setup step takes its result from.
//!
//! Klipper sends subscribed changes only every 250 ms (`klippy/webhooks.py` l.469, l.556), so the answer of a script
//! can come before them. The core therefore asks for these fields once the script has finished
//! ([`query_after`]) and reads them from that answer, not from the subscription.

use super::calibration::read_pending;
use super::commands::{GET_POSITION, PROBE, QUERY_ENDSTOPS, QUERY_PROBE, SHAPER_CALIBRATE};
use serde_json::{Map, Value, json};

const QUERY_ENDSTOPS_OBJECT: &str = "query_endstops";
const PROBE_OBJECT: &str = "probe";
const TOOLHEAD_OBJECT: &str = "toolhead";
const CONFIGFILE_OBJECT: &str = "configfile";
const LAST_QUERY: &str = "last_query";
const POSITION: &str = "position";
const PENDING_ITEMS: &str = "save_config_pending_items";

/// Parameters of `printer.objects.query` for the fields `script` changes, if a setup step reads its result there.
/// The script's first word decides, as for the console answer of a run.
pub fn query_after(script: &str) -> Option<Value> {
    let command = script.split_whitespace().next()?.to_ascii_uppercase();
    let (object, field) = match command.as_str() {
        // `query_endstops.py` l.22-23, l.37.
        QUERY_ENDSTOPS => (QUERY_ENDSTOPS_OBJECT, LAST_QUERY),
        // `probe.py` l.70-73, l.82.
        QUERY_PROBE => (PROBE_OBJECT, LAST_QUERY),
        // Where the toolhead stands, the same as the `toolhead:` line of `GET_POSITION` (`gcode_move.py` l.283-291,
        // `toolhead.py` l.381-382, l.512).
        PROBE | GET_POSITION => (TOOLHEAD_OBJECT, POSITION),
        // The recommendation of each axis is set as a pending option (`shaper_calibrate.py` l.418-425).
        SHAPER_CALIBRATE => (CONFIGFILE_OBJECT, PENDING_ITEMS),
        _ => return None,
    };
    Some(json!({ "objects": { object: [field] } }))
}

/// `query_endstops.last_query`: each endstop and whether it triggered. Klipper keeps the raw answer of the endstop
/// (`query_endstops.py` l.37), a number or a bool; empty before the first query.
pub fn endstops(status: &Value) -> Option<Vec<(String, bool)>> {
    let last = status.get(QUERY_ENDSTOPS_OBJECT)?.get(LAST_QUERY)?.as_object()?;
    let states: Vec<(String, bool)> = last.iter().map(|(name, value)| (name.clone(), triggered(value))).collect();
    (!states.is_empty()).then_some(states)
}

/// `probe.last_query`: whether the probe triggered at its last `QUERY_PROBE`.
pub fn probe_triggered(status: &Value) -> Option<bool> {
    status.get(PROBE_OBJECT)?.get(LAST_QUERY).map(triggered)
}

/// X and Y of `toolhead.position`.
pub fn toolhead_xy(status: &Value) -> Option<(f64, f64)> {
    let position = status.get(TOOLHEAD_OBJECT)?.get(POSITION)?.as_array()?;
    Some((position.first()?.as_f64()?, position.get(1)?.as_f64()?))
}

/// The options waiting for `SAVE_CONFIG` in `section`.
pub fn pending_options(status: &Value, section: &str) -> Option<Vec<(String, String)>> {
    read_pending(status.get(CONFIGFILE_OBJECT))
        .into_iter()
        .find(|pending| pending.section == section)
        .and_then(|pending| pending.options)
}

fn triggered(value: &Value) -> bool {
    match value {
        Value::Bool(triggered) => *triggered,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        _ => false,
    }
}

/// The objects of an answer of `printer.objects.query`: its `status`.
pub fn answered_status(answer: &Value) -> Value {
    answer.get("status").cloned().unwrap_or_else(|| Value::Object(Map::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_command_asks_for_the_fields_it_changes() {
        let objects = |script: &str| query_after(script).map(|params| params["objects"].clone());
        assert_eq!(objects("QUERY_ENDSTOPS"), Some(json!({ "query_endstops": ["last_query"] })));
        assert_eq!(objects("query_probe"), Some(json!({ "probe": ["last_query"] })));
        assert_eq!(objects("PROBE\nGET_POSITION"), Some(json!({ "toolhead": ["position"] })));
        assert_eq!(objects("GET_POSITION"), Some(json!({ "toolhead": ["position"] })));
        assert_eq!(objects("SHAPER_CALIBRATE AXIS=X"), Some(json!({ "configfile": ["save_config_pending_items"] })));
        assert_eq!(objects("PROBE_ACCURACY"), None);
        assert_eq!(objects("STEPPER_BUZZ STEPPER=stepper_x"), None);
    }

    #[test]
    fn endstops_trigger_by_number_or_bool() {
        let status = json!({ "query_endstops": { "last_query": { "x": 0, "y": 1, "z": true } } });
        let states = endstops(&status).unwrap();
        assert_eq!(states, [("x".to_owned(), false), ("y".to_owned(), true), ("z".to_owned(), true)]);
        assert_eq!(endstops(&json!({ "query_endstops": { "last_query": {} } })), None);
    }

    #[test]
    fn the_probe_query_and_the_toolhead_position_are_read() {
        let status = json!({ "probe": { "last_query": true }, "toolhead": { "position": [10.5, 20.25, 5.0, 0.0] } });
        assert_eq!(probe_triggered(&status), Some(true));
        assert_eq!(toolhead_xy(&status), Some((10.5, 20.25)));
        assert_eq!(toolhead_xy(&json!({})), None);
    }

    #[test]
    fn pending_options_of_one_section() {
        let status = json!({ "configfile": { "save_config_pending_items": {
            "input_shaper": { "shaper_type_x": "mzv", "shaper_freq_x": "53.8" }
        } } });
        let options = pending_options(&status, "input_shaper").unwrap();
        assert!(options.contains(&("shaper_type_x".to_owned(), "mzv".to_owned())));
        assert_eq!(pending_options(&status, "probe"), None);
    }
}
