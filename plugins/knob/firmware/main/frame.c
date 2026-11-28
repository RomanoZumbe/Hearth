// Hearth knob protocol framing: COBS + CRC-16/CCITT-FALSE. See frame.h and ../PROTOCOL.md.
#include "frame.h"

#include <string.h>

uint16_t frame_crc16(const uint8_t *data, size_t len) {
    uint16_t crc = 0xFFFF;
    for (size_t i = 0; i < len; i++) {
        crc ^= (uint16_t)data[i] << 8;
        for (int b = 0; b < 8; b++) crc = (crc & 0x8000) ? (uint16_t)((crc << 1) ^ 0x1021) : (uint16_t)(crc << 1);
    }
    return crc;
}

size_t frame_max_encoded(size_t len) {
    size_t raw = len + 4; // version, type, crc
    return raw + raw / 254 + 2;
}

/** COBS-encode `n` bytes of `in` into `out`; returns the encoded length (no delimiter). */
static size_t cobs_encode(const uint8_t *in, size_t n, uint8_t *out) {
    size_t code_at = 0, o = 1;
    uint8_t code = 1;
    for (size_t i = 0; i < n; i++) {
        if (in[i] == 0) {
            out[code_at] = code;
            code_at = o++;
            code = 1;
        } else {
            out[o++] = in[i];
            if (++code == 0xFF) {
                out[code_at] = code;
                code_at = o++;
                code = 1;
            }
        }
    }
    out[code_at] = code;
    return o;
}

/** COBS-decode in place; returns the decoded length, or (size_t)-1 when malformed. */
static size_t cobs_decode(uint8_t *buf, size_t n) {
    size_t i = 0, o = 0;
    while (i < n) {
        uint8_t code = buf[i++];
        if (code == 0) return (size_t)-1;
        for (uint8_t k = 1; k < code; k++) {
            if (i >= n) return (size_t)-1;
            buf[o++] = buf[i++];
        }
        if (code != 0xFF && i < n) buf[o++] = 0;
    }
    return o;
}

size_t frame_encode(uint8_t type, const uint8_t *payload, size_t len, uint8_t *out) {
    // build the raw packet at the end of `out`, encode it to the front (COBS output never
    // overtakes its input when the input sits at least the overhead further back)
    size_t raw_len = len + 4, max = frame_max_encoded(len);
    uint8_t *raw = out + (max - raw_len);
    raw[0] = FRAME_VERSION;
    raw[1] = type;
    if (len) memmove(raw + 2, payload, len);
    uint16_t crc = frame_crc16(raw, len + 2);
    raw[len + 2] = (uint8_t)(crc & 0xFF);
    raw[len + 3] = (uint8_t)(crc >> 8);
    size_t n = cobs_encode(raw, raw_len, out);
    out[n++] = 0;
    return n;
}

bool frame_decode(uint8_t *buf, size_t n, uint8_t *type, uint8_t **payload, size_t *len) {
    size_t d = cobs_decode(buf, n);
    if (d == (size_t)-1 || d < 4) return false;
    if (buf[0] != FRAME_VERSION) return false;
    uint16_t crc = (uint16_t)(buf[d - 2] | (buf[d - 1] << 8));
    if (frame_crc16(buf, d - 2) != crc) return false;
    *type = buf[1];
    *payload = buf + 2;
    *len = d - 4;
    return true;
}

void frame_rx_init(frame_rx_t *rx, uint8_t *buf, size_t cap) {
    rx->buf = buf;
    rx->cap = cap;
    rx->n = 0;
    rx->overflow = false;
    rx->bad = 0;
}

void frame_rx_feed(frame_rx_t *rx, const uint8_t *data, size_t n, frame_cb cb, void *ctx) {
    for (size_t i = 0; i < n; i++) {
        uint8_t c = data[i];
        if (c != 0) {
            if (rx->n < rx->cap) rx->buf[rx->n++] = c;
            else rx->overflow = true;
            continue;
        }
        if (rx->n > 0) {
            uint8_t type, *payload;
            size_t len;
            if (!rx->overflow && frame_decode(rx->buf, rx->n, &type, &payload, &len)) cb(type, payload, len, ctx);
            else rx->bad++;
        }
        rx->n = 0;
        rx->overflow = false;
    }
}

void frame_put_blob_header(uint8_t *p, uint8_t kind, uint16_t id, uint32_t offset, uint32_t total) {
    p[0] = kind;
    p[1] = (uint8_t)id;
    p[2] = (uint8_t)(id >> 8);
    for (int i = 0; i < 4; i++) p[3 + i] = (uint8_t)(offset >> (8 * i));
    for (int i = 0; i < 4; i++) p[7 + i] = (uint8_t)(total >> (8 * i));
}

void frame_get_blob_header(const uint8_t *p, uint8_t *kind, uint16_t *id, uint32_t *offset, uint32_t *total) {
    *kind = p[0];
    *id = (uint16_t)(p[1] | (p[2] << 8));
    *offset = (uint32_t)p[3] | ((uint32_t)p[4] << 8) | ((uint32_t)p[5] << 16) | ((uint32_t)p[6] << 24);
    *total = (uint32_t)p[7] | ((uint32_t)p[8] << 8) | ((uint32_t)p[9] << 16) | ((uint32_t)p[10] << 24);
}
