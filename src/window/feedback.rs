//! A real action result outranks passive hover hints for a short visible interval.
use std::time::{Duration, Instant};
pub(super) const ACTION_HOLD: Duration = Duration::from_millis(2500);
pub(super) fn hint_allowed(until: Option<Instant>, now: Instant) -> bool {
    until.is_none_or(|deadline| now >= deadline)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_wins_then_hover_resumes() {
        let now = Instant::now();
        assert!(hint_allowed(None, now));
        let end = now + ACTION_HOLD;
        assert!(!hint_allowed(Some(end), now));
        assert!(!hint_allowed(Some(end), end - Duration::from_millis(1)));
        assert!(hint_allowed(Some(end), end));
        assert!(hint_allowed(Some(end), end + Duration::from_secs(1)));
    }
}
