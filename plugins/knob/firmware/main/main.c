// Hearth knob firmware (plan/knob.md, phase 2).
//
// The knob only displays and reports: Hearth (through the knob plugin) sends it the zone's
// state, levels, covers, menus and settings, and it sends back turns, presses, touches and menu
// choices. The one local liberty is a preview: a turn moves the volume on screen at once, until
// the host's next state (acknowledging that turn) confirms or corrects it. See ../PROTOCOL.md.
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "board.h"
#include "cJSON.h"
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_mac.h"
#include "esp_timer.h"
#include "frame.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"
#include "proto.h"
#include "ui.h"

#define PROTO_VERSION 1
#define COUNTS_PER_STEP 4
#define LONG_PRESS_MS 600
#define DOUBLE_PRESS_MS 300
#define HOST_TIMEOUT_MS 5000
#define HELLO_EVERY_MS 3000
#define VOLUME_SHOW_MS 3000
#define LEVELS_STALE_MS 400
#define BUF_LINES 40
#define SNAP_CHUNK 4096

static uint32_t now_ms(void) { return (uint32_t)(esp_timer_get_time() / 1000); }
static int clampi(int v, int lo, int hi) { return v < lo ? lo : v > hi ? hi : v; }

// ---------------------------------------------------------------- state from the host

typedef enum { REST_VU, REST_NOW, REST_VOLUME } rest_t;
typedef enum { LED_OFF, LED_ACCENT, LED_VOLUME, LED_VU } led_t;

static struct {
    char zone[64], title[128], artist[128], album[128];
    int volume;
    bool muted, playing, kiosk;
    int64_t pos_ms, len_ms;
    uint32_t pos_at;
    uint32_t ack;
} st = {.volume = 0};

static struct {
    int brightness, idle_s;
    rest_t rest;
    led_t led;
    uint32_t accent;
} cfg = {70, 60, REST_VU, LED_VOLUME, 0xff8a3d};

static uint32_t host_last, hello_last;
static bool menu_open;
static int menu_n, menu_sel;
static char menu_ids[64][64];
static uint32_t volume_until;
static char fw[32], dev_id[16];

// turns not yet acknowledged by the host: the preview adds them to the host's volume
#define PENDING 32
static struct { uint32_t seq; int steps; } pending[PENDING];
static int pending_n;
static uint32_t turn_seq;

static int shown_volume(void) {
    int v = st.volume;
    for (int i = 0; i < pending_n; i++) v += pending[i].steps;
    return clampi(v, 0, 100);
}

// levels: targets from the host, displayed values with meter ballistics
static float tgt_db[2] = {-90, -90}, tgt_pk[2] = {-90, -90}, disp_db[2] = {-90, -90}, disp_pk[2] = {-90, -90};
static uint32_t levels_at, peak_at[2];

// ---------------------------------------------------------------- display glue

static lv_display_t *disp;
static void flush_ready(void *arg) { lv_display_flush_ready((lv_display_t *)arg); }
static void flush(lv_display_t *d, const lv_area_t *a, uint8_t *px) {
    (void)d;
    lv_draw_sw_rgb565_swap(px, lv_area_get_size(a)); // LVGL renders LE, the panel wants BE
    board_display_draw(a->x1, a->y1, a->x2, a->y2, px);
}

static void display_init(void) {
    lv_init();
    lv_tick_set_cb(now_ms);
    disp = lv_display_create(LCD_W, LCD_H);
    board_display_init(flush_ready, disp);
    size_t sz = LCD_W * BUF_LINES * 2;
    void *b1 = heap_caps_malloc(sz, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    void *b2 = heap_caps_malloc(sz, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    lv_display_set_buffers(disp, b1, b2, sz, LV_DISPLAY_RENDER_MODE_PARTIAL);
    lv_display_set_flush_cb(disp, flush);
}

// ---------------------------------------------------------------- brightness and idle

static uint32_t last_input;
static int bl_now = -1;
static bool screen_off;

static void set_backlight(int pct) {
    if (pct != bl_now) {
        board_backlight(pct);
        bl_now = pct;
    }
}

/** Called on every input. Returns false when the input only woke the screen (swallow it). */
static bool wake(void) {
    last_input = now_ms();
    if (screen_off) {
        screen_off = false;
        set_backlight(cfg.brightness);
        return false;
    }
    return true;
}

static void idle_tick(void) {
    uint32_t idle = now_ms() - last_input, limit = (uint32_t)cfg.idle_s * 1000;
    if (cfg.idle_s <= 0 || idle < limit) {
        set_backlight(cfg.brightness);
        screen_off = false;
    } else if (idle < 2 * limit) {
        set_backlight(cfg.brightness / 4 > 2 ? cfg.brightness / 4 : 2);
        screen_off = false;
    } else {
        set_backlight(0);
        screen_off = true;
    }
}

// ---------------------------------------------------------------- what is on screen

static ui_screen_t want_screen(void) {
    if (now_ms() - host_last > HOST_TIMEOUT_MS) return SCR_WAITING;
    if (menu_open) return SCR_MENU;
    if (st.kiosk) return SCR_KIOSK;
    if ((int32_t)(volume_until - now_ms()) > 0) return SCR_VOLUME;
    switch (cfg.rest) {
    case REST_NOW: return SCR_NOW;
    case REST_VOLUME: return SCR_VOLUME;
    default: return SCR_VU;
    }
}

/** Inputs follow the logical state (not the screen on show, which follows it a frame later). */
static bool host_here(void) { return now_ms() - host_last <= HOST_TIMEOUT_MS; }
static bool in_menu(void) { return menu_open && host_here(); }

static void refresh_volume(void) { ui_volume(shown_volume(), st.muted, st.zone); }

static int meter(float db) { return clampi((int)lroundf((db + 60.0f) * 1000.0f / 60.0f), 0, 1000); }

static void levels_tick(float dt) {
    uint32_t t = now_ms();
    bool stale = t - levels_at > LEVELS_STALE_MS;
    for (int c = 0; c < 2; c++) {
        float target = stale ? -90.0f : tgt_db[c];
        float tau = target > disp_db[c] ? 0.03f : 0.30f; // fast attack, slower release
        disp_db[c] = target + (disp_db[c] - target) * expf(-dt / tau);
        float pk = stale ? -90.0f : tgt_pk[c];
        if (pk >= disp_pk[c]) {
            disp_pk[c] = pk;
            peak_at[c] = t;
        } else if (t - peak_at[c] > 1200) {
            disp_pk[c] -= 20.0f * dt; // hold 1.2 s, then fall 20 dB/s
            if (disp_pk[c] < disp_db[c]) disp_pk[c] = disp_db[c];
        }
    }
    ui_levels(meter(disp_db[0]), meter(disp_pk[0]), meter(disp_db[1]), meter(disp_pk[1]));
}

static void position_tick(void) {
    int64_t pos = st.pos_ms;
    if (st.playing) pos += now_ms() - st.pos_at;
    if (st.len_ms > 0 && pos > st.len_ms) pos = st.len_ms;
    ui_position(st.len_ms > 0 ? (int)(pos * 1000 / st.len_ms) : 0);
}

static void leds_tick(void) {
    if (screen_off || cfg.led == LED_OFF) {
        board_leds_fill(0, 0, 0);
        return;
    }
    uint8_t ar = (uint8_t)((cfg.accent >> 16) / 5), ag = (uint8_t)(((cfg.accent >> 8) & 0xff) / 5), ab = (uint8_t)((cfg.accent & 0xff) / 5);
    if (cfg.led == LED_ACCENT) {
        board_leds_fill(ar, ag, ab);
        return;
    }
    // volume or VU: light a share of the ring
    int lit8; // eighths of the ring × 8 (0..64)
    if (cfg.led == LED_VOLUME) lit8 = shown_volume() * 64 / 100;
    else lit8 = meter(fmaxf(disp_db[0], disp_db[1])) * 64 / 1000;
    for (int i = 0; i < LED_COUNT; i++) {
        int f = clampi(lit8 - i * 8, 0, 8);
        if (cfg.led == LED_VU) {
            // green → amber → red along the ring
            uint8_t r = (uint8_t)(i < 5 ? 10 : 40), g = (uint8_t)(i < 5 ? 40 : i < 7 ? 25 : 0);
            board_leds_set(i, (uint8_t)(r * f / 8), (uint8_t)(g * f / 8), 0);
        } else {
            board_leds_set(i, (uint8_t)(ar * f / 8), (uint8_t)(ag * f / 8), (uint8_t)(ab * f / 8));
        }
    }
    board_leds_show();
}

// ---------------------------------------------------------------- events to the host

static void send_hello(void) {
    proto_sendf("{\"t\":\"hello\",\"proto\":%d,\"fw\":\"%s\",\"id\":\"%s\",\"board\":\"crowpanel-1.46\",\"w\":%d,\"h\":%d}",
                PROTO_VERSION, fw, dev_id, LCD_W, LCD_H);
    hello_last = now_ms();
}

static uint32_t turn_last_ms;

static void on_turn(int steps) {
    if (!wake()) return;
    if (in_menu()) {
        menu_sel = clampi(menu_sel + steps, 0, menu_n > 0 ? menu_n - 1 : 0);
        ui_menu_select(menu_sel);
        return;
    }
    uint32_t t = now_ms();
    uint32_t dt = t - turn_last_ms;
    turn_last_ms = t;
    float speed = dt > 0 && dt < 1000 ? (float)abs(steps) * 1000.0f / (float)dt : 0.0f;
    proto_sendf("{\"t\":\"turn\",\"steps\":%d,\"speed\":%.1f,\"seq\":%lu}", steps, speed, (unsigned long)++turn_seq);
    if (st.kiosk || !host_here()) return;
    if (pending_n == PENDING) {
        memmove(pending, pending + 1, sizeof pending[0] * (PENDING - 1));
        pending_n--;
    }
    pending[pending_n].seq = turn_seq;
    pending[pending_n].steps = steps;
    pending_n++;
    volume_until = t + VOLUME_SHOW_MS;
    refresh_volume();
}

static void on_button(const char *what) {
    if (!wake()) return;
    if (in_menu()) {
        if (strcmp(what, "press") == 0 && menu_n > 0) {
            char id[140];
            proto_json_escape(menu_ids[menu_sel], id, sizeof id);
            proto_sendf("{\"t\":\"menu_select\",\"id\":\"%s\",\"index\":%d}", id, menu_sel);
            return;
        }
        if (strcmp(what, "long_press") == 0) {
            proto_send_json("{\"t\":\"menu_back\"}");
            return;
        }
    }
    proto_sendf("{\"t\":\"%s\"}", what);
}

static void on_tap(int x, int y) {
    if (!wake()) return;
    if (in_menu() && ui_menu_hit_centre(x, y)) {
        on_button("press");
        return;
    }
    proto_sendf("{\"t\":\"touch\",\"g\":\"tap\",\"x\":%d,\"y\":%d}", x, y);
}

static void on_swipe(const char *dir) {
    if (!wake()) return;
    if (in_menu()) {
        proto_send_json("{\"t\":\"menu_back\"}");
        return;
    }
    proto_sendf("{\"t\":\"touch\",\"g\":\"swipe\",\"dir\":\"%s\"}", dir);
}

// ---------------------------------------------------------------- inputs

static int last_count, pending_counts;
static bool sw_down, long_sent;
static uint32_t sw_since, last_release, waiting_single;

static void poll_knob(void) {
    int c = board_encoder_count();
    pending_counts += c - last_count;
    last_count = c;
    int steps = pending_counts / COUNTS_PER_STEP;
    if (steps) {
        pending_counts -= steps * COUNTS_PER_STEP;
        on_turn(steps);
    }
    uint32_t t = now_ms();
    bool down = board_switch_pressed();
    if (down && !sw_down && t - sw_since > 25) {
        sw_down = true;
        sw_since = t;
        long_sent = false;
    } else if (!down && sw_down && t - sw_since > 25) {
        sw_down = false;
        sw_since = t;
        if (!long_sent) {
            if (waiting_single && t - last_release < DOUBLE_PRESS_MS) {
                waiting_single = 0;
                on_button("double_press");
            } else {
                waiting_single = t;
            }
            last_release = t;
        }
    }
    if (sw_down && !long_sent && t - sw_since >= LONG_PRESS_MS) {
        long_sent = true;
        waiting_single = 0;
        on_button("long_press");
    }
    if (waiting_single && !sw_down && t - waiting_single >= DOUBLE_PRESS_MS) {
        waiting_single = 0;
        on_button("press");
    }
}

static bool tp_down;
static int tp_x0, tp_y0, tp_x, tp_y;
static uint32_t tp_t0;

static void poll_touch(void) {
    bool down;
    int x, y;
    if (!board_touch_read(&down, &x, &y)) return;
    if (down) {
        if (!tp_down) {
            tp_x0 = x;
            tp_y0 = y;
            tp_t0 = now_ms();
        }
        tp_x = x;
        tp_y = y;
    } else if (tp_down) {
        int dx = tp_x - tp_x0, dy = tp_y - tp_y0;
        if (abs(dx) > 60 || abs(dy) > 60) {
            on_swipe(abs(dx) > abs(dy) ? (dx > 0 ? "right" : "left") : (dy > 0 ? "down" : "up"));
        } else if (abs(dx) < 20 && abs(dy) < 20 && now_ms() - tp_t0 < 500) {
            on_tap(tp_x, tp_y);
        }
    }
    tp_down = down;
}

// ---------------------------------------------------------------- messages from the host

static const char *jstr(const cJSON *o, const char *k) {
    const cJSON *v = cJSON_GetObjectItemCaseSensitive(o, k);
    return cJSON_IsString(v) ? v->valuestring : NULL;
}

static bool jnum(const cJSON *o, const char *k, double *out) {
    const cJSON *v = cJSON_GetObjectItemCaseSensitive(o, k);
    if (!cJSON_IsNumber(v)) return false;
    *out = v->valuedouble;
    return true;
}

static bool jbool(const cJSON *o, const char *k, bool *out) {
    const cJSON *v = cJSON_GetObjectItemCaseSensitive(o, k);
    if (!cJSON_IsBool(v)) return false;
    *out = cJSON_IsTrue(v);
    return true;
}

static void copy_str(char *dst, size_t cap, const char *src) {
    if (!src) return;
    strncpy(dst, src, cap - 1);
    dst[cap - 1] = 0;
}

static void handle_state(const cJSON *o) {
    double d;
    bool b, was_playing = st.playing, now_changed = false;
    if (jstr(o, "zone")) copy_str(st.zone, sizeof st.zone, jstr(o, "zone"));
    if (jnum(o, "volume", &d)) {
        st.volume = clampi((int)d, 0, 100);
        if (!jnum(o, "ack", &d)) pending_n = 0; // a host that doesn't acknowledge: take its word
    }
    if (jnum(o, "ack", &d)) {
        uint32_t ack = (uint32_t)d;
        int k = 0;
        for (int i = 0; i < pending_n; i++)
            if ((int32_t)(pending[i].seq - ack) > 0) pending[k++] = pending[i];
        pending_n = k;
        st.ack = ack;
    }
    if (jbool(o, "muted", &b)) st.muted = b;
    if (jbool(o, "playing", &b)) st.playing = b;
    if (jstr(o, "mode")) st.kiosk = strcmp(jstr(o, "mode"), "kiosk") == 0;
    if (jstr(o, "title")) copy_str(st.title, sizeof st.title, jstr(o, "title")), now_changed = true;
    if (jstr(o, "artist")) copy_str(st.artist, sizeof st.artist, jstr(o, "artist")), now_changed = true;
    if (jstr(o, "album")) copy_str(st.album, sizeof st.album, jstr(o, "album")), now_changed = true;
    if (jnum(o, "pos_ms", &d)) st.pos_ms = (int64_t)d, st.pos_at = now_ms();
    if (jnum(o, "len_ms", &d)) st.len_ms = (int64_t)d;
    if (jstr(o, "zone") || now_changed) ui_now(st.title, st.artist, st.album, st.zone);
    refresh_volume();
    if (st.playing && !was_playing) wake(); // music starting wakes the screen
}

static void handle_settings(const cJSON *o) {
    double d;
    const char *s;
    if (jnum(o, "brightness", &d)) cfg.brightness = clampi((int)d, 5, 100), bl_now = -1;
    if (jnum(o, "idle_s", &d)) cfg.idle_s = (int)d;
    if ((s = jstr(o, "rest"))) cfg.rest = strcmp(s, "now") == 0 ? REST_NOW : strcmp(s, "volume") == 0 ? REST_VOLUME : REST_VU;
    if ((s = jstr(o, "led")))
        cfg.led = strcmp(s, "off") == 0 ? LED_OFF : strcmp(s, "accent") == 0 ? LED_ACCENT : strcmp(s, "vu") == 0 ? LED_VU : LED_VOLUME;
    if ((s = jstr(o, "accent")) && s[0] == '#' && strlen(s) == 7) {
        cfg.accent = (uint32_t)strtoul(s + 1, NULL, 16);
        ui_accent(cfg.accent);
    }
}

static void handle_menu(const cJSON *o) {
    bool b;
    if (jbool(o, "close", &b) && b) {
        menu_open = false;
        return;
    }
    const cJSON *items = cJSON_GetObjectItemCaseSensitive(o, "items");
    static ui_menu_item_t list[64];
    int n = 0;
    const cJSON *it;
    cJSON_ArrayForEach(it, items) {
        if (n == 64) break;
        list[n].id = jstr(it, "id");
        list[n].label = jstr(it, "label");
        list[n].icon = jstr(it, "icon");
        copy_str(menu_ids[n], sizeof menu_ids[n], list[n].id ? list[n].id : "");
        n++;
    }
    double d;
    menu_n = n;
    menu_sel = jnum(o, "sel", &d) ? clampi((int)d, 0, n > 0 ? n - 1 : 0) : 0;
    ui_menu_set(jstr(o, "title"), list, n, menu_sel);
    menu_open = true;
}

// covers: header message, then blob chunks into a PSRAM buffer
static lv_image_dsc_t cover_dsc[2];
static uint8_t *cover_buf[2];
static int cover_slot;
static struct { uint16_t id; uint32_t total, got; int w, h; bool active; } cover_rx;

static void handle_cover(const cJSON *o) {
    bool none;
    if (jbool(o, "none", &none) && none) {
        ui_cover(NULL);
        cover_rx.active = false;
        return;
    }
    double id, w, h;
    if (!jnum(o, "id", &id) || !jnum(o, "w", &w) || !jnum(o, "h", &h) || w < 1 || h < 1 || w > 200 || h > 200) return;
    int slot = cover_slot ^ 1; // fill the one not on screen
    free(cover_buf[slot]);
    cover_buf[slot] = heap_caps_malloc((size_t)(w * h * 2), MALLOC_CAP_SPIRAM);
    if (!cover_buf[slot]) return;
    cover_rx = (typeof(cover_rx)){(uint16_t)id, (uint32_t)(w * h * 2), 0, (int)w, (int)h, true};
}

static void handle_blob(const uint8_t *p, size_t len) {
    if (len < BLOB_HEADER) return;
    uint8_t kind;
    uint16_t id;
    uint32_t off, total;
    frame_get_blob_header(p, &kind, &id, &off, &total);
    size_t n = len - BLOB_HEADER;
    if (kind != BLOB_COVER || !cover_rx.active || id != cover_rx.id || total != cover_rx.total || off + n > total) return;
    int slot = cover_slot ^ 1;
    memcpy(cover_buf[slot] + off, p + BLOB_HEADER, n);
    cover_rx.got += (uint32_t)n;
    if (cover_rx.got < cover_rx.total) return;
    lv_image_dsc_t *d = &cover_dsc[slot];
    memset(d, 0, sizeof *d);
    d->header.magic = LV_IMAGE_HEADER_MAGIC;
    d->header.cf = LV_COLOR_FORMAT_RGB565;
    d->header.w = (uint32_t)cover_rx.w;
    d->header.h = (uint32_t)cover_rx.h;
    d->header.stride = (uint32_t)cover_rx.w * 2;
    d->data_size = cover_rx.total;
    d->data = cover_buf[slot];
    ui_cover(d);
    cover_slot = slot;
    cover_rx.active = false;
}

static uint16_t snap_id;

static void send_snapshot(void) {
    lv_draw_buf_t *b = lv_snapshot_take(lv_screen_active(), LV_COLOR_FORMAT_RGB565);
    if (!b) {
        proto_send_json("{\"t\":\"snapshot\",\"error\":\"out of memory\"}");
        return;
    }
    uint32_t w = b->header.w, h = b->header.h, stride = b->header.stride, row = w * 2, total = row * h;
    uint16_t id = ++snap_id;
    proto_sendf("{\"t\":\"snapshot\",\"id\":%u,\"w\":%lu,\"h\":%lu,\"fmt\":\"rgb565le\",\"total\":%lu}", id, (unsigned long)w,
                (unsigned long)h, (unsigned long)total);
    // rows packed without padding, in chunks
    static uint8_t chunk[SNAP_CHUNK];
    uint32_t off = 0, fill = 0;
    for (uint32_t y = 0; y < h; y++) {
        const uint8_t *src = b->data + y * stride;
        uint32_t done = 0;
        while (done < row) {
            uint32_t n = row - done < SNAP_CHUNK - fill ? row - done : SNAP_CHUNK - fill;
            memcpy(chunk + fill, src + done, n);
            fill += n;
            done += n;
            if (fill == SNAP_CHUNK) {
                proto_send_blob(BLOB_SNAPSHOT, id, off, total, chunk, fill);
                off += fill;
                fill = 0;
            }
        }
    }
    if (fill) proto_send_blob(BLOB_SNAPSHOT, id, off, total, chunk, fill);
    lv_draw_buf_destroy(b);
    proto_sendf("{\"t\":\"snapshot_end\",\"id\":%u}", id);
}

/** Debug and tests: act as if the knob or screen had been used. */
static void handle_inject(const cJSON *o) {
    const char *ev = jstr(o, "ev");
    double d, x = 180, y = 180;
    if (!ev) return;
    if (strcmp(ev, "turn") == 0 && jnum(o, "steps", &d)) on_turn((int)d);
    else if (strcmp(ev, "press") == 0 || strcmp(ev, "long_press") == 0 || strcmp(ev, "double_press") == 0) on_button(ev);
    else if (strcmp(ev, "tap") == 0) {
        jnum(o, "x", &x);
        jnum(o, "y", &y);
        on_tap((int)x, (int)y);
    } else if (strcmp(ev, "swipe") == 0 && jstr(o, "dir")) on_swipe(jstr(o, "dir"));
}

static void handle_msg(const char *json) {
    cJSON *o = cJSON_Parse(json);
    if (!o) return;
    const char *t = jstr(o, "t");
    double d;
    if (!t) {
    } else if (strcmp(t, "state") == 0) handle_state(o);
    else if (strcmp(t, "levels") == 0) {
        const char *ch[2] = {"l", "r"};
        for (int c = 0; c < 2; c++) {
            const cJSON *a = cJSON_GetObjectItemCaseSensitive(o, ch[c]);
            if (cJSON_GetArraySize(a) >= 2) {
                tgt_db[c] = (float)cJSON_GetArrayItem(a, 0)->valuedouble;
                tgt_pk[c] = (float)cJSON_GetArrayItem(a, 1)->valuedouble;
            }
        }
        levels_at = now_ms();
    } else if (strcmp(t, "cover") == 0) handle_cover(o);
    else if (strcmp(t, "menu") == 0) handle_menu(o);
    else if (strcmp(t, "settings") == 0) handle_settings(o);
    else if (strcmp(t, "ping") == 0) proto_sendf("{\"t\":\"pong\",\"n\":%ld}", jnum(o, "n", &d) ? (long)d : 0L);
    else if (strcmp(t, "hello") == 0) send_hello();
    else if (strcmp(t, "snapshot") == 0) send_snapshot();
    else if (strcmp(t, "inject") == 0) handle_inject(o);
    cJSON_Delete(o);
}

static void drain_inbox(void) {
    proto_in_t *m;
    while ((m = proto_poll())) {
        host_last = now_ms();
        if (m->type == FRAME_MSG) handle_msg((const char *)m->data);
        else if (m->type == FRAME_BLOB) handle_blob(m->data, m->len);
        proto_free(m);
    }
}

// ---------------------------------------------------------------- main

void app_main(void) {
    proto_init();
    board_leds_init();
    display_init();
    ui_init();
    snprintf(fw, sizeof fw, "%s", esp_app_get_description()->version);
    uint8_t mac[6];
    esp_read_mac(mac, ESP_MAC_WIFI_STA);
    snprintf(dev_id, sizeof dev_id, "%02x%02x%02x%02x%02x%02x", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    ui_waiting(fw, dev_id);
    ui_volume(0, false, "");
    ui_show(SCR_WAITING);
    lv_timer_handler(); // draw once before the backlight comes on
    board_backlight(cfg.brightness);
    bl_now = cfg.brightness;
    board_touch_init();
    board_encoder_init();
    last_count = board_encoder_count();
    last_input = now_ms();
    host_last = now_ms() - HOST_TIMEOUT_MS - 1;
    send_hello();

    uint32_t next_touch = 0, next_anim = 0, last_anim = now_ms();
    while (1) {
        drain_inbox();
        poll_knob();
        uint32_t t = now_ms();
        if (t >= next_touch) {
            poll_touch();
            next_touch = t + 20;
        }
        if (t >= next_anim) {
            levels_tick((float)(t - last_anim) / 1000.0f);
            position_tick();
            leds_tick();
            idle_tick();
            ui_show(want_screen());
            last_anim = t;
            next_anim = t + 33;
        }
        if (t - host_last > HOST_TIMEOUT_MS && t - hello_last > HELLO_EVERY_MS) send_hello();
        lv_timer_handler();
        vTaskDelay(pdMS_TO_TICKS(4));
    }
}
