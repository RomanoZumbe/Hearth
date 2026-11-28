// Hearth knob, test firmware (plan/knob.md, phase 1).
//
// Shows that every part of the board works: a ring and a number that follow the knob (0–100),
// presses (short, long, double), a dot where the screen is touched, and the LED ring following
// the value. Every input is also printed as one JSON line on the USB console
// (/dev/ttyACM0), the start of phase 2's protocol:
//   {"ev":"hello","fw":"0.1.0-test","board":"crowpanel-1.46"}
//   {"ev":"turn","steps":1,"counts":4,"value":51}
//   {"ev":"press"} {"ev":"long_press"} {"ev":"double_press"} {"ev":"release","ms":120}
//   {"ev":"touch","down":true,"x":180,"y":170}
#include <stdio.h>
#include <string.h>

#include "board.h"
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"

/** Quadrature counts per detent of the knob; turns are reported in detents. Phase 1 prints
 *  the raw counts as well, to confirm this on the device. */
#define COUNTS_PER_STEP 4
#define LONG_PRESS_MS 600
#define DOUBLE_PRESS_MS 300
#define BUF_LINES 40

static lv_display_t *disp;
static lv_obj_t *arc, *value_label, *press_label, *touch_dot, *touch_label;
static int value = 50, presses, long_presses, double_presses;

static uint32_t now_ms(void) { return (uint32_t)(esp_timer_get_time() / 1000); }

// ---------------------------------------------------------------- display glue

static void flush_ready(void *arg) { lv_display_flush_ready((lv_display_t *)arg); }

static void flush(lv_display_t *d, const lv_area_t *a, uint8_t *px) {
    // LVGL renders little-endian RGB565; the panel takes it big-endian
    lv_draw_sw_rgb565_swap(px, lv_area_get_size(a));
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

// ---------------------------------------------------------------- UI

static void ui_init(void) {
    lv_obj_t *scr = lv_screen_active();
    lv_obj_set_style_bg_color(scr, lv_color_hex(0x101014), 0);

    arc = lv_arc_create(scr);
    lv_obj_set_size(arc, 330, 330);
    lv_obj_center(arc);
    lv_arc_set_rotation(arc, 135);
    lv_arc_set_bg_angles(arc, 0, 270);
    lv_arc_set_range(arc, 0, 100);
    lv_arc_set_value(arc, value);
    lv_obj_remove_style(arc, NULL, LV_PART_KNOB);
    lv_obj_remove_flag(arc, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_style_arc_width(arc, 18, LV_PART_MAIN);
    lv_obj_set_style_arc_width(arc, 18, LV_PART_INDICATOR);
    lv_obj_set_style_arc_color(arc, lv_color_hex(0x2a2a33), LV_PART_MAIN);
    lv_obj_set_style_arc_color(arc, lv_color_hex(0xff8a3d), LV_PART_INDICATOR);

    value_label = lv_label_create(scr);
    lv_obj_set_style_text_font(value_label, &lv_font_montserrat_48, 0);
    lv_obj_set_style_text_color(value_label, lv_color_white(), 0);
    lv_obj_align(value_label, LV_ALIGN_CENTER, 0, -10);

    lv_obj_t *title = lv_label_create(scr);
    lv_label_set_text(title, "Hearth knob test");
    lv_obj_set_style_text_font(title, &lv_font_montserrat_20, 0);
    lv_obj_set_style_text_color(title, lv_color_hex(0xff8a3d), 0);
    lv_obj_align(title, LV_ALIGN_CENTER, 0, -75);

    lv_obj_t *ver = lv_label_create(scr);
    lv_label_set_text_fmt(ver, "fw %s", esp_app_get_description()->version);
    lv_obj_set_style_text_color(ver, lv_color_hex(0x9090a0), 0);
    lv_obj_align(ver, LV_ALIGN_CENTER, 0, 110);

    press_label = lv_label_create(scr);
    lv_obj_set_style_text_color(press_label, lv_color_hex(0xd0d0d8), 0);
    lv_obj_align(press_label, LV_ALIGN_CENTER, 0, 40);

    touch_label = lv_label_create(scr);
    lv_obj_set_style_text_color(touch_label, lv_color_hex(0x9090a0), 0);
    lv_obj_align(touch_label, LV_ALIGN_CENTER, 0, 70);
    lv_label_set_text(touch_label, "touch: -");

    touch_dot = lv_obj_create(scr);
    lv_obj_set_size(touch_dot, 24, 24);
    lv_obj_set_style_radius(touch_dot, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(touch_dot, lv_color_hex(0x4fc3f7), 0);
    lv_obj_set_style_border_width(touch_dot, 0, 0);
    lv_obj_add_flag(touch_dot, LV_OBJ_FLAG_HIDDEN);
}

static void hsv_led(int v) {
    // value 0..100 → hue sweep blue → green → orange → red, kept dim
    lv_color_t c = lv_color_hsv_to_rgb((uint16_t)(240 - v * 240 / 100), 100, 100);
    board_leds_fill(c.red / 6, c.green / 6, c.blue / 6);
}

static void show_value(void) {
    lv_arc_set_value(arc, value);
    lv_label_set_text_fmt(value_label, "%d", value);
    hsv_led(value);
}

static void show_presses(void) {
    lv_label_set_text_fmt(press_label, "press %d  ·  long %d  ·  double %d", presses, long_presses, double_presses);
}

// ---------------------------------------------------------------- inputs

static int last_count, pending_counts;
static bool sw_down, long_sent;
static uint32_t sw_since, last_release, waiting_single;
static bool tp_down;
static int tp_x, tp_y;
static uint32_t tp_last_print;

static void poll_knob(void) {
    int c = board_encoder_count();
    pending_counts += c - last_count;
    last_count = c;
    int steps = pending_counts / COUNTS_PER_STEP;
    if (steps) {
        int used = steps * COUNTS_PER_STEP;
        pending_counts -= used;
        value += steps;
        if (value < 0) value = 0;
        if (value > 100) value = 100;
        printf("{\"ev\":\"turn\",\"steps\":%d,\"counts\":%d,\"value\":%d}\n", steps, used, value);
        show_value();
    }

    uint32_t t = now_ms();
    bool down = board_switch_pressed();
    if (down && !sw_down && t - sw_since > 25) { // debounced press
        sw_down = true;
        sw_since = t;
        long_sent = false;
        printf("{\"ev\":\"press_down\"}\n");
    } else if (!down && sw_down && t - sw_since > 25) {
        sw_down = false;
        uint32_t held = t - sw_since;
        sw_since = t;
        printf("{\"ev\":\"release\",\"ms\":%lu}\n", (unsigned long)held);
        if (!long_sent) {
            if (waiting_single && t - last_release < DOUBLE_PRESS_MS) {
                waiting_single = 0;
                double_presses++;
                printf("{\"ev\":\"double_press\"}\n");
                show_presses();
            } else {
                waiting_single = t;
            }
            last_release = t;
        }
    }
    if (sw_down && !long_sent && t - sw_since >= LONG_PRESS_MS) {
        long_sent = true;
        waiting_single = 0;
        long_presses++;
        printf("{\"ev\":\"long_press\"}\n");
        show_presses();
    }
    if (waiting_single && !sw_down && t - waiting_single >= DOUBLE_PRESS_MS) {
        waiting_single = 0;
        presses++;
        printf("{\"ev\":\"press\"}\n");
        show_presses();
    }
}

static void poll_touch(void) {
    bool down;
    int x, y;
    if (!board_touch_read(&down, &x, &y)) return;
    uint32_t t = now_ms();
    if (down) {
        if (!tp_down || ((x != tp_x || y != tp_y) && t - tp_last_print > 50)) {
            printf("{\"ev\":\"touch\",\"down\":true,\"x\":%d,\"y\":%d}\n", x, y);
            tp_last_print = t;
        }
        tp_x = x;
        tp_y = y;
        lv_obj_remove_flag(touch_dot, LV_OBJ_FLAG_HIDDEN);
        lv_obj_set_pos(touch_dot, x - 12, y - 12);
        lv_label_set_text_fmt(touch_label, "touch: %d, %d", x, y);
    } else if (tp_down) {
        printf("{\"ev\":\"touch\",\"down\":false,\"x\":%d,\"y\":%d}\n", tp_x, tp_y);
        lv_obj_add_flag(touch_dot, LV_OBJ_FLAG_HIDDEN);
    }
    tp_down = down;
}

void app_main(void) {
    board_leds_init();
    display_init();
    ui_init();
    show_value();
    show_presses();
    lv_timer_handler(); // draw once before the backlight comes on
    board_backlight(70);
    board_touch_init();
    board_encoder_init();
    last_count = board_encoder_count();
    printf("{\"ev\":\"hello\",\"fw\":\"%s\",\"board\":\"crowpanel-1.46\"}\n", esp_app_get_description()->version);

    uint32_t next_touch = 0;
    while (1) {
        poll_knob();
        if (now_ms() >= next_touch) {
            poll_touch();
            next_touch = now_ms() + 20;
        }
        lv_timer_handler();
        vTaskDelay(pdMS_TO_TICKS(5));
    }
}
