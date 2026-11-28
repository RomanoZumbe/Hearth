// The knob's side of the Hearth knob protocol over the chip's USB-Serial/JTAG port
// (/dev/ttyACM0 on the host). See ../PROTOCOL.md.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/** A received frame, handed to the main loop (LVGL isn't thread-safe). Free with proto_free. */
typedef struct {
    uint8_t type;
    size_t len;
    uint8_t data[]; // payload; for FRAME_MSG zero-terminated
} proto_in_t;

/** Install the USB-Serial/JTAG driver, route ESP-IDF logs into LOG frames, start the reader. */
void proto_init(void);

/** Next received frame, or NULL when none is waiting. */
proto_in_t *proto_poll(void);
void proto_free(proto_in_t *m);

/** Send a JSON object (already formatted, without the frame). */
void proto_send_json(const char *json);
/** printf-style JSON message. */
void proto_sendf(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/** Send one blob chunk. */
void proto_send_blob(uint8_t kind, uint16_t id, uint32_t offset, uint32_t total, const uint8_t *data, size_t len);

/** Escape a string for a JSON string literal into `out` (always zero-terminated). */
void proto_json_escape(const char *in, char *out, size_t cap);
