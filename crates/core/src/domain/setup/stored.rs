//! The last setup results as lines of Sailhand's own block in the settings file:
//! `<helper>.<step>[.<target>] = at=<seconds>; [section=<s>; ][target=<name>; ]<name>=<value>; …`.

use super::catalog::{HelperId, StepId};
use super::results::{ResultKey, StepResult};

const FIELD_SEPARATOR: &str = "; ";
const AT: &str = "at";
const SECTION: &str = "section";
const TARGET: &str = "target";

/// The key and the value of a result's line. A target's spaces become `_` in the key; the value keeps its exact name.
pub fn entry(key: &ResultKey, result: &StepResult) -> (String, String) {
    let mut name = format!("{}.{}", key.helper.key(), key.step.key());
    if let Some(target) = &key.target {
        name.push('.');
        name.push_str(&target.replace(' ', "_"));
    }
    let mut fields = vec![format!("{AT}={}", result.at)];
    fields.extend(result.section.iter().map(|section| format!("{SECTION}={}", clean(section))));
    fields.extend(key.target.iter().map(|target| format!("{TARGET}={}", clean(target))));
    fields.extend(result.values.iter().map(|(name, value)| format!("{}={}", clean(name), clean(value))));
    (name, fields.join(FIELD_SEPARATOR))
}

/// Steps whose answer the step shows as Klipper wrote it, without a result; earlier versions kept one.
const NOT_KEPT: [(HelperId, StepId); 4] = [
    (HelperId::Probe, StepId::ProbeAccuracy),
    (HelperId::Resonances, StepId::Accelerometer),
    (HelperId::LoadCell, StepId::Diagnose),
    (HelperId::LoadCell, StepId::TestTap),
];

/// Whether a result read back is still kept; one of a step that no longer has a result is dropped.
pub fn is_kept(key: &ResultKey) -> bool {
    !NOT_KEPT.contains(&(key.helper, key.step))
}

/// Reads one line back; the error names what is wrong, the caller skips the line.
pub fn parse_result(key: &str, value: &str) -> Result<(ResultKey, StepResult), String> {
    let mut parts = key.splitn(3, '.');
    let helper = parts.next().and_then(HelperId::from_key).ok_or("unknown helper")?;
    let step = parts.next().and_then(StepId::from_key).ok_or("unknown step")?;
    let has_target_part = parts.next().is_some();
    let (mut at, mut section, mut target, mut values) = (None, None, None, Vec::new());
    for field in value.split(';').map(str::trim).filter(|field| !field.is_empty()) {
        let (name, text) = field.split_once('=').ok_or_else(|| format!("`{field}` is not name=value"))?;
        match name.trim() {
            AT => at = Some(text.trim().parse::<i64>().map_err(|_| format!("`{text}` is not a time"))?),
            SECTION => section = Some(text.trim().to_owned()),
            TARGET => target = Some(text.trim().to_owned()),
            other => values.push((other.to_owned(), text.trim().to_owned())),
        }
    }
    if has_target_part != target.is_some() {
        return Err("the target in the key and in the value differ".to_owned());
    }
    let at = at.ok_or("no time")?;
    Ok((ResultKey { helper, step, target }, StepResult { at, section, values }))
}

/// A value cannot hold the field separator.
fn clean(text: &str) -> String {
    text.replace(';', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune_key() -> ResultKey {
        ResultKey { helper: HelperId::Heaters, step: StepId::Tune, target: Some("heater_generic chamber".into()) }
    }

    fn pair(name: &str, value: &str) -> (String, String) {
        (name.to_owned(), value.to_owned())
    }

    #[test]
    fn a_result_line_reads_back_as_written() {
        let result = StepResult {
            at: 1765106700,
            section: Some("heater_generic chamber".into()),
            values: vec![pair("pid_kp", "21.034"), pair("pid_ki", "1.102"), pair("pid_kd", "100.389")],
        };
        let (key, value) = entry(&tune_key(), &result);
        assert_eq!(key, "heaters.tune.heater_generic_chamber");
        assert_eq!(
            value,
            "at=1765106700; section=heater_generic chamber; target=heater_generic chamber; pid_kp=21.034; pid_ki=1.102; pid_kd=100.389"
        );
        assert_eq!(parse_result(&key, &value), Ok((tune_key(), result)));
    }

    #[test]
    fn a_result_without_target_or_section_reads_back() {
        let key = ResultKey { helper: HelperId::Leveling, step: StepId::Level, target: None };
        let result = StepResult { at: 5, section: None, values: vec![pair("applied", "yes")] };
        let (name, value) = entry(&key, &result);
        assert_eq!((name.as_str(), value.as_str()), ("leveling.level", "at=5; applied=yes"));
        assert_eq!(parse_result(&name, &value), Ok((key, result)));
    }

    #[test]
    fn lines_that_make_no_sense_are_errors() {
        assert!(parse_result("z_height.paper_test", "nonsense").is_err());
        assert!(parse_result("z_height.paper_test", "z_offset=0.5").is_err(), "no time");
        assert!(parse_result("future.step", "at=1").is_err());
        let (accuracy, _) = parse_result("probe.probe_accuracy", "at=1; range=0.01").unwrap();
        assert!(!is_kept(&accuracy) && is_kept(&tune_key()));
        assert!(parse_result("heaters.tune.extruder", "at=1").is_err(), "target only in the key");
    }
}
