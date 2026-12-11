//! Integration tests for the CDM bridge.
//!
//! A mock Widevine CDM ([`support/mock_cdm.c`]) is compiled into a shared
//! library and loaded through the production loader, so the whole path —
//! `dlopen`, `CreateCdmInstance`, host vtable callbacks, promise plumbing,
//! license exchange, and the decrypt FFI — runs exactly as it would against a
//! real `libwidevinecdm.so`.

use am_backend_cdm::{CdmEngine, HttpLicenseClient, WidevineCdmFactory};
use am_backend_native::DrmCipherProvider;
use am_backend_native::hls::Key;
use base64::Engine;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use url::Url;

fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

const WIDEVINE_SYSTEM_ID: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];

/// Compile the mock CDM into a shared library and return its path.
fn mock_cdm() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("am-backend-cdm-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let library = dir.join("libmockcdm.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/mock_cdm.c");

    let status = std::process::Command::new("cc")
        .args(["-shared", "-fPIC", "-O1"])
        .arg("-o")
        .arg(&library)
        .arg(&source)
        .status()
        .expect("a C compiler (cc) is required to build the mock CDM for these tests");
    assert!(status.success(), "mock CDM compilation failed");
    library
}

fn initialized_engine() -> Arc<CdmEngine> {
    let engine = CdmEngine::open(&mock_cdm()).unwrap();
    engine.initialize().unwrap();
    Arc::new(engine)
}

fn pssh(payload: &[u8]) -> Vec<u8> {
    let mut box_ = Vec::new();
    let body_size = 4 + 16 + 4 + payload.len();
    box_.extend_from_slice(&((12 + body_size) as u32).to_be_bytes());
    box_.extend_from_slice(b"pssh");
    box_.extend_from_slice(&[0, 0, 0, 0]); // version 0, flags 0
    box_.extend_from_slice(&WIDEVINE_SYSTEM_ID);
    box_.extend_from_slice(&0u32.to_be_bytes()); // empty KID table
    box_.extend_from_slice(payload);
    box_
}

// ---- fMP4 fixtures ---------------------------------------------------------

fn raw_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = ((8 + payload.len()) as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(payload);
    bytes
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    // version (1 byte) + flags (3 bytes) + payload.
    let header = [
        version,
        (flags >> 16) as u8,
        (flags >> 8) as u8,
        flags as u8,
    ];
    let mut bytes = header.to_vec();
    bytes.extend_from_slice(payload);
    raw_box(kind, &bytes)
}

const KEY: [u8; 16] = *b"0123456789abcdef";

/// Init section: `ftyp` + `moov/trak/mdia/minf/stbl/stsd/enca(esds, sinf(frma, schi(tenc)))`.
fn encrypted_init() -> Vec<u8> {
    // ISO/IEC 23001-7 tenc v0 payload: reserved(2), isProtected(1), ivSize(16), KID(16).
    let tenc = full_box(b"tenc", 0, 0, &concat(&[&[0x00, 0x00, 0x01, 0x10], &KEY]));
    let schm = full_box(b"schm", 0, 0, b"cenc\x00\x00\x00\x01");
    let frma = raw_box(b"frma", b"mp4a");
    let sinf = raw_box(b"sinf", &concat(&[&schm, &frma, &raw_box(b"schi", &tenc)]));
    let esds = raw_box(b"esds", &[0x03, 0x19, 0x00, 0x00, 0x00]);
    let entry_payload = {
        let mut bytes = vec![0u8; 6 + 2 + 20]; // reserved + data ref index + audio fields
        bytes.extend_from_slice(&esds);
        bytes.extend_from_slice(&sinf);
        bytes
    };
    let enca = raw_box(b"enca", &entry_payload);
    let stsd = full_box(b"stsd", 0, 0, &concat(&[&[0, 0, 0, 1], &enca]));
    let stbl = raw_box(b"stbl", &stsd);
    let minf = raw_box(b"minf", &stbl);
    let mdia = raw_box(b"mdia", &minf);
    let trak = raw_box(b"trak", &mdia);
    let moov = raw_box(b"moov", &trak);
    let mut init = raw_box(b"ftyp", b"isom\x00\x00\x02\x00isomiso2");
    init.extend_from_slice(&moov);
    init
}

/// One decrypted sample's expected plaintext, and its ciphertext under the
/// mock CDM's XOR scheme.
struct SampleFixture {
    plain: Vec<u8>,
    cipher: Vec<u8>,
    iv: [u8; 16],
    subsample_clear: u16,
}

fn mock_xor(plain: &[u8], key: &[u8; 16], iv: &[u8]) -> Vec<u8> {
    let stream: u8 = iv.iter().fold(0u8, |acc, byte| acc ^ byte);
    plain
        .iter()
        .enumerate()
        .map(|(i, byte)| byte ^ key[i % 16] ^ (stream as u32 + i as u32) as u8)
        .collect()
}

fn sample_fixtures() -> Vec<SampleFixture> {
    let plain_a = (0u8..64).collect::<Vec<u8>>();
    let plain_b = (100u8..132).collect::<Vec<u8>>();
    let iv_a = [7u8; 16];
    let iv_b = [9u8; 16];
    vec![
        SampleFixture {
            cipher: mock_xor(&plain_a, &KEY, &iv_a),
            plain: plain_a,
            iv: iv_a,
            subsample_clear: 8,
        },
        SampleFixture {
            cipher: mock_xor(&plain_b, &KEY, &iv_b),
            plain: plain_b,
            iv: iv_b,
            subsample_clear: 0,
        },
    ]
}

/// Segment: `moof(mfhd, traf(tfhd, trun, senc))` + `mdat`.
fn encrypted_segment(samples: &[SampleFixture], with_subsamples: bool) -> Vec<u8> {
    // RFC 6381/CENC: the senc flag bit for "subsample encryption follows" is 0x2.
    let senc_flags = if with_subsamples { 0x0000_0002 } else { 0 };
    let mut senc_payload = (samples.len() as u32).to_be_bytes().to_vec();
    for sample in samples {
        senc_payload.extend_from_slice(&sample.iv);
        if with_subsamples {
            let count = u16::from(sample.subsample_clear > 0);
            senc_payload.extend_from_slice(&count.to_be_bytes());
            if count == 1 {
                senc_payload.extend_from_slice(&sample.subsample_clear.to_be_bytes());
                senc_payload.extend_from_slice(
                    &((sample.plain.len() - sample.subsample_clear as usize) as u32).to_be_bytes(),
                );
            }
        }
    }

    let sample_count = samples.len() as u32;
    let mut sizes_payload = Vec::new();
    for sample in samples {
        sizes_payload.extend_from_slice(&(sample.plain.len() as u32).to_be_bytes());
    }

    // Sizes are only known after the boxes are built, so assemble twice: the
    // first pass measures moof, the second bakes the real data offset in.
    let trun_template = full_box(
        b"trun",
        0,
        0x0000_0001 | 0x0000_0200,
        &concat(&[&sample_count.to_be_bytes(), &[0; 4], &sizes_payload]),
    );
    let tfhd = full_box(b"tfhd", 0, 0x0200_0000, &1u32.to_be_bytes()); // default-base-is-moof
    let mfhd = full_box(b"mfhd", 0, 0, &1u32.to_be_bytes());
    let senc = full_box(b"senc", 0, senc_flags, &senc_payload);
    let traf = raw_box(b"traf", &concat(&[&tfhd, &trun_template, &senc]));
    let moof_size = 8 + mfhd.len() + traf.len();
    let data_offset = (moof_size + 8) as i32;

    let trun = full_box(
        b"trun",
        0,
        0x0000_0001 | 0x0000_0200,
        &concat(&[
            &sample_count.to_be_bytes(),
            &data_offset.to_be_bytes(),
            &sizes_payload,
        ]),
    );
    let traf = raw_box(b"traf", &concat(&[&tfhd, &trun, &senc]));
    let moof = raw_box(b"moof", &concat(&[&mfhd, &traf]));

    let mut segment = moof.clone();
    let mut mdat_payload = Vec::new();
    for sample in samples {
        mdat_payload.extend_from_slice(&sample.cipher);
    }
    segment.extend_from_slice(&raw_box(b"mdat", &mdat_payload));
    segment
}

// ---- tests -----------------------------------------------------------------

#[test]
fn engine_lifecycle_and_promises() {
    let engine = initialized_engine();

    let init_data = pssh(b"test-init-data");
    let session_id = engine.create_session(&init_data).unwrap();
    assert_eq!(session_id, "mock-1");

    // The mock turns the init data into the license request message.
    match engine
        .next_callback(std::time::Duration::from_secs(1))
        .unwrap()
    {
        am_backend_cdm::SessionCallback::Message {
            session_id: sid,
            message_type,
            message,
        } => {
            assert_eq!(sid, "mock-1");
            assert_eq!(message_type, 0);
            assert_eq!(message, init_data);
        }
        other => panic!("expected a message callback, got {other:?}"),
    }

    // A wrong-size license is rejected through the promise machinery.
    let err = engine.update_session(&session_id, b"short").unwrap_err();
    assert!(err.to_string().contains("42"), "system code must surface: {err}");

    engine.update_session(&session_id, &KEY).unwrap();
    assert_eq!(engine.usable_key_count(&session_id), 1);

    engine.close_session(&session_id);
    assert_eq!(engine.usable_key_count(&session_id), 0);
}

#[test]
fn decrypt_round_trips_through_the_ffi() {
    let engine = initialized_engine();
    let session_id = engine.create_session(&pssh(b"decrypt-test")).unwrap();
    engine.update_session(&session_id, &KEY).unwrap();

    let plain = (0u8..200).collect::<Vec<u8>>();
    let iv = [0x11u8; 16];
    let cipher = mock_xor(&plain, &KEY, &iv);

    let input = am_backend_cdm::cdm::InputBuffer2 {
        data: cipher.as_ptr(),
        data_size: cipher.len() as u32,
        encryption_scheme: am_backend_cdm::cdm::encryption_scheme::CENC,
        key_id: KEY.as_ptr(),
        key_id_size: 16,
        _padding_1: 0,
        iv: iv.as_ptr(),
        iv_size: 16,
        _padding_2: 0,
        subsamples: std::ptr::null(),
        num_subsamples: 0,
        _padding_3: 0,
        pattern: Default::default(),
        timestamp: 0,
    };
    let output = engine.decrypt(&input).unwrap();
    assert_eq!(output, plain);

    // Without a usable key, decrypt must fail with kNoKey.
    let other = engine.create_session(&pssh(b"no-license-yet")).unwrap();
    let err = engine.decrypt(&input).unwrap_err();
    assert!(err.to_string().contains("no key"), "{err}");
    let _ = other;
}

#[test]
fn parses_init_config_and_unprotects() {
    let init = encrypted_init();

    let config = am_backend_cdm::mp4::parse_init_config(&init).unwrap();
    assert_eq!(config.key_id, KEY);
    assert_eq!(config.iv_size, 16);
    assert_eq!(
        config.scheme,
        am_backend_cdm::cdm::encryption_scheme::CENC
    );

    let unprotected = am_backend_cdm::mp4::unprotect_init(&init).unwrap();

    // mp4a + esds survive; enca and sinf are gone.
    assert!(
        unprotected.windows(4).any(|w| w == b"mp4a"),
        "sample entry must be renamed to mp4a"
    );
    assert!(
        unprotected.windows(4).any(|w| w == b"esds"),
        "the codec config must survive"
    );
    assert!(!unprotected.windows(4).any(|w| w == b"enca"));
    if let Some(at) = unprotected.windows(4).position(|w| w == b"sinf") {
        panic!("sinf still present at {at}: context {:02x?}", &unprotected[at.saturating_sub(24)..at + 16]);
    }
    assert!(
        !unprotected.windows(4).any(|w| w == b"tenc"),
        "encryption signalling must be gone"
    );

    // The rewritten section parses as a valid box tree (and is no longer DRM).
    assert!(am_backend_cdm::mp4::parse_init_config(&unprotected).is_err());
}

#[tokio::test]
async fn license_exchange_over_http() {
    let engine = initialized_engine();

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(KEY.to_vec()))
        .mount(&server)
        .await;

    let transport = HttpLicenseClient::new(Url::parse(&server.uri()).unwrap());
    let session =
        am_backend_cdm::WidevineSession::open(engine, &pssh(b"http-license-test"), &transport)
            .await
            .unwrap();
    assert_eq!(session.session_id(), "mock-1");
}

#[tokio::test]
async fn factory_decrypts_a_full_segment() {
    let engine = initialized_engine();

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(KEY.to_vec()))
        .mount(&server)
        .await;

    let transport = Arc::new(HttpLicenseClient::new(Url::parse(&server.uri()).unwrap()));
    let factory = WidevineCdmFactory::with_engine(engine, transport);

    let samples = sample_fixtures();
    let init = encrypted_init();
    let segment = encrypted_segment(&samples, true);

    // The playlist key: SAMPLE-AES under the Widevine key format, init data in
    // a data: URI, exactly as Apple serves it.
    let pssh = pssh(b"factory-test");
    let encoded = base64::engine::general_purpose::STANDARD.encode(&pssh);
    let key = Key {
        method: am_backend_native::hls::EncryptionMethod::Unsupported("SAMPLE-AES".to_string()),
        uri: Some(Url::parse(&format!("data:text/plain;base64,{encoded}")).unwrap()),
        iv: None,
        keyformat: Some(am_backend_cdm::WIDEVINE_KEYFORMAT.to_string()),
    };

    assert!(factory.handles(&key));
    let cipher = factory.build(&key).await.unwrap();

    assert!(cipher.decrypts_init(), "the CDM cipher must claim init sections");

    let patched_init = cipher.decrypt_init(&init).unwrap();
    assert!(patched_init.windows(4).any(|w| w == b"mp4a"));

    let decrypted = cipher
        .decrypt(
            &am_backend_native::cipher::SegmentContext {
                sequence: 1,
                iv: None,
            },
            &segment,
        )
        .unwrap();

    // Every sample decrypts in place; everything else is byte-identical.
    assert_eq!(decrypted.len(), segment.len());
    for sample in &samples {
        let offset = segment
            .windows(sample.plain.len())
            .position(|window| window == sample.cipher.as_slice())
            .expect("ciphertext must be present in the input segment");
        assert_eq!(
            &decrypted[offset..offset + sample.plain.len()],
            &sample.plain[..],
            "sample at {offset} must decrypt in place"
        );
    }

    // The senc IVs were zeroed: the payload after the senc header is all 0x00.
    let senc_start = segment
        .windows(4)
        .position(|w| w == b"senc")
        .unwrap();
    let senc_body = &decrypted[senc_start + 12..];
    assert!(
        senc_body.iter().take(16).all(|byte| *byte == 0),
        "senc payload must be zeroed"
    );
}

#[tokio::test]
async fn provider_licenses_once_per_key() {
    let engine = initialized_engine();

    let server = wiremock::MockServer::start().await;
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_for_mock = hits.clone();
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(move |_request: &wiremock::Request| {
            hits_for_mock.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            wiremock::ResponseTemplate::new(200).set_body_bytes(KEY.to_vec())
        })
        .mount(&server)
        .await;

    let transport = Arc::new(HttpLicenseClient::new(Url::parse(&server.uri()).unwrap()));
    let factory = Arc::new(WidevineCdmFactory::with_engine(engine, transport));

    let pssh = pssh(b"cache-test");
    let encoded = base64::engine::general_purpose::STANDARD.encode(&pssh);
    let key = Key {
        method: am_backend_native::hls::EncryptionMethod::Unsupported("SAMPLE-AES".to_string()),
        uri: Some(Url::parse(&format!("data:text/plain;base64,{encoded}")).unwrap()),
        iv: None,
        keyformat: Some(am_backend_cdm::WIDEVINE_KEYFORMAT.to_string()),
    };

    let first = factory.build(&key).await.unwrap();
    let second = factory.build(&key).await.unwrap();
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one license request for two builds of the same key"
    );
    assert_eq!(first.name(), "widevine-cdm");
    assert_eq!(second.name(), "widevine-cdm");
}
