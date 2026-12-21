//! Number helpers shared by the simulated objects.

/// `value` rounded to `decimals` places, as the simulated objects report their values.
pub(crate) fn round(value: f64, decimals: i32) -> f64 {
    let factor = 10f64.powi(decimals);
    (value * factor).round() / factor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_to_the_given_places() {
        assert_eq!(round(1.23456, 3), 1.235);
        assert_eq!(round(-0.125, 2), -0.13);
        assert_eq!(round(0.0000014, 6), 0.000001);
    }
}
