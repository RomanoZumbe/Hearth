// Hearth knob protocol transport: framed packets over USB-Serial/JTAG. ESP-IDF's own log
// output is wrapped into LOG frames, so nothing unframed reaches the host after boot (the ROM
// bootloader's messages before the app starts are skipped by the host's frame parser).
#include "proto.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "driver/usb_serial_jtag.h"
#include "esp_log.h"
#include "frame.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

#define RX_MAX 8192          // largest packet accepted (a 4 KB cover chunk plus headers)
#define TX_TIMEOUT_MS 30     // a host that isn't reading: drop rather than stall the UI

static QueueHandle_t inbox;
static SemaphoreHandle_t tx_lock;
static uint8_t *tx_buf;
static size_t tx_cap;

static void write_all(const uint8_t *p, size_t n) {
    while (n) {
        int w = usb_serial_jtag_write_bytes(p, n, pdMS_TO_TICKS(TX_TIMEOUT_MS));
        if (w <= 0) return; // nobody reading
        p += w;
        n -= (size_t)w;
    }
}

static void send_frame(uint8_t type, const uint8_t *payload, size_t len) {
    xSemaphoreTake(tx_lock, portMAX_DELAY);
    size_t need = frame_max_encoded(len);
    if (need > tx_cap) {
        uint8_t *nb = realloc(tx_buf, need);
        if (!nb) {
            xSemaphoreGive(tx_lock);
            return;
        }
        tx_buf = nb;
        tx_cap = need;
    }
    size_t n = frame_encode(type, payload, len, tx_buf);
    write_all(tx_buf, n);
    xSemaphoreGive(tx_lock);
}

void proto_send_json(const char *json) { send_frame(FRAME_MSG, (const uint8_t *)json, strlen(json)); }

void proto_sendf(const char *fmt, ...) {
    char buf[512];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, sizeof buf, fmt, ap);
    va_end(ap);
    if (n > 0) send_frame(FRAME_MSG, (const uint8_t *)buf, (size_t)(n < (int)sizeof buf ? n : (int)sizeof buf - 1));
}

void proto_send_blob(uint8_t kind, uint16_t id, uint32_t offset, uint32_t total, const uint8_t *data, size_t len) {
    uint8_t *p = malloc(BLOB_HEADER + len);
    if (!p) return;
    frame_put_blob_header(p, kind, id, offset, total);
    memcpy(p + BLOB_HEADER, data, len);
    send_frame(FRAME_BLOB, p, BLOB_HEADER + len);
    free(p);
}

static int log_vprintf(const char *fmt, va_list ap) {
    char buf[256];
    int n = vsnprintf(buf, sizeof buf, fmt, ap);
    if (n <= 0) return n;
    size_t len = (size_t)(n < (int)sizeof buf ? n : (int)sizeof buf - 1);
    while (len && (buf[len - 1] == '\n' || buf[len - 1] == '\r')) len--;
    if (len && tx_lock) send_frame(FRAME_LOG, (const uint8_t *)buf, len);
    return n;
}

static void on_frame(uint8_t type, uint8_t *payload, size_t len, void *ctx) {
    (void)ctx;
    proto_in_t *m = malloc(sizeof(proto_in_t) + len + 1);
    if (!m) return;
    m->type = type;
    m->len = len;
    memcpy(m->data, payload, len);
    m->data[len] = 0;
    if (xQueueSend(inbox, &m, 0) != pdTRUE) free(m); // main loop far behind: drop
}

static void reader(void *arg) {
    (void)arg;
    static uint8_t rxbuf[RX_MAX + 64];
    static uint8_t chunk[512];
    frame_rx_t rx;
    frame_rx_init(&rx, rxbuf, sizeof rxbuf);
    while (1) {
        int n = usb_serial_jtag_read_bytes(chunk, sizeof chunk, pdMS_TO_TICKS(50));
        if (n > 0) frame_rx_feed(&rx, chunk, (size_t)n, on_frame, NULL);
    }
}

void proto_init(void) {
    usb_serial_jtag_driver_config_t cfg = {.rx_buffer_size = 16384, .tx_buffer_size = 8192};
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&cfg));
    tx_lock = xSemaphoreCreateMutex();
    inbox = xQueueCreate(64, sizeof(proto_in_t *));
    esp_log_set_vprintf(log_vprintf);
    xTaskCreatePinnedToCore(reader, "proto-rx", 4096, NULL, 5, NULL, 0);
}

proto_in_t *proto_poll(void) {
    proto_in_t *m = NULL;
    return xQueueReceive(inbox, &m, 0) == pdTRUE ? m : NULL;
}

void proto_free(proto_in_t *m) { free(m); }

void proto_json_escape(const char *in, char *out, size_t cap) {
    size_t o = 0;
    for (const unsigned char *p = (const unsigned char *)in; *p && o + 7 < cap; p++) {
        if (*p == '"' || *p == '\\') {
            out[o++] = '\\';
            out[o++] = (char)*p;
        } else if (*p < 0x20) {
            o += (size_t)snprintf(out + o, cap - o, "\\u%04x", *p);
        } else {
            out[o++] = (char)*p;
        }
    }
    out[o] = 0;
}
