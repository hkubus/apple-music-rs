//! CDM 11 ABI definitions.
//!
//! This module mirrors Chromium's `content_decryption_module.h` (interface
//! version 11), published at
//! `https://chromium.googlesource.com/chromium/cdm/+/refs/heads/main/content_decryption_module.h`
//! (repository `chromium/cdm`, BSD license). The mirror was verified against a
//! real Widevine CDM; if a future CDM misbehaves here, diff this file against
//! that header for the CDM version shipped with the installed browser.
//!
//! Two things must line up exactly for the closed-source CDM to work:
//!
//! * the **order** of function pointers in the vtables below (C++ virtual
//!   dispatch is positional — the CDM finds `Allocate` first, then `SetTimer`,
//!   `GetCurrentWallTime`, `OnInitialized`, ...), and
//! * the **signatures** of everything called in both directions.
//!
//! Everything the CDM hands us (session ids, messages, key ids) is copied into
//! owned Rust data inside the callback before the CDM regains control.

#![allow(non_camel_case_types, dead_code)]

/// CDM interface version requested from the library.
pub const CDM_INTERFACE_VERSION: i32 = 11;

pub const KEY_SYSTEM_WIDEVINE: &str = "com.widevine.alpha";

// ---- enums (values verified against the upstream header) -------------------

/// `cdm::Status`.
pub mod status {
    pub const SUCCESS: u32 = 0;
    pub const NEED_MORE_DATA: u32 = 1;
    pub const NO_KEY: u32 = 2;
    pub const INITIALIZATION_ERROR: u32 = 3;
    pub const DECRYPT_ERROR: u32 = 4;
    pub const DECODE_ERROR: u32 = 5;
    pub const DEFERRED_INITIALIZATION: u32 = 6;

    /// Human-readable name for a status, for error messages.
    pub fn name(value: u32) -> &'static str {
        match value {
            SUCCESS => "success",
            NEED_MORE_DATA => "needs more data",
            NO_KEY => "no key",
            INITIALIZATION_ERROR => "initialization error",
            DECRYPT_ERROR => "decrypt error",
            DECODE_ERROR => "decode error",
            DEFERRED_INITIALIZATION => "deferred initialization",
            _ => "unknown status",
        }
    }
}

/// `cdm::KeyStatus`.
pub mod key_status {
    pub const USABLE: u32 = 0;
    pub const INTERNAL_ERROR: u32 = 1;
    pub const EXPIRED: u32 = 2;
    pub const OUTPUT_RESTRICTED: u32 = 3;
    pub const OUTPUT_DOWNSCALED: u32 = 4;
    pub const STATUS_PENDING: u32 = 5;
    pub const RELEASED: u32 = 6;
}

/// `cdm::MessageType`.
pub mod message_type {
    pub const LICENSE_REQUEST: u32 = 0;
    pub const LICENSE_RENEWAL: u32 = 1;
    pub const LICENSE_RELEASE: u32 = 2;
    pub const INDIVIDUALIZATION_REQUEST: u32 = 3;
}

/// `cdm::SessionType`.
pub mod session_type {
    pub const TEMPORARY: u32 = 0;
    pub const PERSISTENT_LICENSE: u32 = 1;
}

/// `cdm::InitDataType`.
pub mod init_data_type {
    pub const CENC: u32 = 0;
    pub const KEY_IDS: u32 = 1;
    pub const WEBM: u32 = 2;
}

/// `cdm::EncryptionScheme` (ISO/IEC 23001-7:2016).
pub mod encryption_scheme {
    pub const UNENCRYPTED: u32 = 0;
    pub const CENC: u32 = 1; // 'cenc': subsample encryption, AES-CTR
    pub const CBCS: u32 = 2; // 'cbcs': pattern encryption, AES-CBC
}

/// `cdm::Exception` (EME exception names) for promise rejections.
pub mod exception {
    pub const TYPE_ERROR: u32 = 0;
    pub const NOT_SUPPORTED_ERROR: u32 = 1;
    pub const INVALID_STATE_ERROR: u32 = 2;
    pub const QUOTA_EXCEEDED_ERROR: u32 = 3;
}

// ---- data structures -------------------------------------------------------

/// `cdm::Pattern`: 16-byte block counts for pattern encryption ('cbcs').
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Pattern {
    pub crypt_byte_block: u32,
    pub skip_byte_block: u32,
}

/// `cdm::SubsampleEntry`: how much of a sample is clear vs encrypted.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SubsampleEntry {
    pub clear_bytes: u32,
    pub cipher_bytes: u32,
}

/// `cdm::InputBuffer_2`: one encrypted sample handed to the CDM.
///
/// Field order and padding verified against the upstream header
/// (`sizeof == 64` on 64-bit).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct InputBuffer2 {
    pub data: *const u8,
    pub data_size: u32,
    pub encryption_scheme: u32,
    pub key_id: *const u8,
    pub key_id_size: u32,
    pub _padding_1: u32,
    pub iv: *const u8,
    pub iv_size: u32,
    pub _padding_2: u32,
    pub subsamples: *const SubsampleEntry,
    pub num_subsamples: u32,
    pub _padding_3: u32,
    pub pattern: Pattern,
    pub timestamp: i64,
}

/// `cdm::KeyInformation`: one key reported by `OnSessionKeysChange`.
#[repr(C)]
pub struct KeyInformation {
    pub key_id: *const u8,
    pub key_id_size: u32,
    pub status: u32,
    pub system_code: u32,
}

/// `cdm::Policy` for `GetStatusForPolicy`.
#[repr(C)]
pub struct Policy {
    pub min_hdcp_version: u32,
}

// ---- C++ objects the host must implement -----------------------------------

/// Vtable for `cdm::Buffer`: a byte buffer the CDM allocates through the host
/// (`Allocate`) and fills during `Decrypt`.
#[repr(C)]
pub struct BufferVtable {
    pub destroy: unsafe extern "C" fn(this: *mut BufferObject),
    pub capacity: unsafe extern "C" fn(this: *const BufferObject) -> u32,
    pub data: unsafe extern "C" fn(this: *mut BufferObject) -> *mut u8,
    pub set_size: unsafe extern "C" fn(this: *mut BufferObject, size: u32),
    pub size: unsafe extern "C" fn(this: *const BufferObject) -> u32,
}

/// Host-side `cdm::Buffer` object: vtable pointer first (C++ convention),
/// then our fields.
#[repr(C)]
pub struct BufferObject {
    pub vtable: *const BufferVtable,
    pub bytes: *mut u8,
    pub capacity: u32,
    pub size: u32,
}

/// Vtable for `cdm::DecryptedBlock`: the host implements this and passes it to
/// `Decrypt`; the CDM attaches the output buffer to it.
#[repr(C)]
pub struct DecryptedBlockVtable {
    pub set_decrypted_buffer: unsafe extern "C" fn(this: *mut DecryptedBlockObject, buffer: *mut BufferObject),
    pub decrypted_buffer: unsafe extern "C" fn(this: *mut DecryptedBlockObject) -> *mut BufferObject,
    pub set_timestamp: unsafe extern "C" fn(this: *mut DecryptedBlockObject, timestamp: i64),
    pub timestamp: unsafe extern "C" fn(this: *const DecryptedBlockObject) -> i64,
}

/// Host-side `cdm::DecryptedBlock` object.
#[repr(C)]
pub struct DecryptedBlockObject {
    pub vtable: *const DecryptedBlockVtable,
    pub buffer: *mut BufferObject,
    pub timestamp: i64,
}

// ---- entry points ----------------------------------------------------------

/// `GetCdmHostFunc`: the CDM calls this once per host interface version it wants.
pub type GetCdmHostFn = unsafe extern "C" fn(
    host_interface_version: i32,
    user_data: *mut std::ffi::c_void,
) -> *mut std::ffi::c_void;

/// `CreateCdmInstance` symbol loaded from the CDM library.
pub type CreateCdmInstanceFn = unsafe extern "C" fn(
    cdm_interface_version: i32,
    key_system: *const u8,
    key_system_size: u32,
    get_cdm_host: GetCdmHostFn,
    user_data: *mut std::ffi::c_void,
) -> *mut std::ffi::c_void;

/// `InitializeCdmModule_4` symbol: must run before any instance is created.
pub type InitializeCdmModuleFn = unsafe extern "C" fn();

/// `GetCdmVersion` symbol: returns a static version string (no ownership).
pub type GetCdmVersionFn = unsafe extern "C" fn() -> *const u8;

// ---- host side (what the CDM calls back into) ------------------------------

/// Opaque host object handed to `CreateCdmInstance` through `GetCdmHostFunc`.
///
/// Layout: vtable pointer first (C++ object convention), then our context
/// pointer. The CDM treats this as opaque and passes it back as `this`.
#[repr(C)]
pub struct HostObject {
    pub vtable: *const HostVtable,
    pub context: *mut std::ffi::c_void,
}

/// `cdm::Host_11` vtable, in the exact upstream order.
#[repr(C)]
pub struct HostVtable {
    /// Returns a `Buffer` with at least `capacity` writable bytes.
    pub allocate: unsafe extern "C" fn(this: *mut HostObject, capacity: u32) -> *mut BufferObject,
    pub set_timer: unsafe extern "C" fn(this: *mut HostObject, delay_ms: i64, context: *mut std::ffi::c_void),
    /// Returns the current wall time in seconds.
    pub get_current_wall_time: unsafe extern "C" fn(this: *mut HostObject) -> f64,
    pub on_initialized: unsafe extern "C" fn(this: *mut HostObject, success: bool),
    pub on_resolve_key_status_promise:
        unsafe extern "C" fn(this: *mut HostObject, promise_id: u32, key_status: u32),
    pub on_resolve_new_session_promise:
        unsafe extern "C" fn(this: *mut HostObject, promise_id: u32, session_id: *const u8, session_id_size: u32),
    pub on_resolve_promise: unsafe extern "C" fn(this: *mut HostObject, promise_id: u32),
    pub on_reject_promise: unsafe extern "C" fn(
        this: *mut HostObject,
        promise_id: u32,
        exception: u32,
        system_code: u32,
        error_message: *const u8,
        error_message_size: u32,
    ),
    pub on_session_message: unsafe extern "C" fn(
        this: *mut HostObject,
        session_id: *const u8,
        session_id_size: u32,
        message_type: u32,
        message: *const u8,
        message_size: u32,
    ),
    pub on_session_keys_change: unsafe extern "C" fn(
        this: *mut HostObject,
        session_id: *const u8,
        session_id_size: u32,
        new_usable_key: bool,
        keys_info: *const KeyInformation,
        keys_info_size: u32,
    ),
    pub on_expiration_change:
        unsafe extern "C" fn(this: *mut HostObject, session_id: *const u8, session_id_size: u32, new_expiry: f64),
    pub on_session_closed: unsafe extern "C" fn(this: *mut HostObject, session_id: *const u8, session_id_size: u32),
    pub send_platform_challenge: unsafe extern "C" fn(
        this: *mut HostObject,
        service_id: *const u8,
        service_id_size: u32,
        challenge: *const u8,
        challenge_size: u32,
    ),
    pub enable_output_protection: unsafe extern "C" fn(this: *mut HostObject, desired_protection_mask: u32),
    pub query_output_protection_status: unsafe extern "C" fn(this: *mut HostObject),
    pub on_deferred_initialization_done:
        unsafe extern "C" fn(this: *mut HostObject, stream_type: u32, decoder_status: u32),
    /// Returns a `FileIO`, or null to tell the CDM there is no storage.
    pub create_file_io:
        unsafe extern "C" fn(this: *mut HostObject, client: *mut std::ffi::c_void) -> *mut std::ffi::c_void,
    pub request_storage_id: unsafe extern "C" fn(this: *mut HostObject, version: u32),
    pub report_metrics: unsafe extern "C" fn(this: *mut HostObject, metric_name: u32, value: u64),
    /// Protected virtual destructor; never called by the CDM across the ABI.
    pub destructor: unsafe extern "C" fn(this: *mut HostObject),
}

/// `cdm::ContentDecryptionModule_11` vtable, as published by the CDM instance,
/// in the exact upstream order.
#[repr(C)]
pub struct ClientVtable {
    pub initialize: unsafe extern "C" fn(
        this: *mut std::ffi::c_void,
        allow_distinctive_identifier: bool,
        allow_persistent_state: bool,
        use_hw_secure_codecs: bool,
    ),
    pub get_status_for_policy:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, promise_id: u32, policy: *const Policy),
    pub set_server_certificate:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, promise_id: u32, certificate: *const u8, size: u32),
    pub create_session_and_generate_request: unsafe extern "C" fn(
        this: *mut std::ffi::c_void,
        promise_id: u32,
        session_type: u32,
        init_data_type: u32,
        init_data: *const u8,
        init_data_size: u32,
    ),
    pub load_session: unsafe extern "C" fn(
        this: *mut std::ffi::c_void,
        promise_id: u32,
        session_type: u32,
        session_id: *const u8,
        session_id_size: u32,
    ),
    pub update_session: unsafe extern "C" fn(
        this: *mut std::ffi::c_void,
        promise_id: u32,
        session_id: *const u8,
        session_id_size: u32,
        response: *const u8,
        response_size: u32,
    ),
    pub close_session:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, promise_id: u32, session_id: *const u8, session_id_size: u32),
    pub remove_session:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, promise_id: u32, session_id: *const u8, session_id_size: u32),
    pub timer_expired: unsafe extern "C" fn(this: *mut std::ffi::c_void, context: *mut std::ffi::c_void),
    pub decrypt:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, encrypted: *const InputBuffer2, decrypted: *mut DecryptedBlockObject) -> u32,
    pub initialize_audio_decoder:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, config: *const std::ffi::c_void) -> u32,
    pub initialize_video_decoder:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, config: *const std::ffi::c_void) -> u32,
    pub deinitialize_decoder: unsafe extern "C" fn(this: *mut std::ffi::c_void, stream_type: u32),
    pub reset_decoder: unsafe extern "C" fn(this: *mut std::ffi::c_void, stream_type: u32),
    pub decrypt_and_decode_frame:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, encrypted: *const InputBuffer2, video_frame: *mut std::ffi::c_void) -> u32,
    pub decrypt_and_decode_samples:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, encrypted: *const InputBuffer2, audio_frames: *mut std::ffi::c_void) -> u32,
    pub on_platform_challenge_response:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, response: *const std::ffi::c_void),
    pub on_query_output_protection_status:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, result: u32, link_mask: u32, output_protection_mask: u32),
    pub on_storage_id:
        unsafe extern "C" fn(this: *mut std::ffi::c_void, version: u32, storage_id: *const u8, storage_id_size: u32),
    pub destroy: unsafe extern "C" fn(this: *mut std::ffi::c_void),
}

/// View of a CDM instance: its vtable pointer lives in the first word.
#[repr(C)]
pub struct CdmObject {
    pub vtable: *const ClientVtable,
}
