//! Probe a real Widevine CDM: load it, initialize it, and report.
//!
//! ```text
//! cargo run -p am-backend-cdm --example probe_cdm -- /path/to/libwidevinecdm.so
//! cargo run -p am-backend-cdm --example probe_cdm          # auto-discover
//! ```
//!
//! No account, no network: this only verifies that the CDM library loads,
//! accepts our host (interface version 11), and reports a successful
//! `Initialize` — the part that can't be tested with the mock CDM.

use am_backend_cdm::CdmEngine;

fn main() {
    let path = std::env::args().nth(1);

    let engine = match path.as_deref() {
        Some(path) => {
            println!("loading CDM from {path}");
            CdmEngine::open(std::path::Path::new(path))
        }
        None => {
            println!("searching for a CDM…");
            for candidate in am_backend_cdm::default_cdm_paths() {
                println!("  trying {}", candidate.display());
            }
            CdmEngine::find()
        }
    };

    let engine = match engine {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("failed to open a CDM: {err}");
            std::process::exit(1);
        }
    };

    println!("CDM instance created (interface 11)");
    match engine.initialize() {
        Ok(()) => println!("Initialize: OK — the CDM accepted our host vtable"),
        Err(err) => {
            eprintln!("Initialize failed: {err}");
            eprintln!("if this persists, diff src/cdm.rs against the CDM's content_decryption_module.h");
            std::process::exit(1);
        }
    }

    // Build a minimal valid Widevine PSSH box (version 0, 1 dummy key_id) and
    // verify CreateSessionAndGenerateRequest + OnSessionMessage against the
    // real CDM.
    let pssh = sample_widevine_pssh();
    match engine.create_session(&pssh) {
        Ok(session_id) => {
            println!("CreateSession: OK (session_id = {session_id})");
            match engine.next_callback(std::time::Duration::from_secs(5)) {
                Some(am_backend_cdm::SessionCallback::Message {
                    message_type,
                    message,
                    ..
                }) => {
                    println!(
                        "OnSessionMessage: OK (type={message_type}, {} bytes generated)",
                        message.len()
                    );
                }
                other => {
                    eprintln!("unexpected callback after CreateSession: {other:?}");
                    std::process::exit(1);
                }
            }
            engine.close_session(&session_id);
            println!("CloseSession: OK");
        }
        Err(err) => {
            eprintln!("CreateSession failed: {err}");
            std::process::exit(1);
        }
    }
}

fn sample_widevine_pssh() -> Vec<u8> {
    // WidevineCencHeader protobuf: algorithm=AESCTR(1), key_id=16 bytes.
    let mut proto = vec![0x08, 0x01, 0x12, 0x10];
    proto.extend_from_slice(&[0x11; 16]);

    let system_id: [u8; 16] = [
        0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21,
        0xed,
    ];

    let total_len = (4 + 4 + 4 + 16 + 4 + proto.len()) as u32;
    let mut pssh = Vec::with_capacity(total_len as usize);
    pssh.extend_from_slice(&total_len.to_be_bytes());
    pssh.extend_from_slice(b"pssh");
    pssh.extend_from_slice(&0u32.to_be_bytes()); // version=0, flags=0
    pssh.extend_from_slice(&system_id);
    pssh.extend_from_slice(&(proto.len() as u32).to_be_bytes());
    pssh.extend_from_slice(&proto);
    pssh
}
