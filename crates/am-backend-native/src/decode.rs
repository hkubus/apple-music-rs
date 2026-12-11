//! Pure-Rust demuxing and decoding via `symphonia`.
//!
//! Bytes in, interleaved `f32` PCM out. The decoder never touches the network or
//! the audio device, so it can be exercised on its own against fixtures.

use crate::error::{NativeError, Result};
use symphonia::core::audio::AudioSpec;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions, AudioCodecParameters};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use symphonia::default::codecs::{AacDecoder, AlacDecoder, MpaDecoder, PcmDecoder};
use symphonia::default::formats::{AdtsReader, IsoMp4Reader, MpaReader, WavReader};
use tracing::{debug, warn};

/// One decoded block of interleaved `f32` samples.
#[derive(Debug, Clone)]
pub struct PcmChunk {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Interleaved samples, `channels` values per frame.
    pub samples: Vec<f32>,
}

impl PcmChunk {
    /// Number of audio frames in this chunk.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    /// Duration of this chunk in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        let rate = u64::from(self.sample_rate.max(1));
        self.frames() as u64 * 1000 / rate
    }
}

/// A probed audio stream that yields PCM chunks.
pub struct MediaDecoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    sample_rate: u32,
    time_base: Option<symphonia::core::units::TimeBase>,
    spec: Option<AudioSpec>,
}

impl MediaDecoder {
    /// Probe `source` and prepare its default audio track for decoding.
    ///
    /// `hint_extension` (such as `"m4a"`) helps the probe pick a container.
    pub fn open(source: Box<dyn MediaSource>, hint_extension: Option<&str>) -> Result<Self> {
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());

        let mut hint = Hint::new();
        if let Some(extension) = hint_extension {
            hint.with_extension(extension);
        }

        let reader = build_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|err| {
                NativeError::Decode(format!("could not identify the audio container: {err}"))
            })?;

        let (track_id, params, time_base) = {
            let track = reader
                .default_track(TrackType::Audio)
                .ok_or_else(|| NativeError::Decode("stream has no audio track".to_string()))?;

            let params = match &track.codec_params {
                Some(CodecParameters::Audio(params)) => params.clone(),
                _ => {
                    return Err(NativeError::Decode(
                        "audio track has no codec parameters".to_string(),
                    ));
                }
            };

            (track.id, params, track.time_base)
        };

        let sample_rate = params.sample_rate.unwrap_or(44_100);
        let decoder = build_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|err| {
                NativeError::Decode(format!(
                    "no decoder for codec {}: {err}",
                    codec_name(&params)
                ))
            })?;

        debug!(track_id, codec = %codec_name(&params), "opened audio stream");

        Ok(Self {
            reader,
            decoder,
            track_id,
            sample_rate,
            time_base,
            spec: None,
        })
    }

    /// Stream format, available after the first chunk has been decoded.
    pub fn spec(&self) -> Option<AudioSpec> {
        self.spec.clone()
    }

    /// Fast-forward over compressed packets without running the audio decoder,
    /// leaving ~60 ms of pre-roll for clean MDCT overlap-add.
    ///
    /// Returns the remaining milliseconds to trim from decoded PCM.
    pub fn skip_packets_ms(&mut self, skip_ms: u64) -> Result<u64> {
        const PREROLL_MS: u64 = 60;
        if skip_ms <= PREROLL_MS {
            return Ok(skip_ms);
        }

        let target_ms = skip_ms - PREROLL_MS;
        let mut skipped_units: u64 = 0;

        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(0),
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(0);
                }
                Err(err) => return Err(NativeError::Decode(err.to_string())),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            let dur = packet.dur.get();
            if dur == 0 {
                // Unknown packet duration: fall back to decoding and PCM trimming.
                let _ = self.decoder.decode(&packet);
                let elapsed_ms = self.units_to_ms(skipped_units);
                return Ok(skip_ms.saturating_sub(elapsed_ms));
            }

            let next_units = skipped_units.saturating_add(dur);
            let next_ms = self.units_to_ms(next_units);
            if next_ms >= target_ms {
                // Prime the decoder's MDCT overlap state with this packet.
                let _ = self.decoder.decode(&packet);
                return Ok(skip_ms.saturating_sub(next_ms));
            }

            skipped_units = next_units;
        }
    }

    fn units_to_ms(&self, units: u64) -> u64 {
        if let Some(tb) = self.time_base {
            let numer = u128::from(tb.numer.get());
            let denom = u128::from(tb.denom.get());
            (u128::from(units).saturating_mul(numer).saturating_mul(1000) / denom) as u64
        } else {
            let rate = u64::from(self.sample_rate.max(1));
            units.saturating_mul(1000) / rate
        }
    }

    /// Decode the next chunk, or `Ok(None)` at end of stream.
    pub fn next_chunk(&mut self) -> Result<Option<PcmChunk>> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(SymphoniaError::ResetRequired) => {
                    return Err(NativeError::Decode(
                        "stream layout changed mid-track; restarting is required".to_string(),
                    ));
                }
                Err(err) => return Err(NativeError::Decode(err.to_string())),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            let buffer = match self.decoder.decode(&packet) {
                Ok(buffer) => buffer,
                // A single bad frame should not kill playback; drop it and continue.
                Err(SymphoniaError::DecodeError(message)) => {
                    warn!(error = %message, "dropping undecodable audio packet");
                    continue;
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(err) => return Err(NativeError::Decode(err.to_string())),
            };

            let frames = buffer.frames();
            if frames == 0 {
                continue;
            }

            let spec = buffer.spec().clone();
            let channels = spec.channels().count().max(1) as u16;
            let sample_rate = spec.rate();

            let mut samples = Vec::with_capacity(frames * usize::from(channels));
            buffer.copy_to_vec_interleaved::<f32>(&mut samples);

            if samples.is_empty() {
                continue;
            }

            self.spec = Some(spec);

            return Ok(Some(PcmChunk {
                sample_rate,
                channels,
                samples,
            }));
        }
    }

    /// Seek the underlying container to `position_ms`.
    ///
    /// Only meaningful for seekable sources (a local file or a fully buffered
    /// container). HLS playback seeks by restarting at a segment boundary instead.
    pub fn seek_ms(&mut self, position_ms: u64) -> Result<()> {
        let time = Time::try_from_secs_f64(position_ms as f64 / 1000.0).ok_or_else(|| {
            NativeError::Decode(format!("{position_ms} ms is not a representable seek target"))
        })?;

        self.reader
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|err| NativeError::Decode(format!("seek failed: {err}")))?;

        self.decoder.reset();
        Ok(())
    }
}

fn build_probe() -> Probe {
    let mut probe = Probe::new();
    probe.register_format::<IsoMp4Reader>();
    probe.register_format::<AdtsReader>();
    probe.register_format::<MpaReader>();
    probe.register_format::<WavReader>();
    probe
}

fn build_codecs() -> CodecRegistry {
    let mut registry = CodecRegistry::new();
    registry.register_audio_decoder::<AacDecoder>();
    registry.register_audio_decoder::<AlacDecoder>();
    registry.register_audio_decoder::<MpaDecoder>();
    registry.register_audio_decoder::<PcmDecoder>();
    registry
}

fn codec_name(params: &AudioCodecParameters) -> String {
    format!("{:?}", params.codec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hls")
            .join(name);
        std::fs::read(path).expect("fixture is readable")
    }

    /// Build `init.mp4` + all segments from the fMP4 fixture, as a player would.
    fn fragmented_mp4() -> Vec<u8> {
        let manifest = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hls/index.m3u8"),
        )
        .unwrap();
        let url = url::Url::parse("file:///fixture/index.m3u8").unwrap();
        let crate::hls::Playlist::Media(media) = crate::hls::Playlist::parse(&manifest, &url).unwrap()
        else {
            panic!("fixture is a media playlist");
        };

        let raw = fixture("media.mp4");
        let mut out = Vec::new();
        for segment in &media.segments {
            if let Some(init) = &segment.init {
                let range = init.byte_range.unwrap();
                out.extend_from_slice(
                    &raw[range.offset as usize..(range.offset + range.length) as usize],
                );
            }
            if let Some(range) = segment.byte_range {
                out.extend_from_slice(
                    &raw[range.offset as usize..(range.offset + range.length) as usize],
                );
            }
        }
        out
    }

    #[test]
    fn decodes_aac_fragmented_mp4_to_pcm() {
        let bytes = fragmented_mp4();
        assert!(bytes.len() > 10_000);

        let source = Box::new(Cursor::new(bytes));
        let mut decoder = MediaDecoder::open(source, Some("m4a")).unwrap();

        let mut total_frames = 0usize;
        let mut sample_rate = 0u32;
        let mut channels = 0u16;
        let mut peak = 0.0f32;

        while let Some(chunk) = decoder.next_chunk().unwrap() {
            sample_rate = chunk.sample_rate;
            channels = chunk.channels;
            total_frames += chunk.frames();
            peak = peak.max(
                chunk
                    .samples
                    .iter()
                    .fold(0.0f32, |acc, sample| acc.max(sample.abs())),
            );
        }

        assert_eq!(sample_rate, 44_100, "fixture is 44.1 kHz");
        assert_eq!(channels, 1, "fixture is mono");
        assert!(
            (total_frames as f64 - 88_200.0).abs() < 4_410.0,
            "expected ~2 s of audio, decoded {total_frames} frames"
        );
        assert!(peak > 0.1, "decoded audio should not be silent, peak {peak}");
    }

    #[test]
    fn seeks_within_a_buffered_stream() {
        let source = Box::new(Cursor::new(fragmented_mp4()));
        let mut decoder = MediaDecoder::open(source, Some("m4a")).unwrap();

        decoder.next_chunk().unwrap().unwrap();
        decoder.seek_ms(1_000).unwrap();

        let chunk = decoder.next_chunk().unwrap().unwrap();
        assert_eq!(chunk.sample_rate, 44_100);
        assert!(chunk.frames() > 0);
    }

    #[test]
    fn rejects_unknown_containers() {
        let source = Box::new(Cursor::new(vec![0u8; 512]));
        match MediaDecoder::open(source, None) {
            Ok(_) => panic!("garbage bytes must not decode"),
            Err(err) => assert!(matches!(err, NativeError::Decode(_))),
        }
    }

    #[test]
    fn chunk_math() {
        let chunk = PcmChunk {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0; 88_200],
        };
        assert_eq!(chunk.frames(), 44_100);
        assert_eq!(chunk.duration_ms(), 1000);
    }
}
