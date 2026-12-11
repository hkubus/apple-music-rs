//! Minimal fragmented-MP4 (CENC) parsing for sample-encrypted HLS segments.
//!
//! Apple Music delivers audio as fragmented MP4 with `SAMPLE-AES`-style
//! encryption signalled by the `tenc` box (in the init section's
//! `stsd` entry `sinf`) and per-sample IVs in `senc` boxes. This module:
//!
//! * reads the encryption config ([`TencConfig`]) from the init section;
//! * rewrites the init section so a plain demuxer accepts it
//!   ([`unprotect_init`]): the `enca` sample entry becomes `mp4a` and the
//!   `sinf` protection box is dropped, which is sound because the samples are
//!   decrypted through the CDM before the decoder ever sees them;
//! * decrypts a `moof`/`mdat` segment in place ([`decrypt_segment`]) by
//!   handing each sample to the CDM, then zeroes the `senc` IVs so no stale
//!   encryption signalling survives.
//!
//! Only what audio-only Apple-style streams need is implemented: one
//! `moof`/`mdat` pair per segment, 'cenc' or 'cbcs' schemes, per-sample IVs
//! with optional subsample entries. Box walking is generic, so this is a
//! matter of widening the walk, not restructuring.

use crate::cdm;
use crate::error::{CdmError, Result};
use crate::session::WidevineSession;

/// A parsed `tenc` box: everything the decrypt loop needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TencConfig {
    /// 'cenc' or 'cbcs' (from the `schm` box), as a `cdm::encryption_scheme` value.
    pub scheme: u32,
    /// Length of per-sample IVs from `senc` (0 means `default_iv` is constant).
    pub iv_size: usize,
    /// Key id (`default_KID`); the CDM holds the matching key after licensing.
    pub key_id: [u8; 16],
    /// Pattern blocks for 'cbcs'.
    pub crypt_byte_block: u8,
    /// Pattern blocks for 'cbcs'.
    pub skip_byte_block: u8,
    /// Constant IV from `tenc` v1, used when `iv_size` is 0.
    pub default_iv: Option<Vec<u8>>,
}

/// A box: fourcc, the byte range of its *content* (after the header), and
/// the header length itself (8 or 16 bytes for 64-bit sizes).
#[derive(Debug, Clone)]
struct BoxRef {
    kind: [u8; 4],
    header: usize,
    content: std::ops::Range<usize>,
}

const CONTAINERS: [[u8; 4]; 8] = [
    *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"sinf", *b"schi", *b"edts",
];

fn be_u32(buf: &[u8], at: usize) -> Option<u32> {
    buf.get(at..at + 4).map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
}

fn be_u64(buf: &[u8], at: usize) -> Option<u64> {
    buf.get(at..at + 8).map(|bytes| u64::from_be_bytes(bytes.try_into().unwrap()))
}

/// List the boxes in `range` of `buf`, handling 32/64-bit sizes.
fn list_boxes(buf: &[u8], range: std::ops::Range<usize>) -> Result<Vec<BoxRef>> {
    let mut boxes = Vec::new();
    let mut pos = range.start;
    while pos + 8 <= range.end {
        let size32 = be_u32(buf, pos)
            .ok_or_else(|| truncated(range.end, "box header"))?;
        let (header_len, size) = match size32 {
            1 => {
                let size = be_u64(buf, pos + 8)
                    .ok_or_else(|| truncated(range.end, "64-bit box size"))?;
                (16usize, size)
            }
            // Size 0: the box extends to the end of its container.
            0 => (8usize, (range.end - pos) as u64),
            size => (8usize, u64::from(size)),
        };
        let size = usize::try_from(size)
            .ok()
            .filter(|size| *size >= header_len && pos + size <= range.end)
            .ok_or_else(|| {
                CdmError::Mp4(format!(
                    "box at offset {pos} declares {size} bytes, which overflows its container"
                ))
            })?;

        boxes.push(BoxRef {
            kind: buf[pos + 4..pos + 8].try_into().unwrap(),
            header: header_len,
            content: pos + header_len..pos + size,
        });
        pos += size;
    }
    Ok(boxes)
}

fn truncated(end: usize, what: &str) -> CdmError {
    CdmError::Mp4(format!("buffer ends at {end} in the middle of a {what}"))
}

/// Depth-first search for the first box of `kind` inside `start`, descending
/// into the known container types. `stsd` is a fullbox (its children start
/// after version/flags plus the entry count) and `enca` is a sample entry
/// (its children start after the fixed audio header).
fn find_descendant(
    buf: &[u8],
    start: std::ops::Range<usize>,
    kind: &[u8; 4],
) -> Option<BoxRef> {
    for inner in list_boxes(buf, start).ok()? {
        if &inner.kind == kind {
            return Some(inner);
        }
        let children_start = match &inner.kind {
            b"stsd" => inner.content.start + 8,
            b"enca" | b"encv" => inner.content.start + 28,
            kind if CONTAINERS.contains(kind) => inner.content.start,
            _ => continue,
        };
        if children_start <= inner.content.end
            && let Some(found) = find_descendant(buf, children_start..inner.content.end, kind)
        {
            return Some(found);
        }
    }
    None
}

/// Parse `tenc` (v0 or v1) and the scheme from the enclosing `schm`.
pub fn parse_init_config(init: &[u8]) -> Result<TencConfig> {
    let top = list_boxes(init, 0..init.len())?;
    let moov = top.iter().find(|b| &b.kind == b"moov").ok_or_else(|| {
        CdmError::Mp4("init section has no moov box".to_string())
    })?;

    let tenc = find_descendant(init, moov.content.clone(), b"tenc")
        .ok_or_else(|| CdmError::Mp4("init section has no tenc box (stream is not encrypted)".to_string()))?;
    let body = &init[tenc.content.clone()];

    // ISO/IEC 23001-7 `tenc` fullbox layout:
    //   0:     version (1)
    //   1..4:  flags (3)
    //   4:     reserved (1)
    //   5:     reserved (v0) or (default_crypt_byte_block << 4 | default_skip_byte_block) (v1)
    //   6:     default_isProtected (1)
    //   7:     default_Per_Sample_IV_Size (1)
    //   8..24: default_KID (16)
    //   24..:  (if v1 && default_isProtected != 0 && iv_size == 0)
    //          default_constant_IV_size (1) + default_constant_IV
    if body.len() < 24 {
        return Err(CdmError::Mp4(format!("tenc box too short: {} bytes", body.len())));
    }
    let version = body[0];
    let (crypt_byte_block, skip_byte_block) = if version >= 1 {
        (body[5] >> 4, body[5] & 0x0f)
    } else {
        (0, 0)
    };
    let is_protected = body[6];
    let iv_size = body[7] as usize;
    let key_id: [u8; 16] = body[8..24].try_into().unwrap();

    let default_iv = if is_protected != 0 && iv_size == 0 {
        if body.len() < 25 {
            return Err(CdmError::Mp4("tenc missing constant IV size".to_string()));
        }
        let constant_size = body[24] as usize;
        if body.len() < 25 + constant_size {
            return Err(CdmError::Mp4("tenc constant IV overruns the box".to_string()));
        }
        Some(body[25..25 + constant_size].to_vec())
    } else if iv_size == 0 {
        Some(Vec::new())
    } else {
        None
    };

    // The scheme comes from `schm` inside the same `sinf` protection box.
    // schm is a fullbox: version (1) + flags (3), then scheme_type (4).
    let scheme = match find_descendant(init, moov.content.clone(), b"schm") {
        Some(schm) => {
            let body = &init[schm.content.clone()];
            if body.len() < 8 {
                return Err(CdmError::Mp4("schm box too short".to_string()));
            }
            match &body[4..8] {
                b"cenc" | b"cens" => cdm::encryption_scheme::CENC,
                b"cbcs" | b"cbc1" => cdm::encryption_scheme::CBCS,
                other => {
                    return Err(CdmError::Mp4(format!(
                        "unsupported protection scheme '{}'",
                        String::from_utf8_lossy(other)
                    )))
                }
            }
        }
        None => cdm::encryption_scheme::CENC,
    };

    Ok(TencConfig {
        scheme,
        iv_size,
        key_id,
        crypt_byte_block,
        skip_byte_block,
        default_iv,
    })
}

/// Rewrite an init section for a plain demuxer: `enca` becomes `mp4a` and its
/// `sinf` protection box is removed.
///
/// The decrypted samples are identical to what an unencrypted stream would
/// carry, so the demuxer sees a bog-standard `mp4a` track.
pub fn unprotect_init(init: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(init.len());
    rewrite_init(init, 0..init.len(), &mut out)?;
    Ok(out)
}

fn rewrite_init(buf: &[u8], range: std::ops::Range<usize>, out: &mut Vec<u8>) -> Result<()> {
    for inner in list_boxes(buf, range.clone())? {
        let start = out.len();
        if &inner.kind == b"sinf" {
            // Protection signalling: dropped along with its contents.
            continue;
        }
        if &inner.kind == b"enca" {
            let header_end = inner.content.start + sample_entry_header_len(&inner)?;
            let header_start = inner.content.start - inner.header;
            out.extend_from_slice(&buf[header_start..header_end]);
            // Rename the sample entry: 'enca' -> 'mp4a'.
            out[start + 4..start + 8].copy_from_slice(b"mp4a");
            rewrite_init(buf, header_end..inner.content.end, out)?;
            fixup_size(out, start);
        } else if &inner.kind == b"stsd" {
            // A fullbox: children start after version/flags plus the entry count.
            out.extend_from_slice(&buf[inner.content.start - inner.header..inner.content.start + 8]);
            rewrite_init(buf, inner.content.start + 8..inner.content.end, out)?;
            fixup_size(out, start);
        } else if CONTAINERS.contains(&inner.kind) {
            out.extend_from_slice(&buf[inner.content.start - inner.header..inner.content.start]);
            rewrite_init(buf, inner.content.clone(), out)?;
            fixup_size(out, start);
        } else {
            out.extend_from_slice(&buf[inner.content.start - inner.header..inner.content.end]);
        }
    }
    Ok(())
}

/// Length of the fixed part of an audio sample entry, before its child boxes.
fn sample_entry_header_len(entry: &BoxRef) -> Result<usize> {
    // AudioSampleEntry: 8 common bytes (6 reserved + data reference index),
    // then 20 audio bytes (version/revision/vendor, channel count, sample
    // size, pre-defined, reserved, sample rate).
    let header_end = entry.content.start + 28;
    if header_end > entry.content.end {
        return Err(CdmError::Mp4("audio sample entry is truncated".to_string()));
    }
    Ok(28)
}

/// Patch the 32-bit size of the box starting at `box_start`, which now ends at
/// the current `out` length.
fn fixup_size(out: &mut [u8], box_start: usize) {
    let size = (out.len() - box_start) as u32;
    out[box_start..box_start + 4].copy_from_slice(&size.to_be_bytes());
}

/// Decrypt a `moof`/`mdat` segment in place using `session`.
///
/// The returned segment is byte-for-byte the input with the sample payloads in
/// `mdat` decrypted and `senc` IV data zeroed; all box sizes and offsets are
/// preserved, so downstream demuxing behaves exactly like an unencrypted
/// stream.
pub fn decrypt_segment(
    segment: &[u8],
    config: &TencConfig,
    session: &WidevineSession,
) -> Result<Vec<u8>> {
    let top = list_boxes(segment, 0..segment.len())?;
    let moof = top.iter().find(|b| &b.kind == b"moof").ok_or_else(|| {
        CdmError::Mp4("segment has no moof box; it may not be an fMP4 segment".to_string())
    })?;
    let mdat = top.iter().find(|b| &b.kind == b"mdat").ok_or_else(|| {
        CdmError::Mp4("segment has no mdat box".to_string())
    })?;

    let mut out = segment.to_vec();

    // trun data offsets are relative to the start of the moof *box*, not its
    // content.
    let moof_start = moof.content.start - moof.header;

    // Walk every traf; each carries its own trun and senc.
    let moof_children = list_boxes(&out, moof.content.clone())?;
    for moof_child in &moof_children {
        if &moof_child.kind != b"traf" {
            continue;
        }
        decrypt_traf(&mut out, moof_start, mdat, moof_child, config, session)?;
    }

    // Zero the senc payloads in place so no stale encryption signalling
    // survives. Sizes are preserved, so box offsets stay valid.
    for moof_child in &moof_children {
        if &moof_child.kind != b"traf" {
            continue;
        }
        for traf_child in list_boxes(&out, moof_child.content.clone())? {
            if &traf_child.kind == b"senc" {
                let start = traf_child.content.start + 4; // skip version/flags
                for byte in &mut out[start..traf_child.content.end] {
                    *byte = 0;
                }
            }
        }
    }

    Ok(out)
}

fn decrypt_traf(
    out: &mut [u8],
    moof_start: usize,
    mdat: &BoxRef,
    traf: &BoxRef,
    config: &TencConfig,
    session: &WidevineSession,
) -> Result<()> {
    let children = list_boxes(out, traf.content.clone())?;

    let trun = children
        .iter()
        .find(|b| &b.kind == b"trun")
        .ok_or_else(|| CdmError::Mp4("traf has no trun box".to_string()))?;
    let tfhd = children.iter().find(|b| &b.kind == b"tfhd");

    let samples = parse_samples(out, moof_start, mdat, tfhd, trun)?;
    let senc = children.iter().find(|b| &b.kind == b"senc");
    let entries = match senc {
        Some(senc) => parse_senc(out, senc, config, samples.len())?,
        None => Vec::new(),
    };

    if samples.is_empty() {
        return Err(CdmError::Mp4("trun contains no samples".to_string()));
    }
    if !entries.is_empty() && entries.len() != samples.len() {
        return Err(CdmError::Mp4(format!(
            "senc has {} entries for {} samples",
            entries.len(),
            samples.len()
        )));
    }

    let default_iv = match (&config.default_iv, entries.is_empty()) {
        (Some(iv), _) if config.iv_size == 0 => Some(iv.clone()),
        _ => None,
    };

    for (index, sample) in samples.iter().enumerate() {
        let entry = entries.get(index);
        let iv: Vec<u8> = match entry.map(|entry| &entry.iv) {
            Some(iv) if !iv.is_empty() => iv.clone(),
            _ => default_iv
                .clone()
                .ok_or_else(|| CdmError::Mp4("sample has no IV and tenc declares no constant IV".to_string()))?,
        };

        let input = cdm::InputBuffer2 {
            data: out[sample.offset..sample.offset + sample.size].as_ptr(),
            data_size: sample.size as u32,
            encryption_scheme: config.scheme,
            key_id: config.key_id.as_ptr(),
            key_id_size: 16,
            _padding_1: 0,
            iv: iv.as_ptr(),
            iv_size: iv.len() as u32,
            _padding_2: 0,
            subsamples: entry
                .map(|entry| entry.subsamples.as_ptr())
                .unwrap_or(std::ptr::null()),
            num_subsamples: entry.map(|entry| entry.subsamples.len() as u32).unwrap_or(0),
            _padding_3: 0,
            pattern: cdm::Pattern {
                crypt_byte_block: u32::from(config.crypt_byte_block),
                skip_byte_block: u32::from(config.skip_byte_block),
            },
            timestamp: 0,
        };

        let decrypted = session.decrypt(&input)?;
        if decrypted.len() != sample.size {
            return Err(CdmError::Cdm(format!(
                "CDM decrypted {} bytes for a {}-byte sample",
                decrypted.len(),
                sample.size
            )));
        }
        out[sample.offset..sample.offset + sample.size].copy_from_slice(&decrypted);
    }

    Ok(())
}

/// One sample: absolute byte offset in the segment and its size.
#[derive(Debug, Clone, Copy)]
struct Sample {
    offset: usize,
    size: usize,
}

/// `senc` entry for one sample.
#[derive(Debug)]
struct SencEntry {
    iv: Vec<u8>,
    subsamples: Vec<cdm::SubsampleEntry>,
}

fn parse_samples(
    buf: &[u8],
    moof_start: usize,
    mdat: &BoxRef,
    tfhd: Option<&BoxRef>,
    trun: &BoxRef,
) -> Result<Vec<Sample>> {
    let body = &buf[trun.content.clone()];
    if body.len() < 8 {
        return Err(CdmError::Mp4("trun box too short".to_string()));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let sample_count = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;

    let mut pos = 8;
    let mut data_offset: Option<i32> = None;
    if flags & 0x0000_0001 != 0 {
        let offset = body
            .get(pos..pos + 4)
            .and_then(|bytes| TryInto::<[u8; 4]>::try_into(bytes).ok())
            .map(i32::from_be_bytes)
            .ok_or_else(|| truncated(trun.content.end, "trun data offset"))?;
        data_offset = Some(offset);
        pos += 4;
    }
    if flags & 0x0000_0004 != 0 {
        pos += 4; // first sample flags
    }

    let mut sizes = Vec::with_capacity(sample_count);
    let default_size = match tfhd {
        Some(tfhd) => tfhd_default_sample_size(buf, tfhd)?,
        None => None,
    };

    for _ in 0..sample_count {
        if flags & 0x0000_0100 != 0 {
            pos += 4; // per-sample duration
        }
        if flags & 0x0000_0200 != 0 {
            let size = body
                .get(pos..pos + 4)
                .and_then(|bytes| TryInto::<[u8; 4]>::try_into(bytes).ok())
                .map(u32::from_be_bytes)
                .ok_or_else(|| truncated(trun.content.end, "trun sample size"))?;
            sizes.push(size as usize);
            pos += 4;
        } else {
            let size = default_size.ok_or_else(|| {
                CdmError::Mp4(
                    "trun lacks per-sample sizes and tfhd has no default sample size".to_string(),
                )
            })?;
            sizes.push(size);
        }
        if flags & 0x0000_0400 != 0 {
            pos += 4; // per-sample flags
        }
        if flags & 0x0000_0800 != 0 {
            pos += 4; // composition time offsets
        }
    }

    // Sample data position: the trun data offset is relative to the start of
    // the moof box; without it, samples start at the beginning of mdat.
    let mut offset = match data_offset {
        Some(offset) => {
            let signed = moof_start as i64 + i64::from(offset);
            usize::try_from(signed).map_err(|_| {
                CdmError::Mp4("trun data offset points before the start of the buffer".to_string())
            })?
        }
        None => mdat.content.start,
    };

    let mut samples = Vec::with_capacity(sample_count);
    for size in sizes {
        samples.push(Sample { offset, size });
        offset += size;
    }
    Ok(samples)
}

fn tfhd_default_sample_size(buf: &[u8], tfhd: &BoxRef) -> Result<Option<usize>> {
    let body = &buf[tfhd.content.clone()];
    if body.len() < 4 {
        return Err(CdmError::Mp4("tfhd box too short".to_string()));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let mut pos = 4; // track_id
    let mut size = None;
    if flags & 0x0000_0001 != 0 {
        pos += 8; // base data offset
    }
    if flags & 0x0000_0002 != 0 {
        pos += 4; // sample description index
    }
    if flags & 0x0000_0008 != 0 {
        pos += 4; // default sample duration
    }
    if flags & 0x0000_0010 != 0 {
        size = body
            .get(pos..pos + 4)
            .and_then(|bytes| TryInto::<[u8; 4]>::try_into(bytes).ok())
            .map(u32::from_be_bytes)
            .map(|value| value as usize);
    }
    Ok(size)
}

fn parse_senc(
    buf: &[u8],
    senc: &BoxRef,
    config: &TencConfig,
    sample_count: usize,
) -> Result<Vec<SencEntry>> {
    let body = &buf[senc.content.clone()];
    if body.len() < 4 {
        return Err(CdmError::Mp4("senc box too short".to_string()));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let has_subsamples = flags & 0x0000_0002 != 0;

    let mut pos = 4;
    let count = body
        .get(pos..pos + 4)
        .and_then(|bytes| TryInto::<[u8; 4]>::try_into(bytes).ok())
        .map(u32::from_be_bytes)
        .ok_or_else(|| truncated(senc.content.end, "senc sample count"))? as usize;
    pos += 4;

    if count != sample_count {
        return Err(CdmError::Mp4(format!(
            "senc declares {count} entries for {sample_count} samples"
        )));
    }

    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let iv_size = if config.iv_size == 0 {
            // With a constant IV the senc entry carries no IV.
            0
        } else {
            config.iv_size
        };
        if body.len() < pos + iv_size {
            return Err(CdmError::Mp4("senc IV overruns the box".to_string()));
        }
        let iv = body[pos..pos + iv_size].to_vec();
        pos += iv_size;

        let mut subsamples = Vec::new();
        if has_subsamples {
            if body.len() < pos + 2 {
                return Err(CdmError::Mp4("senc subsample count overruns the box".to_string()));
            }
            let subsample_count =
                u16::from_be_bytes(body[pos..pos + 2].try_into().unwrap()) as usize;
            pos += 2;
            for _ in 0..subsample_count {
                if body.len() < pos + 6 {
                    return Err(CdmError::Mp4("senc subsample entry overruns the box".to_string()));
                }
                subsamples.push(cdm::SubsampleEntry {
                    clear_bytes: u16::from_be_bytes(body[pos..pos + 2].try_into().unwrap()) as u32,
                    cipher_bytes: u32::from_be_bytes(body[pos + 2..pos + 6].try_into().unwrap()),
                });
                pos += 6;
            }
        }

        entries.push(SencEntry { iv, subsamples });
    }
    Ok(entries)
}
