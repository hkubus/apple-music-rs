//! Audio output sinks.
//!
//! [`AudioSink`] is the boundary between decoded PCM and the sound card. Two
//! implementations ship: [`RecordingSink`] for tests and headless/CI runs, and
//! `CpalSink`, which streams to PipeWire (through its ALSA/JACK compatibility) or
//! to ALSA directly via `cpal`.

use crate::cancel::CancelToken;
use crate::error::{NativeError, Result};
use crate::pcm::PcmQueue;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

/// Stream format handed to the device for the current track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SinkFormat {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
}

impl SinkFormat {
    /// Create a format.
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate,
            channels: channels.max(1),
        }
    }

    /// Frames per second of realtime audio.
    pub fn frames_per_second(&self) -> u64 {
        u64::from(self.sample_rate.max(1))
    }
}

/// Receives decoded interleaved `f32` PCM for output.
pub trait AudioSink: Send + Sync {
    /// Prepare the device for `format`, replacing any previous stream.
    fn configure(&self, format: SinkFormat) -> Result<()>;

    /// Write `samples`, blocking for space and honouring `cancel`.
    fn push_blocking(&self, samples: &[f32], cancel: &CancelToken) -> Result<()>;

    /// Frames delivered to the device since the last [`AudioSink::flush`].
    fn delivered_frames(&self) -> u64;

    /// Frames accepted but not yet delivered.
    fn buffered_frames(&self) -> u64;

    /// Pause or resume output without discarding buffered audio.
    fn set_paused(&self, paused: bool);

    /// Scale output by `volume` (`0.0..=1.0`).
    fn set_volume(&self, volume: f32);

    /// Discard buffered audio and reset delivery counters.
    fn flush(&self);

    /// Note that no further audio will be written for this track.
    fn mark_end(&self);

    /// Whether everything written has been delivered.
    fn is_drained(&self) -> bool;

    /// Release the device.
    fn close(&self);
}

/// In-memory sink that consumes samples immediately.
///
/// Used by tests and headless runs: it exercises the whole pipeline without a
/// sound card, and keeps the first samples for inspection.
#[derive(Debug)]
pub struct RecordingSink {
    queue: PcmQueue,
    format: Mutex<Option<SinkFormat>>,
    volume: AtomicU32,
    paused: AtomicBool,
    ended: AtomicBool,
    delivered: AtomicU64,
    captured: Mutex<Vec<f32>>,
    capture_limit: usize,
}

impl Default for RecordingSink {
    fn default() -> Self {
        Self::new(4_096)
    }
}

impl RecordingSink {
    /// Create a sink that keeps at most `capture_limit` samples for assertions.
    pub fn new(capture_limit: usize) -> Self {
        Self {
            queue: PcmQueue::with_capacity(64 * 1024),
            format: Mutex::new(None),
            volume: AtomicU32::new(1.0f32.to_bits()),
            paused: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            delivered: AtomicU64::new(0),
            captured: Mutex::new(Vec::new()),
            capture_limit,
        }
    }

    /// Format configured for the current track, if any.
    pub fn format(&self) -> Option<SinkFormat> {
        *self.format.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Samples retained from the start of the track.
    pub fn captured(&self) -> Vec<f32> {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Volume last requested.
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::SeqCst))
    }

    /// Whether the sink is currently paused.
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    fn channels(&self) -> usize {
        self.format
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .map(|format| usize::from(format.channels.max(1)))
            .unwrap_or(2)
    }

    /// Simulate immediate device consumption: capture a prefix, count every frame.
    fn drain(&self) {
        let channels = self.channels();
        let buffered = self.queue.len();

        self.delivered
            .fetch_add((buffered / channels) as u64, Ordering::SeqCst);

        if self.capture_limit > 0 && buffered > 0 {
            let mut captured = self
                .captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let room = self.capture_limit.saturating_sub(captured.len());
            let take = (buffered.min(room) / channels) * channels;
            if take > 0 {
                let mut scratch = vec![0.0f32; take];
                let filled = self.queue.pop(&mut scratch);
                captured.extend_from_slice(&scratch[..filled]);
            }
        }

        self.queue.clear();
    }
}

impl AudioSink for RecordingSink {
    fn configure(&self, format: SinkFormat) -> Result<()> {
        *self.format.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(format);
        Ok(())
    }

    fn push_blocking(&self, samples: &[f32], cancel: &CancelToken) -> Result<()> {
        if cancel.is_cancelled() {
            return Err(NativeError::Aborted);
        }

        let accepted = self.queue.push(samples);
        if self.paused.load(Ordering::SeqCst) {
            // A paused device holds audio until it is resumed.
            return if accepted == samples.len() {
                Ok(())
            } else {
                Err(NativeError::Output(
                    "recording sink buffer overflow while paused".to_string(),
                ))
            };
        }

        self.drain();
        Ok(())
    }

    fn delivered_frames(&self) -> u64 {
        self.delivered.load(Ordering::SeqCst)
    }

    fn buffered_frames(&self) -> u64 {
        (self.queue.len() / self.channels()) as u64
    }

    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if !paused {
            self.drain();
        }
    }

    fn set_volume(&self, volume: f32) {
        self.volume
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::SeqCst);
    }

    fn flush(&self) {
        self.queue.clear();
        self.delivered.store(0, Ordering::SeqCst);
        self.ended.store(false, Ordering::SeqCst);
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    fn mark_end(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }

    fn is_drained(&self) -> bool {
        self.ended.load(Ordering::SeqCst) && self.queue.is_empty()
    }

    fn close(&self) {
        self.queue.close();
    }
}

#[cfg(feature = "audio-output")]
mod device {
    use super::*;
    use std::sync::Arc;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    /// Output sink backed by a `cpal` stream.
    ///
    /// The stream is opened at the track's own sample rate and channel count. No
    /// resampling is performed: if the device cannot accept the stream's format,
    /// playback fails with an explicit error rather than silently detuning audio.
    pub struct CpalSink {
        queue: Arc<PcmQueue>,
        format: Mutex<Option<SinkFormat>>,
        stream: Mutex<Option<cpal::Stream>>,
        volume: Arc<AtomicU32>,
        paused: Arc<AtomicBool>,
        ended: AtomicBool,
        delivered: Arc<AtomicU64>,
    }

    impl std::fmt::Debug for CpalSink {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("CpalSink").finish_non_exhaustive()
        }
    }

    impl Default for CpalSink {
        fn default() -> Self {
            Self::new()
        }
    }

    impl CpalSink {
        /// Create a sink with no stream open yet.
        pub fn new() -> Self {
            Self {
                queue: Arc::new(PcmQueue::with_capacity(44100 * 2 * 2)),
                format: Mutex::new(None),
                stream: Mutex::new(None),
                volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
                paused: Arc::new(AtomicBool::new(false)),
                ended: AtomicBool::new(false),
                delivered: Arc::new(AtomicU64::new(0)),
            }
        }

        /// Name of the default output device, for logging.
        pub fn device_name(&self) -> Option<String> {
            let host = cpal::default_host();
            let device = host.default_output_device()?;
            Some(device.to_string())
        }
    }

    impl AudioSink for CpalSink {
        fn configure(&self, format: SinkFormat) -> Result<()> {
            // Reuse the live PipeWire/ALSA stream when the sample rate and
            // channel count are unchanged — avoids 150–350 ms of device
            // teardown/startup latency on every seek and track skip.
            {
                let current_format = *self
                    .format
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let has_stream = self
                    .stream
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .is_some();
                if current_format == Some(format) && has_stream {
                    return Ok(());
                }
            }

            // Drop the previous stream before opening a new one.
            *self
                .stream
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;

            let host = cpal::default_host();
            let device = host.default_output_device().ok_or_else(|| {
                NativeError::Output("no default audio output device available".to_string())
            })?;

            let config = cpal::StreamConfig {
                channels: format.channels,
                sample_rate: format.sample_rate,
                buffer_size: cpal::BufferSize::Default,
            };

            let queue = Arc::clone(&self.queue);
            let volume = Arc::clone(&self.volume);
            let paused = Arc::clone(&self.paused);
            let delivered = Arc::clone(&self.delivered);
            let channels = usize::from(format.channels.max(1));

            let stream = device
                .build_output_stream(
                    config,
                    move |output: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                        if paused.load(Ordering::Relaxed) {
                            output.fill(0.0);
                            return;
                        }

                        let taken = queue.try_pop(output).unwrap_or(0);
                        if taken < output.len() {
                            output[taken..].fill(0.0);
                        }

                        let gain = f32::from_bits(volume.load(Ordering::Relaxed));
                        for sample in &mut output[..taken] {
                            *sample *= gain;
                        }

                        delivered.fetch_add((taken / channels) as u64, Ordering::Relaxed);
                    },
                    move |err| {
                        tracing::error!(error = %err, "audio output stream error");
                    },
                    None,
                )
                .map_err(|err| {
                    NativeError::Output(format!(
                        "cannot open {} Hz / {} channel output: {err}",
                        format.sample_rate, format.channels
                    ))
                })?;

            stream
                .play()
                .map_err(|err| NativeError::Output(format!("cannot start output stream: {err}")))?;

            *self
                .stream
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(stream);
            *self
                .format
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(format);
            self.delivered.store(0, Ordering::SeqCst);
            Ok(())
        }

        fn push_blocking(&self, samples: &[f32], cancel: &CancelToken) -> Result<()> {
            self.queue.push_blocking(samples, cancel)
        }

        fn delivered_frames(&self) -> u64 {
            self.delivered.load(Ordering::SeqCst)
        }

        fn buffered_frames(&self) -> u64 {
            let channels = self
                .format
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .map(|format| usize::from(format.channels.max(1)))
                .unwrap_or(2);
            (self.queue.len() / channels) as u64
        }

        fn set_paused(&self, paused: bool) {
            self.paused.store(paused, Ordering::SeqCst);
        }

        fn set_volume(&self, volume: f32) {
            self.volume
                .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::SeqCst);
        }

        fn flush(&self) {
            self.queue.clear();
            self.delivered.store(0, Ordering::SeqCst);
            self.ended.store(false, Ordering::SeqCst);
        }

        fn mark_end(&self) {
            self.ended.store(true, Ordering::SeqCst);
        }

        fn is_drained(&self) -> bool {
            self.ended.load(Ordering::SeqCst) && self.queue.is_empty()
        }

        fn close(&self) {
            self.queue.close();
            *self
                .stream
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
    }
}

#[cfg(feature = "audio-output")]
pub use device::CpalSink;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_sink_delivers_immediately() {
        let sink = RecordingSink::new(8);
        sink.configure(SinkFormat::new(44_100, 2)).unwrap();

        let samples: Vec<f32> = (0..4096).map(|i| (i % 100) as f32 / 100.0).collect();
        sink.push_blocking(&samples, &CancelToken::new()).unwrap();

        assert_eq!(sink.delivered_frames(), 2048);
        assert_eq!(sink.buffered_frames(), 0);
        assert_eq!(sink.captured().len(), 8);
        assert!(sink.captured().iter().any(|sample| *sample > 0.0));
    }

    #[test]
    fn paused_device_keeps_audio() {
        let sink = RecordingSink::new(0);
        sink.configure(SinkFormat::new(44_100, 1)).unwrap();
        sink.set_paused(true);
        sink.push_blocking(&[0.5, 0.5, 0.5, 0.5], &CancelToken::new())
            .unwrap();

        assert_eq!(sink.delivered_frames(), 0);
        assert_eq!(sink.buffered_frames(), 4);

        sink.set_paused(false);
        assert!(!sink.is_paused());
    }

    #[test]
    fn drain_requires_end_marker() {
        let sink = RecordingSink::new(0);
        sink.configure(SinkFormat::new(44_100, 1)).unwrap();
        sink.push_blocking(&[0.0; 16], &CancelToken::new()).unwrap();

        assert!(!sink.is_drained(), "audio was written but the track is not ended");
        sink.mark_end();
        assert!(sink.is_drained());
    }

    #[test]
    fn flush_resets_counters() {
        let sink = RecordingSink::new(0);
        sink.configure(SinkFormat::new(44_100, 2)).unwrap();
        sink.push_blocking(&[0.1; 200], &CancelToken::new()).unwrap();
        sink.mark_end();
        assert_eq!(sink.delivered_frames(), 100);

        sink.flush();
        assert_eq!(sink.delivered_frames(), 0);
        assert!(!sink.is_drained());
        assert!(sink.captured().is_empty());
    }

    #[test]
    fn cancelled_push_is_rejected() {
        let sink = RecordingSink::new(0);
        sink.configure(SinkFormat::new(44_100, 2)).unwrap();
        let token = CancelToken::new();
        token.cancel();
        assert!(sink.push_blocking(&[0.0; 8], &token).is_err());
    }
}
