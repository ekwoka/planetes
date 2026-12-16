//! Shared number formats.

/// `mass` (kg) as `12.3 kg`, never `-0.0 kg`: an empty loadout's mass is an empty
/// float sum, which is negative zero, and anything under zero (rounding) shows as 0.
pub fn kg(mass: f32) -> String {
    // `+ 0.0` turns -0.0 into 0.0; `max` clamps the rest (and NaN) to 0.
    format!("{:.1} kg", (mass + 0.0).max(0.0))
}

/// `secs` as `m:ss`.
pub fn clock(secs: f32) -> String {
    let secs = secs.max(0.0).round() as u64;
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kg_never_shows_negative_zero() {
        assert_eq!(kg(-0.0), "0.0 kg");
        assert_eq!(kg(std::iter::empty::<f32>().sum()), "0.0 kg");
        assert_eq!(kg(-0.01), "0.0 kg");
        assert_eq!(kg(12.34), "12.3 kg");
    }

    #[test]
    fn clock_formats_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.4), "1:05");
        assert_eq!(clock(-3.0), "0:00");
    }
}
