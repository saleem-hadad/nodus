//! How loud someone in the call is, for the avatar rings that swell with
//! the voice (VOICE-056): a 20 ms frame's RMS in dBFS, from −60 dBFS
//! (nothing) to −12 dBFS (full), rising at once and falling away over about
//! 150 ms.

/// The level that reads as nothing, and as full, in dBFS.
pub const QUIET_DB: f32 = -60.0;
pub const FULL_DB: f32 = -12.0;
/// What's kept of the level each 20 ms while it falls: about a quarter is
/// left after 150 ms.
const FALL: f32 = 0.83;
/// Below this a falling level is nothing.
const GONE: f32 = 0.005;

/// A frame's RMS in dBFS; −120 for silence.
pub fn rms_db(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return -120.0;
    }
    let energy = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    10.0 * energy.max(1e-12).log10()
}

/// A level in dBFS as 0–1.
pub fn loudness(db: f32) -> f32 {
    ((db - QUIET_DB) / (FULL_DB - QUIET_DB)).clamp(0.0, 1.0)
}

/// One person's level, 0–1, frame by frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Level(f32);

impl Level {
    /// A frame that was heard (or sent).
    pub fn frame(&mut self, frame: &[f32]) {
        self.0 = loudness(rms_db(frame)).max(self.fallen());
    }

    /// 20 ms of nothing.
    pub fn silent(&mut self) {
        self.0 = self.fallen();
    }

    fn fallen(self) -> f32 {
        let level = self.0 * FALL;
        if level < GONE { 0.0 } else { level }
    }

    pub fn get(self) -> f32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_at_once_and_falls_away() {
        let loud = vec![0.5f32; 960];
        let mut level = Level::default();
        assert_eq!(level.get(), 0.0);
        level.frame(&loud);
        // −6 dBFS: full.
        assert_eq!(level.get(), 1.0);
        let mut falls = Vec::new();
        for _ in 0..8 {
            level.silent();
            falls.push(level.get());
        }
        assert!(falls.windows(2).all(|w| w[1] < w[0]), "{falls:?}");
        // About a quarter after 150 ms.
        assert!((0.2..0.3).contains(&falls[6]), "{falls:?}");
        for _ in 0..40 {
            level.silent();
        }
        assert_eq!(level.get(), 0.0);
        // A quieter frame while falling doesn't pull it down faster.
        level.frame(&loud);
        level.frame(&[0.0; 960]);
        assert!((level.get() - FALL).abs() < 1e-4);
    }

    #[test]
    fn maps_dbfs_onto_the_ring() {
        assert_eq!(loudness(-80.0), 0.0);
        assert_eq!(loudness(-60.0), 0.0);
        assert!((loudness(-36.0) - 0.5).abs() < 1e-6);
        assert_eq!(loudness(-3.0), 1.0);
        assert_eq!(rms_db(&[]), -120.0);
        assert_eq!(rms_db(&[0.0; 10]), -120.0);
    }
}
