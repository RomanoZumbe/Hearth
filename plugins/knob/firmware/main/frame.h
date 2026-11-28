// Hearth knob protocol framing (see ../PROTOCOL.md): pure C, no ESP-IDF, so the same code is
// compiled for the host in tests (tools/knob/test_frame.c).
//
// A packet is  [version][type][payload...][crc16 lo][crc16 hi]  (CRC-16/CCITT-FALSE over
// version, type and payload), COBS-encoded so it contains no zero byte, then followed by one
// 0x00 delimiter. A receiver resynchronises at the next 0x00, so line noise, boot messages from
// the ROM or a half-received packet cost at most that one packet.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define FRAME_VERSION 1

enum frame_type {
    FRAME_MSG = 0x01,  // payload: a UTF-8 JSON object with a "t" field
    FRAME_BLOB = 0x02, // payload: kind u8, id u16, offset u32, total u32 (LE), then data
    FRAME_LOG = 0x03,  // payload: UTF-8 text (device logs, knob → host only)
};

enum blob_kind {
    BLOB_COVER = 1,    // host → knob: cover image, RGB565 little-endian
    BLOB_SNAPSHOT = 2, // knob → host: screen contents, RGB565 little-endian
};

#define BLOB_HEADER 11

uint16_t frame_crc16(const uint8_t *data, size_t len);

/** Worst-case encoded size (COBS overhead + delimiter) for a payload of `len` bytes. */
size_t frame_max_encoded(size_t len);

/** Encode one packet into `out` (at least frame_max_encoded(len) bytes), delimiter included.
 *  Returns the number of bytes written. */
size_t frame_encode(uint8_t type, const uint8_t *payload, size_t len, uint8_t *out);

/** COBS-decode one frame (without its 0x00 delimiter) and check version and CRC. On success
 *  sets type, payload (pointing into `buf`, which is decoded in place) and len. */
bool frame_decode(uint8_t *buf, size_t n, uint8_t *type, uint8_t **payload, size_t *len);

/** A streaming receiver: feed bytes, get whole frames. */
typedef struct {
    uint8_t *buf;
    size_t cap, n;
    bool overflow;
    uint32_t bad; // frames dropped (CRC, version, size)
} frame_rx_t;

typedef void (*frame_cb)(uint8_t type, uint8_t *payload, size_t len, void *ctx);

void frame_rx_init(frame_rx_t *rx, uint8_t *buf, size_t cap);
void frame_rx_feed(frame_rx_t *rx, const uint8_t *data, size_t n, frame_cb cb, void *ctx);

/** Little-endian helpers for blob headers. */
void frame_put_blob_header(uint8_t *p, uint8_t kind, uint16_t id, uint32_t offset, uint32_t total);
void frame_get_blob_header(const uint8_t *p, uint8_t *kind, uint16_t *id, uint32_t *offset, uint32_t *total);
