//! CDM engine: loads a Widevine CDM library, creates an instance, and shuttles
//! callbacks between the CDM's threads and the bridge.
//!
//! The engine is deliberately synchronous: CDM calls (`Initialize`,
//! `CreateSessionAndGenerateRequest`, `UpdateSession`, `Decrypt`) are blocking
//! and serialized behind a mutex, and promise resolution is awaited on a
//! condition variable. Asynchrony lives one layer up in the cipher factory,
//! which awaits the license server between CDM calls.
//!
//! # Loading model
//!
//! The library is `dlopen`ed in-process. No browser process is ever spawned:
//! the CDM runs inside this player the way it runs inside Chromium, and all
//! key material stays inside the CDM. Only the installed browser's CDM library
//! file is touched. `InitializeCdmModule_4` runs before instance creation, as
//! the CDM ABI requires.
//!
//! # Thread safety
//!
//! The CDM may invoke host callbacks on its own threads. Callbacks only touch
//! the shared [`EngineState`] mutex and never dereference the CDM instance, so
//! a callback concurrent with a CDM call from our side is safe.

use crate::cdm::{
    self, BufferObject, ClientVtable, CreateCdmInstanceFn, DecryptedBlockObject, GetCdmHostFn,
    HostObject, HostVtable, KeyInformation, CDM_INTERFACE_VERSION, KEY_SYSTEM_WIDEVINE,
};
use crate::error::{CdmError, Result};
use libloading::Library;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

/// How long to wait for a CDM promise or session message before giving up.
pub(crate) const CALLBACK_TIMEOUT: Duration = Duration::from_secs(10);

/// Paths probed for the CDM library when no explicit path is configured.
pub fn default_cdm_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Ok(from_env) = std::env::var("AM_CDM_PATH") {
        paths.push(PathBuf::from(from_env));
    }

    for base in [
        "/opt/google/chrome",
        "/opt/google/chrome-beta",
        "/opt/google/chrome-unstable",
        "/usr/lib/chromium",
        "/usr/lib/chromium-browser",
        "/snap/chromium/current/usr/lib/chromium-browser",
        "/snap/chromium/current/usr/lib/chromium",
        "/var/lib/flatpak/app/com.google.Chrome/current/active/files/chrome",
    ] {
        paths.push(PathBuf::from(base).join("libwidevinecdm.so"));
    }

    // Firefox and Chrome's component updater also ship the CDM into profile
    // directories; those copies work just as well.
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        let mut profile_candidates: Vec<PathBuf> = Vec::new();
        let platform_dir = if cfg!(target_arch = "aarch64") {
            "linux_arm64"
        } else {
            "linux_x64"
        };

        for chrome_dir in [
            ".config/google-chrome/WidevineCdm",
            ".config/google-chrome-beta/WidevineCdm",
            ".config/chromium/WidevineCdm",
        ] {
            let config = home.join(chrome_dir);
            if let Ok(entries) = std::fs::read_dir(&config) {
                for entry in entries.flatten() {
                    let version_dir = entry.path();
                    profile_candidates.push(
                        version_dir
                            .join("_platform_specific")
                            .join(platform_dir)
                            .join("libwidevinecdm.so"),
                    );
                    profile_candidates.push(version_dir.join("libwidevinecdm.so"));
                }
            }
        }

        for firefox_root in [".config/mozilla/firefox", ".mozilla/firefox"] {
            if let Ok(firefox) = std::fs::read_dir(home.join(firefox_root)) {
                for profile in firefox.flatten() {
                    let gmp = profile.path().join("gmp-widevinecdm");
                    if let Ok(versions) = std::fs::read_dir(&gmp) {
                        profile_candidates.extend(
                            versions
                                .flatten()
                                .map(|entry| entry.path().join("libwidevinecdm.so")),
                        );
                    }
                }
            }
        }

        profile_candidates.sort();
        paths.extend(profile_candidates);
    }

    paths
}

/// Callbacks the CDM can send while a session is live.
#[derive(Debug, Clone)]
pub enum SessionCallback {
    /// A license (or individualization) request must be sent to the server.
    Message {
        session_id: String,
        message_type: u32,
        message: Vec<u8>,
    },
    /// Key statuses changed; `usable` keys are ready for decryption.
    KeysChange {
        session_id: String,
        new_usable_key: bool,
        usable: usize,
    },
    /// The session was closed by the CDM.
    Closed { session_id: String },
}

/// How a pending promise ended up.
#[derive(Debug)]
enum PromiseOutcome {
    NewSession(String),
    Resolved,
    Rejected { exception: u32, system_code: u32 },
}

#[derive(Default)]
struct EngineState {
    next_promise_id: u32,
    /// Promise id -> outcome, inserted by the host callbacks.
    outcomes: HashMap<u32, PromiseOutcome>,
    /// Session messages and key changes, consumed by the session driver.
    callbacks: Vec<SessionCallback>,
    /// Result of `OnInitialized`, waited on by `CdmEngine::initialize`.
    initialized: Option<bool>,
    /// Usable key counts per session.
    usable_keys: HashMap<String, usize>,
}

/// Shared engine internals: referenced by the CDM through the host object, so
/// it must outlive any stack movement of [`CdmEngine`] itself.
struct Inner {
    _library: Library,
    instance: Mutex<*mut c_void>,
    state: Mutex<EngineState>,
    signal: Condvar,
}

unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

/// A loaded CDM instance speaking CDM interface 11.
///
// `CdmEngine` is a handle: the raw pointers it holds are only dereferenced
// through `Inner`'s locks or are engine-private allocations freed in `Drop`.
// Sharing the handle across threads is safe, matching the CDM's own contract.
pub struct CdmEngine {
    inner: Arc<Inner>,
    client: *const ClientVtable,
    /// Heap-allocated host object the CDM holds a pointer to. The CDM stores
    /// `user_data` for every future callback, so both the object and its
    /// context box live exactly as long as the engine.
    host: *mut HostObject,
    context: *mut ContextBox,
}

unsafe impl Send for CdmEngine {}
unsafe impl Sync for CdmEngine {}

impl Drop for CdmEngine {
    fn drop(&mut self) {
        // Proper shutdown per the CDM contract: `Destroy()` stops the CDM's
        // worker threads (they arm long timers and would otherwise crash
        // during process exit). The host object stays allocated — a lingering
        // CDM thread may still deliver a final callback into it — and the
        // library itself is never unloaded.
        let instance = self.instance_ptr();
        if !instance.is_null() {
            unsafe { ((*self.client).destroy)(instance) };
        }
        // Mark the engine dead so timer threads stop touching the instance.
        // Bump and forget an Arc clone so `Inner` (and the `dlopen`ed
        // `Library`) are never dropped — unloading `libwidevinecdm.so` while
        // its module-level background threads are still running crashes.
        *self
            .inner
            .instance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = std::ptr::null_mut();
        std::mem::forget(unsafe { Box::from_raw(self.host) });
        std::mem::forget(unsafe { Box::from_raw(self.context) });
        std::mem::forget(Arc::clone(&self.inner));
    }
}

impl CdmEngine {
    /// Load the CDM library from `path` and create an instance.
    ///
    /// This does **not** initialize the CDM; call [`CdmEngine::initialize`]
    /// before creating sessions.
    pub fn open(path: &Path) -> Result<Self> {
        let path_str = path.display().to_string();
        let library = unsafe { Library::new(path) }.map_err(|err| CdmError::Load {
            path: path_str.clone(),
            reason: err.to_string(),
        })?;

        // Part of the CDM ABI: module-level initialization must run before any
        // instance is created, or the CDM never completes `Initialize`.
        let initialize_cdm_module: cdm::InitializeCdmModuleFn = unsafe {
            *library
                .get::<cdm::InitializeCdmModuleFn>(b"InitializeCdmModule_4\0")
                .map_err(|err| CdmError::Load {
                    path: path_str.clone(),
                    reason: format!("missing InitializeCdmModule_4 symbol: {err}"),
                })?
        };
        unsafe { initialize_cdm_module() };

        if let Ok(get_version) = unsafe { library.get::<cdm::GetCdmVersionFn>(b"GetCdmVersion\0") } {
            let version = unsafe { std::ffi::CStr::from_ptr(get_version().cast()) }
                .to_string_lossy()
                .into_owned();
            debug!(%version, "Widevine CDM version");
        }

        let create: CreateCdmInstanceFn = unsafe {
            *library
                .get::<CreateCdmInstanceFn>(b"CreateCdmInstance\0")
                .map_err(|err| CdmError::Load {
                    path: path_str.clone(),
                    reason: format!("missing CreateCdmInstance symbol: {err}"),
                })?
        };

        let key_system = KEY_SYSTEM_WIDEVINE.as_bytes();
        let host_vtable: &'static HostVtable = &HOST_VTABLE;
        // The engine does not exist yet (it is being constructed here), so the
        // context is filled in by `initialize` once the engine's address inside
        // its Arc is stable. `CreateCdmInstance` only stores the host object;
        // it does not call the session callbacks before `Initialize` runs.
        let context = Box::into_raw(Box::new(ContextBox(None)));
        let host = Box::into_raw(Box::new(HostObject {
            vtable: host_vtable,
            context: context as *mut c_void,
        }));

        let instance = unsafe {
            create(
                CDM_INTERFACE_VERSION,
                key_system.as_ptr(),
                key_system.len() as u32,
                get_cdm_host as GetCdmHostFn,
                host as *mut c_void,
            )
        };
        if instance.is_null() {
            // SAFETY: both allocations were created above and are unused.
            unsafe {
                drop(Box::from_raw(host));
                drop(Box::from_raw(context));
            }
            return Err(CdmError::UnsupportedVersion {
                path: path_str,
                version: CDM_INTERFACE_VERSION,
            });
        }

        let client = unsafe { &*(*(instance as *mut cdm::CdmObject)).vtable };

        debug!(library = %path_str, "created Widevine CDM instance");

        Ok(Self {
            inner: Arc::new(Inner {
                _library: library,
                instance: Mutex::new(instance),
                state: Mutex::new(EngineState::default()),
                signal: Condvar::new(),
            }),
            client,
            host,
            context,
        })
    }

    /// Locate and open a CDM: `AM_CDM_PATH`, well-known install paths, Chrome's
    /// component-updater profile directory, or Firefox's GMP directory.
    pub fn find() -> Result<Self> {
        for path in default_cdm_paths() {
            if !path.is_file() {
                continue;
            }
            match Self::open(&path) {
                Ok(engine) => return Ok(engine),
                // A library that loads but rejects our interface version may
                // still work from another install; keep probing.
                Err(CdmError::Load { path, reason }) => {
                    warn!(%path, %reason, "CDM library failed to load; trying next candidate");
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(CdmError::NotFound)
    }

    /// Call `Initialize` and wait for `OnInitialized`.
    pub fn initialize(&self) -> Result<()> {
        {
            let mut state = self.lock();
            state.initialized = None;
        }
        // Attach before calling: `OnInitialized` may fire synchronously during
        // the call itself, and the callback needs the engine to report to.
        self.attach_context();
        unsafe {
            ((*self.client).initialize)(self.instance_ptr(), false, false, false);
        }
        self.wait_initialized()
    }

    /// Create a temporary session and generate a license request from
    /// `init_data` (a Widevine PSSH box). Returns the session id.
    pub fn create_session(&self, init_data: &[u8]) -> Result<String> {
        let promise = self.next_promise();

        unsafe {
            ((*self.client).create_session_and_generate_request)(
                self.instance_ptr(),
                promise,
                cdm::session_type::TEMPORARY,
                cdm::init_data_type::CENC,
                init_data.as_ptr(),
                init_data.len() as u32,
            );
        }

        match self.wait_promise(promise)? {
            PromiseOutcome::NewSession(session_id) => Ok(session_id),
            PromiseOutcome::Resolved => Err(CdmError::Cdm(
                "session creation resolved without a session id".to_string(),
            )),
            PromiseOutcome::Rejected { exception, system_code } => {
                Err(CdmError::Rejected { error: exception, system_code })
            }
        }
    }

    /// Feed a license response into the session and wait for the update promise.
    pub fn update_session(&self, session_id: &str, response: &[u8]) -> Result<()> {
        let promise = self.next_promise();

        unsafe {
            ((*self.client).update_session)(
                self.instance_ptr(),
                promise,
                session_id.as_ptr(),
                session_id.len() as u32,
                response.as_ptr(),
                response.len() as u32,
            );
        }

        match self.wait_promise(promise)? {
            PromiseOutcome::Rejected { exception, system_code } => {
                Err(CdmError::Rejected { error: exception, system_code })
            }
            _ => Ok(()),
        }
    }

    /// Close a session. Failures are ignored: this runs on drop paths too.
    pub fn close_session(&self, session_id: &str) {
        let promise = self.next_promise();
        unsafe {
            ((*self.client).close_session)(
                self.instance_ptr(),
                promise,
                session_id.as_ptr(),
                session_id.len() as u32,
            );
        }
        let _ = self.wait_promise(promise);
    }

    /// Take the next pending session callback, waiting up to the timeout.
    pub fn next_callback(&self, timeout: Duration) -> Option<SessionCallback> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            if !state.callbacks.is_empty() {
                return Some(state.callbacks.remove(0));
            }
            if Instant::now() >= deadline {
                return None;
            }
            state = self.wait_while(state, deadline);
        }
    }

    /// Number of currently usable keys for `session_id`.
    pub fn usable_key_count(&self, session_id: &str) -> usize {
        self.lock().usable_keys.get(session_id).copied().unwrap_or(0)
    }

    /// Wait until the session has at least one usable key.
    pub fn wait_for_usable_key(&self, session_id: &str, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        while state.usable_keys.get(session_id).copied().unwrap_or(0) == 0 {
            if Instant::now() >= deadline {
                return Err(CdmError::Timeout(format!(
                    "no usable key for session {session_id} after {timeout:?}"
                )));
            }
            state = self.wait_while(state, deadline);
        }
        Ok(())
    }

    /// Decrypt one sample, returning the decrypted bytes.
    ///
    /// The CDM allocates the output buffer through the host's `Allocate`,
    /// decrypts into it, and hands it back via the `DecryptedBlock` the host
    /// passes in; the buffer is destroyed here after copying.
    pub fn decrypt(&self, input: &cdm::InputBuffer2) -> Result<Vec<u8>> {
        let mut block = DecryptedBlockImpl::new();
        let status = unsafe {
            ((*self.client).decrypt)(
                self.instance_ptr(),
                input,
                block.as_mut_ptr(),
            )
        };
        if status != cdm::status::SUCCESS {
            return Err(CdmError::Cdm(format!(
                "Decrypt failed: {} ({status})",
                cdm::status::name(status)
            )));
        }

        let buffer = block.take_buffer().ok_or_else(|| {
            CdmError::Cdm("Decrypt succeeded but attached no output buffer".to_string())
        })?;
        let decrypted = unsafe { buffer_bytes(buffer) }.to_vec();
        // The Buffer came from our own allocator (`new_buffer`): destroy it
        // through `buffer_destroy` so both the backing byte Vec and the
        // `BufferObject` itself are reclaimed.
        unsafe { buffer_destroy(buffer) };
        Ok(decrypted)
    }

    // ---- internals ---------------------------------------------------------

    fn lock(&self) -> MutexGuard<'_, EngineState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn wait_while<'a>(
        &self,
        state: MutexGuard<'a, EngineState>,
        deadline: Instant,
    ) -> MutexGuard<'a, EngineState> {
        let now = Instant::now();
        if now >= deadline {
            return state;
        }
        self.inner
            .signal
            .wait_timeout(state, deadline.saturating_duration_since(now))
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0
    }

    fn instance_ptr(&self) -> *mut c_void {
        *self
            .inner
            .instance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn next_promise(&self) -> u32 {
        let mut state = self.lock();
        let id = state.next_promise_id;
        state.next_promise_id = state.next_promise_id.wrapping_add(1);
        id
    }

    /// Point the host object's context at this engine, once `self` has a stable
    /// address inside its `Arc`.
    fn attach_context(&self) {
        let engine = Arc::as_ptr(&self.inner);
        // SAFETY: `self.context` was allocated in `open` and freed in `Drop`.
        unsafe {
            (*self.context).0 = Some(engine as *mut c_void);
        }
    }

    fn wait_initialized(&self) -> Result<()> {
        let deadline = Instant::now() + CALLBACK_TIMEOUT;
        let mut state = self.lock();
        loop {
            match state.initialized {
                Some(true) => return Ok(()),
                Some(false) => {
                    return Err(CdmError::Cdm(
                        "CDM reported failed initialization".to_string(),
                    ))
                }
                None => {}
            }
            if Instant::now() >= deadline {
                return Err(CdmError::Timeout("OnInitialized never arrived".to_string()));
            }
            state = self.wait_while(state, deadline);
        }
    }

    fn wait_promise(&self, promise_id: u32) -> Result<PromiseOutcome> {
        let deadline = Instant::now() + CALLBACK_TIMEOUT;
        let mut state = self.lock();
        loop {
            if let Some(outcome) = state.outcomes.remove(&promise_id) {
                return Ok(outcome);
            }
            if Instant::now() >= deadline {
                return Err(CdmError::Timeout(format!(
                    "promise {promise_id} never resolved"
                )));
            }
            state = self.wait_while(state, deadline);
        }
    }
}

/// The host object handed to `CreateCdmInstance` exists before `CdmEngine`
/// does, so its context is filled in lazily by [`CdmEngine::initialize`] once
/// the engine's address is stable.
struct ContextBox(Option<*mut c_void>);

// ---- Buffer and DecryptedBlock implementations ------------------------------

/// Run a callback body without letting a panic unwind across the C boundary.
macro_rules! host_body {
    ($this:ident, $body:block) => {{
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let $this = $this;
            $body
        }));
        if result.is_err() {
            tracing::error!("panic in CDM host callback (suppressed)");
        }
    }};
}

static BUFFER_VTABLE: cdm::BufferVtable = cdm::BufferVtable {
    destroy: buffer_destroy,
    capacity: buffer_capacity,
    data: buffer_data,
    set_size: buffer_set_size,
    size: buffer_size,
};

static DECRYPTED_BLOCK_VTABLE: cdm::DecryptedBlockVtable = cdm::DecryptedBlockVtable {
    set_decrypted_buffer: block_set_decrypted_buffer,
    decrypted_buffer: block_decrypted_buffer,
    set_timestamp: block_set_timestamp,
    timestamp: block_timestamp,
};

/// Allocate a CDM output buffer: what the host's `Allocate` returns.
fn new_buffer(capacity: u32) -> *mut BufferObject {
    let mut bytes: Vec<u8> = vec![0; capacity as usize];
    let data = bytes.as_mut_ptr();
    // The allocation now belongs to the BufferObject; freed in `buffer_destroy`.
    std::mem::forget(bytes);
    Box::into_raw(Box::new(BufferObject {
        vtable: &BUFFER_VTABLE,
        bytes: data,
        capacity,
        size: 0,
    }))
}

/// Read a buffer's contents (used after a successful `Decrypt`).
///
/// # Safety
/// `buffer` must be a live object returned by [`new_buffer`].
unsafe fn buffer_bytes<'a>(buffer: *mut BufferObject) -> &'a [u8] {
    unsafe {
        let buffer = &*buffer;
        std::slice::from_raw_parts(buffer.bytes, buffer.size as usize)
    }
}

unsafe extern "C" fn buffer_destroy(this: *mut BufferObject) {
    host_body!(this, {
        unsafe {
            // Reclaim the byte allocation and the box.
            if !(*this).bytes.is_null() {
                let capacity = (*this).capacity as usize;
                drop(Vec::from_raw_parts((*this).bytes, capacity, capacity));
            }
            drop(Box::from_raw(this));
        }
    });
}

unsafe extern "C" fn buffer_capacity(this: *const BufferObject) -> u32 {
    unsafe { (*this).capacity }
}

unsafe extern "C" fn buffer_data(this: *mut BufferObject) -> *mut u8 {
    unsafe { (*this).bytes }
}

unsafe extern "C" fn buffer_set_size(this: *mut BufferObject, size: u32) {
    unsafe { (*this).size = size.min((*this).capacity) };
}

unsafe extern "C" fn buffer_size(this: *const BufferObject) -> u32 {
    unsafe { (*this).size }
}

/// Host-implemented `DecryptedBlock` passed to the CDM's `Decrypt`.
struct DecryptedBlockImpl {
    object: Box<DecryptedBlockObject>,
}

impl DecryptedBlockImpl {
    fn new() -> Self {
        Self {
            object: Box::new(DecryptedBlockObject {
                vtable: &DECRYPTED_BLOCK_VTABLE,
                buffer: std::ptr::null_mut(),
                timestamp: 0,
            }),
        }
    }

    fn as_mut_ptr(&mut self) -> *mut DecryptedBlockObject {
        &mut *self.object
    }

    /// Detach the output buffer the CDM attached (if any).
    fn take_buffer(&mut self) -> Option<*mut BufferObject> {
        let buffer = self.object.buffer;
        self.object.buffer = std::ptr::null_mut();
        (!buffer.is_null()).then_some(buffer)
    }
}

unsafe extern "C" fn block_set_decrypted_buffer(this: *mut DecryptedBlockObject, buffer: *mut BufferObject) {
    unsafe { (*this).buffer = buffer };
}

unsafe extern "C" fn block_decrypted_buffer(this: *mut DecryptedBlockObject) -> *mut BufferObject {
    unsafe { (*this).buffer }
}

unsafe extern "C" fn block_set_timestamp(this: *mut DecryptedBlockObject, timestamp: i64) {
    unsafe { (*this).timestamp = timestamp };
}

unsafe extern "C" fn block_timestamp(this: *const DecryptedBlockObject) -> i64 {
    unsafe { (*this).timestamp }
}

// ---- host callbacks --------------------------------------------------------

static HOST_VTABLE: HostVtable = HostVtable {
    allocate,
    set_timer,
    get_current_wall_time,
    on_initialized,
    on_resolve_key_status_promise,
    on_resolve_new_session_promise,
    on_resolve_promise,
    on_reject_promise,
    on_session_message,
    on_session_keys_change,
    on_expiration_change,
    on_session_closed,
    send_platform_challenge,
    enable_output_protection,
    query_output_protection_status,
    on_deferred_initialization_done,
    create_file_io,
    request_storage_id,
    report_metrics,
    destructor,
};

/// `GetCdmHostFunc`: hand the CDM our host object for interface version 11.
unsafe extern "C" fn get_cdm_host(
    host_interface_version: i32,
    user_data: *mut c_void,
) -> *mut c_void {
    if host_interface_version == CDM_INTERFACE_VERSION {
        user_data
    } else {
        std::ptr::null_mut()
    }
}

/// Convert a raw C buffer from the CDM into a borrowed slice.
fn borrowed<'a>(data: *const u8, size: u32) -> &'a [u8] {
    if data.is_null() || size == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data, size as usize) }
    }
}

/// Resolve the engine out of the host object's lazily-filled context.
unsafe fn engine_from_host(this: *mut HostObject) -> Option<&'static Inner> {
    let slot = unsafe { &*((*this).context as *const ContextBox) };
    let engine = slot.0?;
    Some(unsafe { &*(engine as *const Inner) })
}

unsafe extern "C" fn allocate(_this: *mut HostObject, capacity: u32) -> *mut BufferObject {
    new_buffer(capacity)
}

unsafe extern "C" fn set_timer(this: *mut HostObject, delay_ms: i64, context: *mut c_void) {
    // May fire before the engine context is attached (during
    // `CreateCdmInstance`); those timers are housekeeping we can drop.
    let Some(inner) = (unsafe { engine_from_host(this).map(|inner| inner as *const Inner) }) else {
        return;
    };

    // The CDM schedules its own bookkeeping (license renewal, init tasks)
    // through here and waits for `TimerExpired`; run it on a detached thread.
    // NB: the context pointer must be wrapped before the closure — Rust 2021
    // disjoint capture would otherwise capture the raw `*mut c_void` (not Send)
    // instead of the wrapper.
    struct SendPtr(*mut c_void);
    unsafe impl Send for SendPtr {}
    impl SendPtr {
        fn take(self) -> *mut c_void {
            self.0
        }
    }

    let delay = delay_ms.max(0) as u64;
    let context = SendPtr(context);
    // SAFETY: `inner` points into the engine's Arc internals; the thread
    // below owns its own reference via this clone.
    let inner_arc = unsafe { Arc::from_raw(inner) };
    let thread_arc = inner_arc.clone();
    std::mem::forget(inner_arc);

    std::thread::spawn(move || {
        let context = context.take();
        std::thread::sleep(Duration::from_millis(delay));
        let instance = *thread_arc
            .instance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if instance.is_null() {
            return;
        }
        // SAFETY: the CDM instance outlives the engine (the library is never
        // unloaded), and `timer_expired` is the `TimerExpired` slot of the
        // client vtable.
        unsafe {
            let vtable = &*(instance as *mut cdm::CdmObject);
            ((*vtable.vtable).timer_expired)(instance, context);
        }
    });
}

unsafe extern "C" fn get_current_wall_time(_this: *mut HostObject) -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or(0.0)
}

unsafe extern "C" fn on_initialized(this: *mut HostObject, success: bool) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else {
            tracing::warn!("OnInitialized arrived before the engine was attached");
            return;
        };
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.initialized = Some(success);
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_resolve_key_status_promise(
    this: *mut HostObject,
    promise_id: u32,
    _key_status: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .outcomes
            .entry(promise_id)
            .or_insert(PromiseOutcome::Resolved);
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_resolve_new_session_promise(
    this: *mut HostObject,
    promise_id: u32,
    session_id: *const u8,
    session_id_size: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let session_id =
            String::from_utf8_lossy(borrowed(session_id, session_id_size)).into_owned();
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .outcomes
            .insert(promise_id, PromiseOutcome::NewSession(session_id));
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_resolve_promise(this: *mut HostObject, promise_id: u32) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .outcomes
            .entry(promise_id)
            .or_insert(PromiseOutcome::Resolved);
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_reject_promise(
    this: *mut HostObject,
    promise_id: u32,
    exception: u32,
    system_code: u32,
    _error_message: *const u8,
    _error_message_size: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.outcomes.insert(
            promise_id,
            PromiseOutcome::Rejected { exception, system_code },
        );
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_session_message(
    this: *mut HostObject,
    session_id: *const u8,
    session_id_size: u32,
    message_type: u32,
    message: *const u8,
    message_size: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let session_id = String::from_utf8_lossy(borrowed(session_id, session_id_size)).into_owned();
        let message = borrowed(message, message_size).to_vec();
        debug!(%session_id, message_type, bytes = message.len(), "CDM license message");
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.callbacks.push(SessionCallback::Message {
            session_id,
            message_type,
            message,
        });
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_session_keys_change(
    this: *mut HostObject,
    session_id: *const u8,
    session_id_size: u32,
    new_usable_key: bool,
    keys_info: *const KeyInformation,
    keys_info_size: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let session_id = String::from_utf8_lossy(borrowed(session_id, session_id_size)).into_owned();

        let info = if keys_info.is_null() {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(keys_info, keys_info_size as usize) }
        };
        let usable = info
            .iter()
            .filter(|key| key.status == cdm::key_status::USABLE)
            .count();

        debug!(%session_id, usable, new_usable_key, "CDM key status change");
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.usable_keys.insert(session_id.clone(), usable);
        state.callbacks.push(SessionCallback::KeysChange {
            session_id,
            new_usable_key,
            usable,
        });
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn on_expiration_change(
    _this: *mut HostObject,
    _session_id: *const u8,
    _session_id_size: u32,
    _new_expiry: f64,
) {
    // Temporary sessions do not outlive the process; expiry bookkeeping is
    // irrelevant.
}

unsafe extern "C" fn on_session_closed(
    this: *mut HostObject,
    session_id: *const u8,
    session_id_size: u32,
) {
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let session_id = String::from_utf8_lossy(borrowed(session_id, session_id_size)).into_owned();
        let mut state = inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.callbacks.push(SessionCallback::Closed { session_id });
        inner.signal.notify_all();
    });
}

unsafe extern "C" fn send_platform_challenge(
    _this: *mut HostObject,
    _service_id: *const u8,
    _service_id_size: u32,
    _challenge: *const u8,
    _challenge_size: u32,
) {
    // Platform verification is not supported by this host; the CDM treats
    // silence as "challenge cannot be answered" and proceeds at L3.
}

unsafe extern "C" fn enable_output_protection(_this: *mut HostObject, _desired_protection_mask: u32) {
    // HDCP enforcement is a video concern; audio playback needs none.
}

unsafe extern "C" fn query_output_protection_status(this: *mut HostObject) {
    // The CDM requires a reply through `OnQueryOutputProtectionStatus`.
    // Reporting `kQueryFailed` is honest (no HDCP here) and lets the CDM
    // apply its no-protection policy instead of waiting forever.
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let instance = *inner
            .instance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if instance.is_null() {
            return;
        }
        // kQueryFailed = 1, no links, no protection methods.
        unsafe {
            let vtable = &*(instance as *mut cdm::CdmObject);
            ((*vtable.vtable).on_query_output_protection_status)(instance, 1, 0, 0);
        }
    });
}

unsafe extern "C" fn on_deferred_initialization_done(
    _this: *mut HostObject,
    _stream_type: u32,
    _decoder_status: u32,
) {
}

unsafe extern "C" fn create_file_io(_this: *mut HostObject, _client: *mut c_void) -> *mut c_void {
    // No persistent storage: a private-use player keeps nothing on disk, and
    // the CDM copes with a null FileIO by simply not persisting anything.
    std::ptr::null_mut()
}

unsafe extern "C" fn request_storage_id(this: *mut HostObject, version: u32) {
    // Answer with "no storage id available" through the CDM's OnStorageId.
    host_body!(this, {
        let Some(inner) = (unsafe { engine_from_host(this) }) else { return };
        let instance = *inner
            .instance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if instance.is_null() {
            return;
        }
        unsafe {
            let vtable = &*(instance as *mut cdm::CdmObject);
            ((*vtable.vtable).on_storage_id)(instance, version, std::ptr::null(), 0);
        }
    });
}

unsafe extern "C" fn report_metrics(_this: *mut HostObject, _metric_name: u32, _value: u64) {}

unsafe extern "C" fn destructor(_this: *mut HostObject) {}
