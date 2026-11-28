// The knob's screens (360x360 round), built with LVGL. The UI only draws what main.c tells it;
// it holds no Hearth state of its own.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "lvgl.h"

typedef enum { SCR_WAITING, SCR_VOLUME, SCR_VU, SCR_NOW, SCR_MENU, SCR_KIOSK, SCR_COUNT } ui_screen_t;

typedef struct {
    const char *id;
    const char *label;
    const char *icon; // name, see ui_icon_symbol(); may be NULL
} ui_menu_item_t;

void ui_init(void);
void ui_show(ui_screen_t s);
ui_screen_t ui_current(void);
void ui_accent(uint32_t rgb);

void ui_waiting(const char *fw, const char *device_id);
void ui_volume(int volume, bool muted, const char *zone);
void ui_now(const char *title, const char *artist, const char *album, const char *zone);
/** Position on the rim, 0..1000 of the track. */
void ui_position(int permille);
/** A cover image (RGB565, square), or NULL for none. The descriptor must stay valid while shown. */
void ui_cover(const lv_image_dsc_t *img);
/** VU arcs: displayed RMS and peak per channel, 0..1000. */
void ui_levels(int l_rms, int l_peak, int r_rms, int r_peak);
void ui_menu_set(const char *title, const ui_menu_item_t *items, int n, int sel);
void ui_menu_select(int sel);
/** Whether screen point x,y lies on the menu's highlighted (centre) row. */
bool ui_menu_hit_centre(int x, int y);
/** LVGL symbol for an icon name (play, zone, list, radio, input, star, settings, back, …). */
const char *ui_icon_symbol(const char *name);
