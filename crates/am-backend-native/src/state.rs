//! Shared transport state between the backend, the pipeline, and event emission.
//!
//! These fields are read from the audio callback path and the async backend, so
//! they are atomics rather than locks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Playback position is derived as `base + delivered frames / sample rate`, where
/// `base` is the offset of the point the current decode run started from.
#[derive(Debug, Default)]
pub struct PlaybackState {
    base_ms: AtomicU64,
    sample_rate: AtomicU32,
    paused: AtomicBool,
    volume: AtomicU32,
    ended: AtomicBool,
}

impl PlaybackState {
    /// Create state at position zero, full volume, not paused.
    pub fn new() -> Self {
        Self {
            base_ms: AtomicU64::new(0),
            sample_rate: AtomicU32::new(44_100),
            paused: AtomicBool::new(false),
            volume: AtomicU32::new(1.0f32.to_bits()),
            ended: AtomicBool::new(false),
        }
    }

    /// Playback offset in milliseconds that the current decode run started from.
    pub fn base_ms(&self) -> u64 {
        self.base_ms.load(Ordering::SeqCst)
    }

    /// Set the offset of the current decode run.
    pub fn set_base_ms(&self, base_ms: u64) {
        self.base_ms.store(base_ms, Ordering::SeqCst);
    }

    /// Sample rate of the current stream, once known.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::SeqCst)
    }

    /// Record the stream sample rate.
    pub fn set_sample_rate(&self, sample_rate: u32) {
        if sample_rate > 0 {
            self.sample_rate.store(sample_rate, Ordering::SeqCst);
        }
    }

    /// Compute the position for a number of frames delivered to the device.
    pub fn position_ms(&self, delivered_frames: u64) -> u64 {
        let rate = u64::from(self.sample_rate().max(1));
        self.base_ms()
            .saturating_add(delivered_frames.saturating_mul(1000) / rate)
    }

    /// Whether playback is paused.
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Set the paused flag.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// Current volume in `0.0..=1.0`.
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::SeqCst))
    }

    /// Set the volume, clamped to `0.0..=1.0`.
    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        self.volume.store(clamped.to_bits(), Ordering::SeqCst);
    }

    /// Whether the current track has already been reported as ended.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Mark the current track as ended (or reset the flag for a new track).
    pub fn set_ended(&self, ended: bool) {
        self.ended.store(ended, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_is_base_plus_delivered_frames() {
        let state = PlaybackState::new();
        state.set_sample_rate(44_100);
        assert_eq!(state.position_ms(0), 0);

        // One second of 44.1 kHz audio.
        assert_eq!(state.position_ms(44_100), 1000);

        state.set_base_ms(30_000);
        assert_eq!(state.position_ms(44_100), 31_000);
    }

    #[test]
    fn volume_is_clamped() {
        let state = PlaybackState::new();
        state.set_volume(0.25);
        assert!((state.volume() - 0.25).abs() < f32::EPSILON);

        state.set_volume(4.0);
        assert!((state.volume() - 1.0).abs() < f32::EPSILON);

        state.set_volume(-1.0);
        assert!(state.volume() < f32::EPSILON);
    }

    #[test]
    fn sample_rate_ignores_zero() {
        let state = PlaybackState::new();
        state.set_sample_rate(48_000);
        state.set_sample_rate(0);
        assert_eq!(state.sample_rate(), 48_000);
    }
}
