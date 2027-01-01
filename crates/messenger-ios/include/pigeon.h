// The Rust half of Pigeon. See crates/messenger-ios/src/lib.rs.
#pragma once
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>

char *_Nullable pigeon_ask(const uint8_t *_Nonnull question, size_t length);
void pigeon_free(char *_Nullable answer);

enum { PIGEON_STICKER_MAX_SIDE = 480, PIGEON_STICKER_MAX_WEBP_BYTES = 8 * 1024 * 1024 };
// Lossless still WebP from tightly packed RGBA8888, exactly width * height * 4 bytes.
// Both sides must be 1...480. Set premultiplied for CoreGraphics RGBA; RGB must not exceed A.
// The caller owns both buffers, which must not overlap and are borrowed only until return.
// Capacity must be 1...PIGEON_STICKER_MAX_WEBP_BYTES. Returns the written byte count, or 0
// for invalid input, too little room or encoding failure. Discard output on 0. No file access.
size_t pigeon_sticker_webp(const uint8_t *_Nullable rgba, size_t length, uint32_t width, uint32_t height,
                           bool premultiplied, uint8_t *_Nullable out, size_t capacity);

// JSON controls: outgoing open / enter require consent:true and return a nonzero handle.
// open with calls:null only listens; no PCM is accepted before answer with consent:true.
// Other controls require that exact handle: news, people, invite, answer, mute, camera, moved, leave.
// Call off the UI/audio thread; free the JSON reply with pigeon_free.
char *_Nullable pigeon_call_ask(const uint8_t *_Nonnull question, size_t length);
// Releases only this handle. Safe after leave, and safe for stale handles.
void pigeon_call_end(uint64_t handle);
// Signed, native-endian PCM, 48 kHz mono; at most 48,000 samples per callback.
// said wipes captured samples after use; play returns silence when there is no call.
void pigeon_call_said(uint64_t handle, int16_t *_Nonnull samples, size_t count);
void pigeon_call_play(uint64_t handle, int16_t *_Nonnull samples, size_t count);
// H.264 Annex B access units, at most 1 MiB; timestamps are in 90 kHz units.
void pigeon_call_show(uint64_t handle, const uint8_t *_Nonnull bytes, size_t length, uint64_t ticks90k);
uint32_t pigeon_call_rate(uint64_t handle);
bool pigeon_call_wants_refresh(uint64_t handle);
// Direct calls only. LE header: u64 ticks90k, u32 flags (bit0 fresh, bit1 whole), u32 reserved=0,
// then Annex B bytes. 0 means none. If too small, return required size, drop AU and request refresh.
size_t pigeon_call_seen(uint64_t handle, uint8_t *_Nonnull out, size_t capacity, uint32_t wait_ms);
void pigeon_call_refresh(uint64_t handle);
