//! The rows measured per gear and the rotation distance they give.

use std::collections::BTreeMap;

/// Two rotation distances in use within this many mm are the same one.
const SAME_USED_MM: f64 = 0.0005;
/// A row stands out when extruded / encoder is off the median of all rows by more than this share (assumed).
const STANDING_OUT_SHARE: f64 = 0.01;
/// With two rows nobody can tell which one is wrong.
const FEWEST_ROWS_TO_COMPARE: usize = 3;

/// One run of a gear: the filament marked before its inlet, extruded, and what is left to the mark.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measurement {
    /// Set by [`Measurements::add`].
    pub id: u32,
    /// The rotation distance in mm the gear ran with; `None` if the printer did not tell it.
    pub used: Option<f64>,
    /// Where the filament was marked, in mm from the inlet.
    pub mark: f64,
    /// The length in mm the gear was told to move.
    pub length: f64,
    /// What the encoder counted in mm during the run.
    pub encoder: Option<f64>,
    /// What is left to the mark in mm, once entered.
    pub left: Option<f64>,
}

impl Measurement {
    /// The length the gear really moved. A rest of 0 does not count, as the mark may have run through.
    pub fn extruded(&self) -> Option<f64> {
        self.left.filter(|left| *left > 0.0 && *left < self.mark).map(|left| self.mark - left)
    }
}

/// The rows by target, kept as long as they belong to the same rotation distance in use.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Measurements(BTreeMap<String, Vec<Measurement>>, LastIds);

/// The highest id each target has given out, so that a removed one is not used again.
type LastIds = BTreeMap<String, u32>;

impl Measurements {
    pub fn of(&self, target: &str) -> &[Measurement] {
        self.0.get(target).map_or(&[], Vec::as_slice)
    }

    /// Gives the row its id and drops the older rows of another value in use.
    pub fn add(&mut self, target: &str, mut row: Measurement) {
        let last = self.1.entry(target.to_owned()).or_default();
        *last += 1;
        row.id = *last;
        let rows = self.0.entry(target.to_owned()).or_default();
        rows.retain(|older| same_used(older.used, row.used));
        rows.push(row);
    }

    pub fn set_left(&mut self, target: &str, id: u32, left: f64) {
        if let Some(row) = self.0.get_mut(target).and_then(|rows| rows.iter_mut().find(|row| row.id == id)) {
            row.left = Some(left);
        }
    }

    pub fn remove(&mut self, target: &str, id: u32) {
        if let Some(rows) = self.0.get_mut(target) {
            rows.retain(|row| row.id != id);
        }
    }

    pub fn clear(&mut self, target: &str) {
        self.0.remove(target);
    }
}

/// Whether two rotation distances in use are the same one.
pub(super) fn same_used(one: Option<f64>, other: Option<f64>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => (one - other).abs() <= SAME_USED_MM,
        (None, None) => true,
        _ => false,
    }
}

/// The means of the counting rows and the rotation distance they give.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Correction {
    /// Mean length in mm the gear was told to move.
    pub length: f64,
    /// Mean length in mm it really moved.
    pub extruded: f64,
    /// The new rotation distance in mm, to 3 decimals; `None` without the value in use.
    pub new: Option<f64>,
}

/// `None` without a counting row. The rows belong to one value in use, see [`Measurements::add`].
pub fn correction(rows: &[Measurement]) -> Option<Correction> {
    let counting: Vec<(&Measurement, f64)> = rows.iter().filter_map(|row| Some((row, row.extruded()?))).collect();
    let used = counting.first()?.0.used;
    let count = counting.len() as f64;
    let length = counting.iter().map(|(row, _)| row.length).sum::<f64>() / count;
    let extruded = counting.iter().map(|(_, extruded)| extruded).sum::<f64>() / count;
    let new = used.map(|used| round_to_thousandths(used * extruded / length));
    Some(Correction { length, extruded, new })
}

fn round_to_thousandths(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// The rows the encoder disagrees with: it has to differ from the tape by the same share every time.
pub fn standing_out(rows: &[Measurement]) -> Vec<u32> {
    let ratios: Vec<(u32, f64)> = rows.iter().filter_map(|row| Some((row.id, encoder_ratio(row)?))).collect();
    if ratios.len() < FEWEST_ROWS_TO_COMPARE {
        return Vec::new();
    }
    let median = median(ratios.iter().map(|(_, ratio)| *ratio).collect());
    let off = |ratio: f64| (ratio / median - 1.0).abs() > STANDING_OUT_SHARE;
    ratios.into_iter().filter(|(_, ratio)| off(*ratio)).map(|(id, _)| id).collect()
}

fn encoder_ratio(row: &Measurement) -> Option<f64> {
    let encoder = row.encoder.filter(|encoder| *encoder > 0.0)?;
    Some(row.extruded()? / encoder)
}

/// The middle value, the mean of the two middle ones for an even number; `values` is not empty.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len() % 2 == 0 { (values[middle - 1] + values[middle]) / 2.0 } else { values[middle] }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USED: f64 = 22.679;
    const GEAR: &str = "extruder";

    fn measured(mark: f64, length: f64, left: Option<f64>) -> Measurement {
        Measurement { used: Some(USED), mark, length, left, ..Measurement::default() }
    }

    fn left(left: f64) -> Measurement {
        measured(470.0, 450.0, Some(left))
    }

    fn with_encoder(encoder: f64, rest: f64) -> Measurement {
        Measurement { encoder: Some(encoder), ..left(rest) }
    }

    fn added(rows: impl IntoIterator<Item = Measurement>) -> Measurements {
        let mut measurements = Measurements::default();
        for row in rows {
            measurements.add(GEAR, row);
        }
        measurements
    }

    fn ids(measurements: &Measurements) -> Vec<u32> {
        measurements.of(GEAR).iter().map(|row| row.id).collect()
    }

    fn round3(value: f64) -> f64 {
        (value * 1000.0).round() / 1000.0
    }

    #[test]
    fn one_row_is_enough() {
        let correction = correction(&[left(41.5)]).unwrap();
        assert_eq!((correction.length, correction.extruded, correction.new), (450.0, 428.5, Some(21.595)));
    }

    #[test]
    fn rows_are_averaged() {
        let correction = correction(&[left(41.5), left(42.0)]).unwrap();
        assert_eq!((correction.extruded, correction.new), (428.25, Some(21.583)));
    }

    #[test]
    fn other_lengths_count_by_length() {
        let rows = [left(41.5), measured(120.0, 100.0, Some(24.0))];
        let correction = correction(&rows).unwrap();
        assert_eq!(correction.new, Some(round3(USED * 524.5 / 550.0)));
        assert_eq!((correction.length, correction.extruded), (275.0, 262.25));
    }

    #[test]
    fn a_row_without_a_usable_rest_does_not_count() {
        for rest in [None, Some(0.0), Some(470.0), Some(480.0), Some(-1.0), Some(f64::NAN)] {
            let row = measured(470.0, 450.0, rest);
            assert_eq!(row.extruded(), None, "{rest:?}");
            assert_eq!(correction(&[row]), None, "{rest:?}");
        }
        assert_eq!(correction(&[left(41.5), measured(470.0, 450.0, None)]), correction(&[left(41.5)]));
    }

    #[test]
    fn without_a_value_in_use_the_means_remain() {
        let correction = correction(&[Measurement { used: None, ..left(41.5) }]).unwrap();
        assert_eq!((correction.new, correction.extruded), (None, 428.5));
    }

    #[test]
    fn another_value_in_use_drops_the_older_rows() {
        let measurements = added([left(41.5), Measurement { used: Some(21.595), ..left(20.0) }]);
        assert_eq!(measurements.of(GEAR).len(), 1);
        assert_eq!(measurements.of(GEAR)[0].used, Some(21.595));
    }

    #[test]
    fn the_same_value_in_use_keeps_the_rows() {
        let measurements = added([left(41.5), Measurement { used: Some(USED + 0.0004), ..left(42.0) }]);
        assert_eq!(measurements.of(GEAR).len(), 2);
    }

    #[test]
    fn an_unknown_value_in_use_is_another_one() {
        let unknown = Measurement { used: None, ..left(41.5) };
        assert_eq!(added([left(41.5), unknown]).of(GEAR).len(), 1);
        assert_eq!(added([unknown, left(41.5)]).of(GEAR).len(), 1);
        assert_eq!(added([unknown, unknown]).of(GEAR).len(), 2);
    }

    #[test]
    fn ids_stay_unique_after_a_removal() {
        let mut measurements = added([left(41.5), left(42.0)]);
        assert_eq!(ids(&measurements), [1, 2]);
        measurements.remove(GEAR, 2);
        measurements.add(GEAR, left(43.0));
        assert_eq!(ids(&measurements), [1, 3]);
        measurements.clear(GEAR);
        assert!(measurements.of(GEAR).is_empty());
        measurements.add(GEAR, left(43.0));
        assert_eq!(ids(&measurements), [4]);
    }

    #[test]
    fn the_rows_of_each_gear_are_their_own() {
        let mut measurements = added([left(41.5)]);
        measurements.add("0", Measurement { used: Some(5.0), ..left(42.0) });
        measurements.set_left("0", 1, 40.0);
        assert_eq!((measurements.of(GEAR)[0].left, measurements.of("0")[0].left), (Some(41.5), Some(40.0)));
        measurements.clear("0");
        assert_eq!(measurements.of(GEAR).len(), 1);
        assert!(measurements.of("unknown").is_empty());
    }

    #[test]
    fn the_odd_row_stands_out() {
        let measurements = added([with_encoder(449.8, 41.5), with_encoder(449.7, 51.0), with_encoder(449.8, 42.0)]);
        assert_eq!(standing_out(measurements.of(GEAR)), [ids(&measurements)[1]]);
    }

    #[test]
    fn two_rows_never_stand_out() {
        let odd = [with_encoder(449.8, 41.5), with_encoder(449.7, 151.0)];
        assert!(standing_out(&odd).is_empty());
        let without = [left(41.5), measured(470.0, 450.0, None)];
        assert!(standing_out(&[odd[0], odd[1], without[0], without[1]]).is_empty(), "they do not count");
    }
}
