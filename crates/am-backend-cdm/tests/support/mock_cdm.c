/*
 * Mock Widevine CDM used by the am-backend-cdm integration tests.
 *
 * It implements the same C ABI (interface version 11) that a real
 * libwidevinecdm.so exports, with vtable layouts mirroring cdm.rs — which in
 * turn mirrors Chromium's content_decryption_module.h (repository
 * chromium/cdm). The tests compile this into a shared library and load it
 * through the production loader, so the entire host/callback/decrypt path is
 * exercised without a real CDM.
 *
 * Behaviour is intentionally trivial: the "license" is a raw 16-byte key sent
 * back by the license server, and decryption is a XOR stream cipher over that
 * key. The bridge treats the CDM as a black box either way.
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { uint32_t crypt_byte_block; uint32_t skip_byte_block; } Pattern;
typedef struct { uint32_t clear_bytes; uint32_t cipher_bytes; } SubsampleEntry;

/* Field order must mirror InputBuffer2 in cdm.rs (sizeof == 64). */
typedef struct {
    const uint8_t* data;
    uint32_t data_size;
    uint32_t encryption_scheme;
    const uint8_t* key_id;
    uint32_t key_id_size;
    uint32_t pad1;
    const uint8_t* iv;
    uint32_t iv_size;
    uint32_t pad2;
    const SubsampleEntry* subsamples;
    uint32_t num_subsamples;
    uint32_t pad3;
    Pattern pattern;
    int64_t timestamp;
} InputBuffer2;

typedef struct {
    const uint8_t* key_id;
    uint32_t key_id_size;
    uint32_t status;
    uint32_t system_code;
} KeyInformation;

/* cdm::Buffer: host-implemented allocator object. */
typedef struct BufferObject BufferObject;
typedef struct {
    void (*destroy)(BufferObject*);
    uint32_t (*capacity)(const BufferObject*);
    uint8_t* (*data)(BufferObject*);
    void (*set_size)(BufferObject*, uint32_t);
    uint32_t (*size)(const BufferObject*);
} BufferVtable;

struct BufferObject { const BufferVtable* vtable; uint8_t* bytes; uint32_t capacity; uint32_t size; };

/* cdm::DecryptedBlock: host-implemented, filled in by the CDM. */
typedef struct DecryptedBlockObject DecryptedBlockObject;
typedef struct {
    void (*set_decrypted_buffer)(DecryptedBlockObject*, BufferObject*);
    BufferObject* (*decrypted_buffer)(DecryptedBlockObject*);
    void (*set_timestamp)(DecryptedBlockObject*, int64_t);
    int64_t (*timestamp)(const DecryptedBlockObject*);
} DecryptedBlockVtable;

struct DecryptedBlockObject { const DecryptedBlockVtable* vtable; BufferObject* buffer; int64_t timestamp; };

/* Host object and vtable: field order must mirror HostVtable in cdm.rs. */
typedef struct HostObject HostObject;

typedef struct {
    BufferObject* (*allocate)(HostObject*, uint32_t capacity);
    void (*set_timer)(HostObject*, int64_t, void*);
    double (*get_current_wall_time)(HostObject*);
    void (*on_initialized)(HostObject*, _Bool);
    void (*on_resolve_key_status_promise)(HostObject*, uint32_t, uint32_t);
    void (*on_resolve_new_session_promise)(HostObject*, uint32_t, const uint8_t*, uint32_t);
    void (*on_resolve_promise)(HostObject*, uint32_t);
    void (*on_reject_promise)(HostObject*, uint32_t, uint32_t, uint32_t, const uint8_t*, uint32_t);
    void (*on_session_message)(HostObject*, const uint8_t*, uint32_t, uint32_t, const uint8_t*, uint32_t);
    void (*on_session_keys_change)(HostObject*, const uint8_t*, uint32_t, _Bool,
                                   const KeyInformation*, uint32_t);
    void (*on_expiration_change)(HostObject*, const uint8_t*, uint32_t, double);
    void (*on_session_closed)(HostObject*, const uint8_t*, uint32_t);
    void (*send_platform_challenge)(HostObject*, const uint8_t*, uint32_t, const uint8_t*, uint32_t);
    void (*enable_output_protection)(HostObject*, uint32_t);
    void (*query_output_protection_status)(HostObject*);
    void (*on_deferred_initialization_done)(HostObject*, uint32_t, uint32_t);
    void* (*create_file_io)(HostObject*, void* client);
    void (*request_storage_id)(HostObject*, uint32_t);
    void (*report_metrics)(HostObject*, uint32_t, uint64_t);
    void (*destructor)(HostObject*);
} HostVtable;

struct HostObject { const HostVtable* vtable; void* context; };

/* Client vtable: field order must mirror ClientVtable in cdm.rs. */
typedef struct {
    void (*initialize)(void*, _Bool, _Bool, _Bool);
    void (*get_status_for_policy)(void*, uint32_t, const void*);
    void (*set_server_certificate)(void*, uint32_t, const uint8_t*, uint32_t);
    void (*create_session_and_generate_request)(void*, uint32_t, uint32_t, uint32_t,
                                                const uint8_t*, uint32_t);
    void (*load_session)(void*, uint32_t, uint32_t, const uint8_t*, uint32_t);
    void (*update_session)(void*, uint32_t, const uint8_t*, uint32_t,
                           const uint8_t*, uint32_t);
    void (*close_session)(void*, uint32_t, const uint8_t*, uint32_t);
    void (*remove_session)(void*, uint32_t, const uint8_t*, uint32_t);
    void (*timer_expired)(void*, void*);
    uint32_t (*decrypt)(void*, const InputBuffer2*, DecryptedBlockObject*);
    uint32_t (*initialize_audio_decoder)(void*, const void*);
    uint32_t (*initialize_video_decoder)(void*, const void*);
    void (*deinitialize_decoder)(void*, uint32_t);
    void (*reset_decoder)(void*, uint32_t);
    uint32_t (*decrypt_and_decode_frame)(void*, const InputBuffer2*, void*);
    uint32_t (*decrypt_and_decode_samples)(void*, const InputBuffer2*, void*);
    void (*on_platform_challenge_response)(void*, const void*);
    void (*on_query_output_protection_status)(void*, uint32_t, uint32_t, uint32_t);
    void (*on_storage_id)(void*, uint32_t, const uint8_t*, uint32_t);
    void (*destroy)(void*);
} ClientVtable;

typedef struct { const ClientVtable* vtable; } CdmObject;

typedef struct {
    CdmObject base;
    HostObject* host;
    uint8_t key[16];
    int has_key;
    uint8_t init_data[4096];
    uint32_t init_data_size;
    char session_id[16];
    uint32_t next_session;
} MockCdm;

static const HostVtable* host_vt(const MockCdm* cdm) { return cdm->host->vtable; }

static void mock_initialize(void* self, _Bool allow_distinctive_identifier,
                            _Bool allow_persistent_state, _Bool use_hw_secure_codecs) {
    (void)allow_distinctive_identifier; (void)allow_persistent_state; (void)use_hw_secure_codecs;
    MockCdm* cdm = self;
    host_vt(cdm)->on_initialized(cdm->host, 1);
}

static void mock_create_session(void* self, uint32_t promise_id, uint32_t session_type,
                                uint32_t init_data_type, const uint8_t* init_data,
                                uint32_t size) {
    (void)session_type; (void)init_data_type;
    MockCdm* cdm = self;
    cdm->init_data_size = size > sizeof(cdm->init_data) ? sizeof(cdm->init_data) : size;
    memcpy(cdm->init_data, init_data, cdm->init_data_size);
    /* A new session starts without keys; each session must be licensed. */
    cdm->has_key = 0;
    snprintf(cdm->session_id, sizeof(cdm->session_id), "mock-%u", ++cdm->next_session);

    host_vt(cdm)->on_session_message(
        cdm->host,
        (const uint8_t*)cdm->session_id, (uint32_t)strlen(cdm->session_id),
        0 /* kLicenseRequest */, cdm->init_data, cdm->init_data_size);
    host_vt(cdm)->on_resolve_new_session_promise(
        cdm->host, promise_id,
        (const uint8_t*)cdm->session_id, (uint32_t)strlen(cdm->session_id));
}

static void mock_update_session(void* self, uint32_t promise_id, const uint8_t* sid,
                                uint32_t sid_size, const uint8_t* response,
                                uint32_t size) {
    (void)sid; (void)sid_size;
    MockCdm* cdm = self;
    if (size != 16) {
        const char* msg = "bad license size";
        host_vt(cdm)->on_reject_promise(cdm->host, promise_id, 0 /* TypeError */, 42,
                                        (const uint8_t*)msg, (uint32_t)strlen(msg));
        return;
    }
    memcpy(cdm->key, response, 16);
    cdm->has_key = 1;

    KeyInformation info = { cdm->key, 16, 0 /* kUsable */, 0 };
    host_vt(cdm)->on_session_keys_change(
        cdm->host, (const uint8_t*)cdm->session_id, (uint32_t)strlen(cdm->session_id),
        1, &info, 1);
    host_vt(cdm)->on_resolve_promise(cdm->host, promise_id);
}

static void mock_close_session(void* self, uint32_t promise_id, const uint8_t* sid,
                               uint32_t sid_size) {
    (void)sid; (void)sid_size;
    MockCdm* cdm = self;
    cdm->has_key = 0;
    host_vt(cdm)->on_session_keys_change(
        cdm->host, (const uint8_t*)cdm->session_id, (uint32_t)strlen(cdm->session_id),
        0, NULL, 0);
    host_vt(cdm)->on_resolve_promise(cdm->host, promise_id);
    host_vt(cdm)->on_session_closed(
        cdm->host, (const uint8_t*)cdm->session_id, (uint32_t)strlen(cdm->session_id));
}

static uint32_t mock_decrypt(void* self, const InputBuffer2* in, DecryptedBlockObject* out) {
    MockCdm* cdm = self;
    if (!cdm->has_key) return 2; /* kNoKey */
    if (in->data_size == 0 || in->iv_size == 0) return 4; /* kDecryptError */

    /* Allocate the output buffer through the host, exactly like the real CDM. */
    BufferObject* buffer = host_vt(cdm)->allocate(cdm->host, in->data_size);
    if (!buffer) return 4;

    /* XOR stream cipher keyed by the "license" and the IV, so tests prove the
     * full buffer path (data, iv, sizes) crosses the FFI intact. */
    uint8_t stream = 0;
    for (uint32_t i = 0; i < in->iv_size; i++) stream ^= in->iv[i];
    uint8_t* dest = buffer->vtable->data(buffer);
    for (uint32_t i = 0; i < in->data_size; i++)
        dest[i] = in->data[i] ^ cdm->key[i % 16] ^ (uint8_t)(stream + i);
    buffer->vtable->set_size(buffer, in->data_size);

    out->vtable->set_decrypted_buffer(out, buffer);
    out->vtable->set_timestamp(out, in->timestamp);
    return 0; /* kSuccess */
}

static void mock_destroy(void* self) {
    /* The engine calls this on drop; the mock keeps its allocation until the
     * library unloads, which is fine for a test double. */
    (void)self;
}

/* Module-level initialization, required by the CDM ABI before instance
 * creation. A no-op for the mock. */
void InitializeCdmModule_4(void) {}

void DeinitializeCdmModule(void) {}

const char* GetCdmVersion(void) { return "mock-widevine-1.0"; }

static const ClientVtable MOCK_VTABLE = {
    mock_initialize,
    NULL,                            /* get_status_for_policy */
    NULL,                            /* set_server_certificate */
    mock_create_session,
    NULL,                            /* load_session */
    mock_update_session,
    mock_close_session,
    NULL,                            /* remove_session */
    NULL,                            /* timer_expired */
    mock_decrypt,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
    mock_destroy,
};

void* CreateCdmInstance(int version, const char* key_system, uint32_t key_system_size,
                        void* (*get_host)(int, void*), void* user_data) {
    (void)key_system; (void)key_system_size;
    if (version != 11) return NULL;
    HostObject* host = get_host(11, user_data);
    if (!host) return NULL;
    MockCdm* cdm = calloc(1, sizeof(MockCdm));
    if (!cdm) return NULL;
    cdm->base.vtable = &MOCK_VTABLE;
    cdm->host = host;
    return cdm;
}
