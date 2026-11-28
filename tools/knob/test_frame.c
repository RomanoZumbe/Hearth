// Host test of the knob firmware's framing (plugins/knob/firmware/main/frame.c), built with
// the host's C compiler by test_proto.py. Self-checks round trips, damage detection and
// resynchronisation, then prints the encoding of fixed vectors as hex, one per line, so the
// Python implementation (knobctl.py) can be compared byte for byte.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "frame.h"

static int fails;
#define CHECK(c, msg) do { if (!(c)) { fprintf(stderr, "FAIL %s\n", msg); fails++; } } while (0)

static size_t make_vector(int k, uint8_t *p) {
    switch (k) {
    case 0: return 0;                                                      // empty payload
    case 1: memcpy(p, "{\"t\":\"ping\",\"n\":7}", 18); return 18;            // a message
    case 2: memset(p, 0, 10); return 10;                                    // zeros only
    case 3: for (int i = 0; i < 300; i++) p[i] = (uint8_t)(i % 255 + 1); return 300; // long non-zero run
    case 4: for (int i = 0; i < 600; i++) p[i] = (uint8_t)(i * 37); return 600;      // mixed
    default: return 0;
    }
}

struct got { int n; uint8_t type; size_t len; uint8_t data[1024]; };
static void cb(uint8_t type, uint8_t *payload, size_t len, void *ctx) {
    struct got *g = ctx;
    g->n++;
    g->type = type;
    g->len = len;
    memcpy(g->data, payload, len);
}

int main(void) {
    uint8_t payload[1024], enc[2048], rxbuf[2048];
    for (int k = 0; k < 5; k++) {
        size_t len = make_vector(k, payload);
        size_t n = frame_encode(FRAME_MSG, payload, len, enc);
        CHECK(n <= frame_max_encoded(len), "within max size");
        CHECK(enc[n - 1] == 0, "ends with delimiter");
        CHECK(memchr(enc, 0, n - 1) == NULL, "no zero inside");
        for (size_t i = 0; i < n; i++) printf("%02x", enc[i]);
        printf("\n");
        // streaming receive, with garbage before it (like ROM boot messages)
        frame_rx_t rx;
        struct got g = {0};
        frame_rx_init(&rx, rxbuf, sizeof rxbuf);
        const char *junk = "ESP-ROM:esp32s3\r\n";
        frame_rx_feed(&rx, (const uint8_t *)junk, strlen(junk), cb, &g);
        uint8_t zero = 0;
        frame_rx_feed(&rx, &zero, 1, cb, &g);
        frame_rx_feed(&rx, enc, n, cb, &g);
        CHECK(g.n == 1 && g.type == FRAME_MSG && g.len == len && memcmp(g.data, payload, len) == 0, "round trip");
        CHECK(rx.bad == 1, "garbage counted as one bad frame");
        // a flipped bit is caught
        if (n > 3) {
            uint8_t copy[2048];
            memcpy(copy, enc, n);
            copy[n / 2] ^= copy[n / 2] == 0x01 ? 0x02 : 0x01;
            struct got g2 = {0};
            frame_rx_init(&rx, rxbuf, sizeof rxbuf);
            frame_rx_feed(&rx, copy, n, cb, &g2);
            CHECK(g2.n == 0, "damage detected");
        }
    }
    uint8_t h[BLOB_HEADER], kind;
    uint16_t id;
    uint32_t off, total;
    frame_put_blob_header(h, BLOB_COVER, 0x1234, 70000, 45000);
    frame_get_blob_header(h, &kind, &id, &off, &total);
    CHECK(kind == BLOB_COVER && id == 0x1234 && off == 70000 && total == 45000, "blob header");
    CHECK(frame_crc16((const uint8_t *)"123456789", 9) == 0x29B1, "CRC-16/CCITT-FALSE check value");
    if (fails) fprintf(stderr, "%d failure(s)\n", fails);
    return fails ? 1 : 0;
}
