//! The once-a-minute rule (USAGE-012).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::event::Use;

/// How long the same use isn't recorded again.
pub const ONCE_EVERY: Duration = Duration::from_secs(60);

/// USAGE-012: a `feature_used` with the same values as one recorded less
/// than a minute before isn't recorded, which keeps ink strokes, undo and
/// voice from flooding the queue. Kept in memory only, so it starts afresh
/// each launch.
#[derive(Debug, Default)]
pub struct OnceAMinute {
    last: HashMap<Use, Instant>,
}

impl OnceAMinute {
    /// Whether `used` at `now` is recorded; if it is, it's remembered.
    pub fn allows(&mut self, used: Use, now: Instant) -> bool {
        if let Some(at) = self.last.get(&used)
            && now.saturating_duration_since(*at) < ONCE_EVERY
        {
            return false;
        }
        // What's older than a minute no longer stops anything.
        if self.last.len() >= 64 {
            self.last
                .retain(|_, at| now.saturating_duration_since(*at) < ONCE_EVERY);
        }
        self.last.insert(used, now);
        true
    }

    /// Forgets every use (USAGE-009).
    pub fn clear(&mut self) {
        self.last.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::{Board, By, Feature, Kind, Via};

    fn used(feature: Feature, via: Via, kind: Option<Kind>, by: By) -> Use {
        Use {
            feature,
            via,
            kind,
            by,
            board: Board::Laptop,
        }
    }

    #[test]
    fn usage_012_the_same_values_count_once_a_minute() {
        let mut rule = OnceAMinute::default();
        let start = Instant::now();
        let ink = used(Feature::InkDraw, Via::Dock, None, By::You);
        assert!(rule.allows(ink, start));
        assert!(!rule.allows(ink, start + Duration::from_secs(59)));
        // Any other value is another use.
        assert!(rule.allows(used(Feature::InkDraw, Via::Shortcut, None, By::You), start));
        assert!(rule.allows(used(Feature::InkDraw, Via::Dock, None, By::Claude), start));
        assert!(rule.allows(used(Feature::Undo, Via::Shortcut, Some(Kind::Undo), By::You), start));
        assert!(!rule.allows(used(Feature::Undo, Via::Shortcut, Some(Kind::Undo), By::You), start));
        assert!(rule.allows(used(Feature::Undo, Via::Shortcut, Some(Kind::Redo), By::You), start));
        // A minute on, it counts again, and the minute starts over from then.
        assert!(rule.allows(ink, start + ONCE_EVERY));
        assert!(!rule.allows(ink, start + ONCE_EVERY + Duration::from_secs(30)));
        rule.clear();
        assert!(rule.allows(ink, start + ONCE_EVERY + Duration::from_secs(31)));
    }
}
