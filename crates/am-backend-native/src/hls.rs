//! HLS (`.m3u8`) manifest parsing.
//!
//! Apple Music streams are delivered as fragmented MP4 over HLS. This module
//! parses the subset of RFC 8216 that the playback pipeline needs: master
//! playlists with variants, media playlists with segments, `EXT-X-MAP`
//! initialisation sections, `EXT-X-KEY` (including the key-inheritance rules),
//! byte ranges, and `EXT-X-ENDLIST`.
//!
//! Everything here is pure and synchronous so it can be unit tested against
//! fixtures without a network.

use crate::error::{NativeError, Result};
use url::Url;

/// A parsed playlist: either a master playlist or a media playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playlist {
    /// A master playlist listing variant streams.
    Master(MasterPlaylist),
    /// A media playlist listing playable segments.
    Media(MediaPlaylist),
}

impl Playlist {
    /// Parse playlist text, resolving every relative URI against `base`.
    ///
    /// `base` is the URL the playlist was fetched from, which RFC 8216 uses as
    /// the base for relative segment and key URIs.
    pub fn parse(text: &str, base: &Url) -> Result<Self> {
        if !text.trim_start().starts_with("#EXTM3U") {
            return Err(NativeError::Manifest(
                "missing #EXTM3U header".to_string(),
            ));
        }

        let is_master = text
            .lines()
            .any(|line| line.trim_start().starts_with("#EXT-X-STREAM-INF:"));

        if is_master {
            parse_master(text, base).map(Playlist::Master)
        } else {
            parse_media(text, base).map(Playlist::Media)
        }
    }
}

/// A variant (rendition) advertised by a master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterPlaylist {
    /// Variants in declaration order.
    pub variants: Vec<Variant>,
}

impl MasterPlaylist {
    /// Select the highest-bandwidth variant, which is what a native player wants
    /// when Apple serves 256 kbps AAC as its ceiling.
    ///
    /// Variants without a `BANDWIDTH` attribute sort last.
    pub fn best_variant(&self) -> Option<&Variant> {
        self.variants
            .iter()
            .max_by_key(|variant| variant.bandwidth.unwrap_or(0))
    }
}

/// A single stream variant from a master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// Media playlist URL for this variant.
    pub uri: Url,
    /// Peak bitrate in bits per second, from `BANDWIDTH`.
    pub bandwidth: Option<u64>,
    /// Comma-separated codec list, from `CODECS`, if present.
    pub codecs: Option<String>,
}

/// A media playlist: the ordered segment list for one variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPlaylist {
    /// Segments in playback order.
    pub segments: Vec<Segment>,
    /// `EXT-X-TARGETDURATION` in milliseconds, when declared.
    pub target_duration_ms: Option<u64>,
    /// Whether `EXT-X-ENDLIST` was present (a complete, non-live playlist).
    pub end_list: bool,
    /// Sum of all segment durations, in milliseconds.
    pub total_duration_ms: u64,
}

impl MediaPlaylist {
    /// Index of the segment containing `position_ms`.
    ///
    /// Positions at or past the end clamp to the final segment; an empty playlist
    /// has no index.
    pub fn segment_index_at(&self, position_ms: u64) -> Option<usize> {
        if self.segments.is_empty() {
            return None;
        }
        let mut elapsed = 0u64;
        for (index, segment) in self.segments.iter().enumerate() {
            elapsed = elapsed.saturating_add(segment.duration_ms);
            if position_ms < elapsed {
                return Some(index);
            }
        }
        Some(self.segments.len() - 1)
    }

    /// Whether every segment from `start_index` onward can be decrypted here.
    pub fn is_playable_from(&self, start_index: usize) -> bool {
        self.segments
            .iter()
            .skip(start_index)
            .all(Segment::is_playable)
    }

    /// DRM systems protecting segments from `start_index` onward, sorted and deduplicated.
    pub fn drm_systems_from(&self, start_index: usize) -> Vec<String> {
        let systems: std::collections::BTreeSet<String> = self
            .segments
            .iter()
            .skip(start_index)
            .flat_map(Segment::drm_systems)
            .collect();
        systems.into_iter().collect()
    }

    /// Time offset of `index` from the start of the playlist, in milliseconds.
    pub fn segment_start_ms(&self, index: usize) -> u64 {
        self.segments
            .iter()
            .take(index)
            .map(|segment| segment.duration_ms)
            .sum()
    }
}

/// A single media segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Segment URL, already resolved against the playlist URL.
    pub uri: Url,
    /// Declared duration in milliseconds (`EXTINF`).
    pub duration_ms: u64,
    /// Media sequence number (`EXT-X-MEDIA-SEQUENCE` plus position).
    pub sequence: u64,
    /// Sub-range of `uri` to fetch (`EXT-X-BYTERANGE`).
    pub byte_range: Option<ByteRange>,
    /// Every `EXT-X-KEY` in effect for this segment, one per key format.
    ///
    /// A segment may carry several keys: for example an `AES-128` key with the
    /// default identity format *and* a `SAMPLE-AES` key for a DRM system. Keeping
    /// them all is what makes it possible to play the former and explain why the
    /// latter cannot be played.
    pub keys: Vec<Key>,
    /// Initialisation section required before this segment (`EXT-X-MAP`).
    pub init: Option<InitSection>,
}

impl Segment {
    /// The key this crate can decrypt with, if the segment has one.
    pub fn playable_key(&self) -> Option<&Key> {
        self.keys.iter().find(|key| key.is_playable())
    }

    /// Whether the segment can be played without a CDM.
    pub fn is_playable(&self) -> bool {
        self.keys.is_empty() || self.playable_key().is_some()
    }

    /// Names of the DRM systems protecting this segment.
    pub fn drm_systems(&self) -> Vec<String> {
        self.keys
            .iter()
            .filter(|key| !key.is_playable())
            .map(Key::drm_system)
            .collect()
    }
}

/// A byte sub-range of a resource: `length@offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByteRange {
    /// Byte offset of the range start.
    pub offset: u64,
    /// Length of the range in bytes.
    pub length: u64,
}

impl ByteRange {
    /// End of the range, inclusive, as required by an HTTP `Range` header.
    pub fn end_inclusive(&self) -> u64 {
        self.offset.saturating_add(self.length.max(1)).saturating_sub(1)
    }
}

/// Encryption declared by `EXT-X-KEY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// Encryption method.
    pub method: EncryptionMethod,
    /// Key resource URL, present for `AES-128`.
    pub uri: Option<Url>,
    /// Explicit initialisation vector, when the playlist provides one.
    pub iv: Option<[u8; 16]>,
    /// `KEYFORMAT` attribute: which key system this key belongs to.
    ///
    /// Absent means the default `identity` format, i.e. a plain key resource.
    /// DRM systems register their own values: FairPlay uses
    /// `com.apple.streamingkeydelivery`, Widevine its UUID, and PlayReady
    /// `com.microsoft.playready`.
    pub keyformat: Option<String>,
}

impl Key {
    /// Whether this crate can decrypt with this key.
    ///
    /// `METHOD=NONE` is always usable, `AES-128` only for the identity key
    /// format, and anything else is a DRM key: decryption then depends on a
    /// content decryption module, which no pure-Rust implementation provides.
    pub fn is_playable(&self) -> bool {
        match &self.method {
            EncryptionMethod::None => true,
            EncryptionMethod::Aes128 => self
                .keyformat
                .as_deref()
                .is_none_or(|format| format.eq_ignore_ascii_case("identity")),
            EncryptionMethod::Unsupported(_) => false,
        }
    }

    /// Human-readable name of the key system protecting this segment.
    pub fn drm_system(&self) -> String {
        match self.keyformat.as_deref() {
            Some("com.apple.streamingkeydelivery") => "FairPlay Streaming".to_string(),
            Some("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed") => "Widevine".to_string(),
            Some("com.microsoft.playready") => "PlayReady".to_string(),
            Some(other) => other.to_string(),
            None => match &self.method {
                EncryptionMethod::Unsupported(method) => method.clone(),
                _ => "an unsupported key format".to_string(),
            },
        }
    }
}

/// Encryption methods this crate understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncryptionMethod {
    /// `METHOD=NONE`: the segment is not encrypted.
    None,
    /// `METHOD=AES-128`: segment encrypted with AES-128-CBC and PKCS#7 padding.
    Aes128,
    /// A method this crate cannot handle, such as `SAMPLE-AES` used by DRM systems.
    Unsupported(String),
}

/// `EXT-X-MAP` initialisation section (the `ftyp`/`moov` box needed before
/// decoding fragmented MP4 segments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitSection {
    /// URL of the initialisation section.
    pub uri: Url,
    /// Sub-range to load, when the init section shares a resource.
    pub byte_range: Option<ByteRange>,
}

fn parse_master(text: &str, base: &Url) -> Result<MasterPlaylist> {
    let mut variants = Vec::new();
    let mut pending: Option<Variant> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attributes
                .split(',')
                .find_map(|pair| pair.strip_prefix("BANDWIDTH="))
                .and_then(|value| value.trim().parse().ok());
            let codecs = attributes
                .split(',')
                .find_map(|pair| pair.strip_prefix("CODECS="))
                .map(|value| value.trim().trim_matches('"').to_string());

            pending = Some(Variant {
                // Filled in by the next URI line.
                uri: base.clone(),
                bandwidth,
                codecs,
            });
        } else if line.starts_with('#') {
            continue;
        } else if let Some(mut variant) = pending.take() {
            variant.uri = resolve(base, line)?;
            variants.push(variant);
        }
    }

    if variants.is_empty() {
        return Err(NativeError::Manifest(
            "master playlist contains no variants".to_string(),
        ));
    }

    Ok(MasterPlaylist { variants })
}

fn parse_media(text: &str, base: &Url) -> Result<MediaPlaylist> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut target_duration_ms = None;
    let mut end_list = false;
    let mut sequence = 0u64;
    let mut key_state = KeyState::default();
    let mut current_init: Option<InitSection> = None;

    // `EXTINF` duration of the segment whose URI has not been seen yet.
    let mut pending_duration_ms: Option<u64> = None;
    let mut pending_range: Option<ByteRange> = None;
    // Tracks the end of the previous byte range per resource, for ranges that
    // omit an explicit offset.
    let mut last_range_end: Option<(Url, u64)> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(attributes) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration_ms = attributes
                .trim()
                .parse::<f64>()
                .ok()
                .map(|seconds| (seconds * 1000.0).round() as u64);
        } else if let Some(attributes) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = attributes.trim().parse().unwrap_or(0);
        } else if let Some(attributes) = line.strip_prefix("#EXTINF:") {
            let seconds = attributes
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .parse::<f64>()
                .map_err(|_| {
                    NativeError::Manifest(format!("unparseable EXTINF duration '{attributes}'"))
                })?;
            pending_duration_ms = Some((seconds.max(0.0) * 1000.0).round() as u64);
        } else if let Some(attributes) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_range = Some(parse_byte_range(attributes.trim(), None)?);
        } else if let Some(attributes) = line.strip_prefix("#EXT-X-MAP:") {
            let map = parse_attributes(attributes);
            let uri = map
                .get("URI")
                .ok_or_else(|| NativeError::Manifest("EXT-X-MAP without URI".to_string()))?;
            let byte_range = match map.get("BYTERANGE") {
                Some(range) => Some(parse_byte_range(range, Some(0))?),
                None => None,
            };
            current_init = Some(InitSection {
                uri: resolve(base, uri)?,
                byte_range,
            });
        } else if let Some(attributes) = line.strip_prefix("#EXT-X-KEY:") {
            key_state.apply(parse_key(attributes, base)?);
        } else if line.starts_with("#EXT-X-ENDLIST") {
            end_list = true;
        } else if line.starts_with('#') {
            continue;
        } else {
            let uri = resolve(base, line)?;
            let duration_ms = pending_duration_ms.take().ok_or_else(|| {
                NativeError::Manifest(format!("segment '{line}' has no preceding EXTINF"))
            })?;

            let byte_range = match pending_range.take() {
                Some(range) => {
                    let offset = match range.offset {
                        0 => match &last_range_end {
                            Some((last_uri, end)) if *last_uri == uri => *end,
                            _ => 0,
                        },
                        explicit => explicit,
                    };
                    last_range_end = Some((uri.clone(), offset.saturating_add(range.length)));
                    Some(ByteRange {
                        offset,
                        length: range.length,
                    })
                }
                None => None,
            };

            segments.push(Segment {
                uri,
                duration_ms,
                sequence,
                byte_range,
                keys: key_state.keys(),
                init: current_init.clone(),
            });
            sequence = sequence.saturating_add(1);
        }
    }

    if segments.is_empty() {
        return Err(NativeError::Manifest(
            "media playlist contains no segments".to_string(),
        ));
    }

    let total_duration_ms = segments.iter().map(|segment| segment.duration_ms).sum();

    Ok(MediaPlaylist {
        segments,
        target_duration_ms,
        end_list,
        total_duration_ms,
    })
}

fn parse_key(attributes: &str, base: &Url) -> Result<Key> {
    let map = parse_attributes(attributes);
    let method = match map.get("METHOD").map(String::as_str) {
        // METHOD is required by RFC 8216. Assuming "unencrypted" here would feed
        // ciphertext to the decoder, so an incomplete key line is rejected.
        None => {
            return Err(NativeError::Manifest(format!(
                "EXT-X-KEY without METHOD in '{attributes}'"
            )));
        }
        Some("NONE") => EncryptionMethod::None,
        Some("AES-128") => EncryptionMethod::Aes128,
        Some(other) => EncryptionMethod::Unsupported(other.to_string()),
    };

    let uri = match map.get("URI") {
        Some(uri) => Some(resolve(base, uri)?),
        None => None,
    };

    let iv = match map.get("IV") {
        Some(raw) => Some(parse_iv(raw)?),
        None => None,
    };

    Ok(Key {
        method,
        uri,
        iv,
        keyformat: map.get("KEYFORMAT").cloned(),
    })
}

/// Keys in effect, tracked per `KEYFORMAT` as RFC 8216 requires.
///
/// A new key replaces the previous key *of the same format* only, so a stream may
/// advertise both a playable `AES-128` key and a DRM key for the same segment.
#[derive(Debug, Default)]
struct KeyState {
    by_format: Vec<(Option<String>, Key)>,
}

impl KeyState {
    fn apply(&mut self, key: Key) {
        if matches!(key.method, EncryptionMethod::None) {
            match &key.keyformat {
                Some(format) => self
                    .by_format
                    .retain(|(existing, _)| existing.as_deref() != Some(format.as_str())),
                // `METHOD=NONE` without a format clears every key in effect.
                None => self.by_format.clear(),
            }
            return;
        }

        let format = key.keyformat.clone();
        match self
            .by_format
            .iter_mut()
            .find(|(existing, _)| *existing == format)
        {
            Some(slot) => slot.1 = key,
            None => self.by_format.push((format, key)),
        }
    }

    fn keys(&self) -> Vec<Key> {
        self.by_format.iter().map(|(_, key)| key.clone()).collect()
    }
}

fn parse_iv(raw: &str) -> Result<[u8; 16]> {
    let hex = raw
        .trim()
        .strip_prefix("0x")
        .or_else(|| raw.trim().strip_prefix("0X"))
        .ok_or_else(|| NativeError::Manifest(format!("IV '{raw}' is not 0x-prefixed hex")))?;

    if hex.len() > 32 {
        return Err(NativeError::Manifest(format!(
            "IV '{raw}' is longer than 128 bits"
        )));
    }

    // Short IVs are left-padded with zeroes to 128 bits, per RFC 8216.
    let padded = format!("{hex:0>32}");
    let mut iv = [0u8; 16];
    for (index, byte) in iv.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&padded[index * 2..index * 2 + 2], 16)
            .map_err(|_| NativeError::Manifest(format!("IV '{raw}' is not valid hex")))?;
    }
    Ok(iv)
}

/// Parse `length[@offset]`. When the offset is omitted it is reported as `0`,
/// and the caller substitutes the running range position.
fn parse_byte_range(raw: &str, _hint: Option<u64>) -> Result<ByteRange> {
    let (length, offset) = match raw.split_once('@') {
        Some((length, offset)) => (
            length.trim(),
            offset
                .trim()
                .parse::<u64>()
                .map_err(|_| NativeError::Manifest(format!("invalid byte range offset in '{raw}'")))?,
        ),
        None => (raw.trim(), 0),
    };

    let length = length
        .parse::<u64>()
        .map_err(|_| NativeError::Manifest(format!("invalid byte range length in '{raw}'")))?;

    Ok(ByteRange { offset, length })
}

/// Split an HLS attribute list (`KEY=VALUE,KEY="VALUE"`) into a map.
///
/// Quoted values are unquoted; commas inside quotes are preserved.
fn parse_attributes(input: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let mut key = String::new();
    let mut value = String::new();
    let mut in_quotes = false;
    let mut reading_value = false;

    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '=' if !in_quotes && !reading_value => {
                reading_value = true;
            }
            ',' if !in_quotes => {
                if reading_value && !key.is_empty() {
                    map.insert(
                        key.trim().to_ascii_uppercase(),
                        value.trim().trim_matches('"').to_string(),
                    );
                }
                key.clear();
                value.clear();
                reading_value = false;
            }
            other => {
                if reading_value {
                    value.push(other);
                } else {
                    key.push(other);
                }
            }
        }
    }

    if reading_value && !key.is_empty() {
        map.insert(
            key.trim().to_ascii_uppercase(),
            value.trim().trim_matches('"').to_string(),
        );
    }

    map
}

fn resolve(base: &Url, reference: &str) -> Result<Url> {
    base.join(reference).map_err(|err| NativeError::Url {
        value: reference.to_string(),
        reason: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://audio.example.test/hls/playlist.m3u8").unwrap()
    }

    const MEDIA: &str = "\
#EXTM3U
#EXT-X-VERSION:6
#EXT-X-TARGETDURATION:10
#EXT-X-MEDIA-SEQUENCE:7
#EXT-X-MAP:URI=\"init.mp4\"
#EXTINF:9.6,
seg0.m4s
#EXTINF:10.0,
seg1.m4s
#EXTINF:3.4,
seg2.m4s
#EXT-X-ENDLIST
";

    #[test]
    fn parses_media_playlist() {
        let Playlist::Media(media) = Playlist::parse(MEDIA, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        assert_eq!(media.segments.len(), 3);
        assert!(media.end_list);
        assert_eq!(media.target_duration_ms, Some(10_000));
        assert_eq!(media.total_duration_ms, 23_000);

        assert_eq!(media.segments[0].sequence, 7);
        assert_eq!(media.segments[2].sequence, 9);
        assert_eq!(
            media.segments[1].uri.as_str(),
            "https://audio.example.test/hls/seg1.m4s"
        );

        let init = media.segments[0].init.as_ref().unwrap();
        assert_eq!(init.uri.as_str(), "https://audio.example.test/hls/init.mp4");
        assert!(init.byte_range.is_none());
    }

    #[test]
    fn maps_positions_to_segments() {
        let Playlist::Media(media) = Playlist::parse(MEDIA, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        assert_eq!(media.segment_index_at(0), Some(0));
        assert_eq!(media.segment_index_at(9_599), Some(0));
        assert_eq!(media.segment_index_at(9_600), Some(1));
        assert_eq!(media.segment_index_at(19_600), Some(2));
        assert_eq!(media.segment_index_at(999_000), Some(2));
        assert_eq!(media.segment_start_ms(2), 19_600);
    }

    #[test]
    fn inherits_aes_key_and_resets_on_none() {
        let text = "\
#EXTM3U
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x0102030405060708090A0B0C0D0E0F10
#EXTINF:4.0,
a.m4s
#EXTINF:4.0,
b.m4s
#EXT-X-KEY:METHOD=NONE
#EXTINF:4.0,
c.m4s
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        let key = media.segments[0].playable_key().unwrap();
        assert_eq!(key.method, EncryptionMethod::Aes128);
        assert!(key.is_playable());
        assert_eq!(key.uri.as_ref().unwrap().as_str(), "https://audio.example.test/hls/key.bin");
        assert_eq!(
            key.iv.unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );

        // The key applies to every following segment until it is replaced.
        assert_eq!(media.segments[1].keys, media.segments[0].keys);

        // METHOD=NONE without a KEYFORMAT clears every key in effect.
        assert!(media.segments[2].keys.is_empty());
        assert!(media.segments[2].is_playable());
        assert!(media.is_playable_from(0));
    }

    #[test]
    fn recognises_fairplay_protection() {
        let text = "\
#EXTM3U
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key-id\",KEYFORMAT=\"com.apple.streamingkeydelivery\",KEYFORMATVERSIONS=\"1\"
#EXTINF:4.0,
a.m4s
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        let segment = &media.segments[0];
        assert_eq!(segment.keys.len(), 1);
        assert!(!segment.is_playable());
        assert!(segment.playable_key().is_none());
        assert_eq!(segment.drm_systems(), vec!["FairPlay Streaming".to_string()]);
        assert!(!media.is_playable_from(0));
        assert_eq!(media.drm_systems_from(0), vec!["FairPlay Streaming".to_string()]);
    }

    #[test]
    fn recognises_widevine_protection() {
        let text = "\
#EXTM3U
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"data:text/plain;base64,AAA\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"
#EXTINF:4.0,
a.m4s
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };
        assert_eq!(
            media.drm_systems_from(0),
            vec!["Widevine".to_string()],
            "Widevine keys are recognised by their UUID key format"
        );
    }

    #[test]
    fn keeps_drm_and_plain_keys_side_by_side() {
        // A stream may ship an AES-128 fallback and a DRM key for the same segments.
        let text = "\
#EXTM3U
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key-id\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",KEYFORMAT=\"identity\"
#EXTINF:4.0,
a.m4s
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        let segment = &media.segments[0];
        assert_eq!(segment.keys.len(), 2, "both key formats are retained");
        assert!(segment.is_playable(), "the AES-128 key makes it playable");
        assert_eq!(segment.playable_key().unwrap().method, EncryptionMethod::Aes128);
        assert_eq!(media.drm_systems_from(0), vec!["FairPlay Streaming".to_string()]);
    }

    #[test]
    fn replacing_a_key_only_affects_its_own_format() {
        let text = "\
#EXTM3U
#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key-id\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"
#EXTINF:4.0,
a.m4s
#EXT-X-KEY:METHOD=NONE,KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXTINF:4.0,
b.m4s
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        assert_eq!(media.segments[0].keys.len(), 2);
        assert_eq!(
            media.segments[1].keys.len(),
            1,
            "only the FairPlay key was removed"
        );
        assert!(media.segments[1].is_playable());
    }

    #[test]
    fn key_without_method_is_rejected() {
        let text = "\
#EXTM3U
#EXT-X-KEY:URI=\"key.bin\"
#EXTINF:4.0,
a.m4s
";
        let err = Playlist::parse(text, &base()).unwrap_err();
        assert!(
            err.to_string().contains("without METHOD"),
            "an incomplete key line must not be treated as unencrypted: {err}"
        );
    }

    #[test]
    fn pads_short_iv_on_the_left() {
        let iv = parse_iv("0xABCD").unwrap();
        let mut expected = [0u8; 16];
        expected[14] = 0xAB;
        expected[15] = 0xCD;
        assert_eq!(iv, expected);
    }

    #[test]
    fn resolves_implicit_byte_range_offsets() {
        let text = "\
#EXTM3U
#EXTINF:4.0,
#EXT-X-BYTERANGE:1000@0
media.ts
#EXTINF:4.0,
#EXT-X-BYTERANGE:500
media.ts
#EXTINF:4.0,
media.ts
";
        let Playlist::Media(media) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a media playlist");
        };

        assert_eq!(
            media.segments[0].byte_range,
            Some(ByteRange {
                offset: 0,
                length: 1000
            })
        );
        assert_eq!(
            media.segments[1].byte_range,
            Some(ByteRange {
                offset: 1000,
                length: 500
            })
        );
        assert_eq!(media.segments[2].byte_range, None);
    }

    #[test]
    fn parses_master_playlist_and_picks_highest_bandwidth() {
        let text = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.2\"
low/playlist.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=256000,CODECS=\"mp4a.40.2\"
high/playlist.m3u8
";
        let Playlist::Master(master) = Playlist::parse(text, &base()).unwrap() else {
            panic!("expected a master playlist");
        };

        assert_eq!(master.variants.len(), 2);
        let best = master.best_variant().unwrap();
        assert_eq!(best.bandwidth, Some(256_000));
        assert_eq!(best.codecs.as_deref(), Some("mp4a.40.2"));
        assert_eq!(
            best.uri.as_str(),
            "https://audio.example.test/hls/high/playlist.m3u8"
        );
    }

    #[test]
    fn rejects_malformed_playlists() {
        assert!(Playlist::parse("nope", &base()).is_err());
        assert!(Playlist::parse("#EXTM3U\n#EXTINF:4.0,\n", &base()).is_err());
        assert!(Playlist::parse("#EXTM3U\nseg.m4s\n", &base()).is_err());
        assert!(Playlist::parse("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n", &base()).is_err());
    }

    #[test]
    fn parses_attribute_lists_with_quoted_commas() {
        let map = parse_attributes("METHOD=AES-128,URI=\"https://a.test/k?x=1,2\",IV=0x00");
        assert_eq!(map.get("METHOD").unwrap(), "AES-128");
        assert_eq!(map.get("URI").unwrap(), "https://a.test/k?x=1,2");
        assert_eq!(map.get("IV").unwrap(), "0x00");
    }
}
