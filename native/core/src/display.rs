//! The headset's display: which refresh rate to ask the runtime for.

/// The rate the game runs at on the Quest 3 (docs/plan.md *Frame rate*).
pub const TARGET_REFRESH_HZ: f32 = 120.0;

/// The rate in `available` (what the runtime offers, in Hz) that matches `target` within half a
/// hertz, or `None` when it offers none (the runtime then keeps its own default). Runtimes report
/// rates like 119.99, so this returns the runtime's own value, not `target`.
pub fn requestable_refresh_rate(available: &[f32], target: f32) -> Option<f32> {
    available
        .iter()
        .copied()
        .find(|rate| (rate - target).abs() < 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_runtimes_value_for_the_target() {
        let quest3 = [72.0, 80.0, 90.0, 119.99];
        assert_eq!(
            requestable_refresh_rate(&quest3, TARGET_REFRESH_HZ),
            Some(119.99)
        );
    }

    #[test]
    fn none_when_the_target_is_not_offered() {
        assert_eq!(
            requestable_refresh_rate(&[72.0, 90.0], TARGET_REFRESH_HZ),
            None
        );
        assert_eq!(requestable_refresh_rate(&[], TARGET_REFRESH_HZ), None);
    }
}
