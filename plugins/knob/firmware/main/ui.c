// The knob's screens. Text uses Montserrat (SIL OFL, fonts/OFL-Montserrat.txt) rendered on the
// device with LVGL's TinyTTF, so titles in any Latin script (ä, ø, ł, …) show; icons use LVGL's
// built-in symbol font.
#include "ui.h"

#include <math.h>
#include <string.h>

#define C_BG 0x101014
#define C_TRACK 0x2a2a33
#define C_TEXT 0xf2f2f5
#define C_DIM 0x9090a0
#define C_MUTED 0x5a5a66

extern const uint8_t ttf_medium_start[] asm("_binary_Montserrat_Medium_ttf_start");
extern const uint8_t ttf_medium_end[] asm("_binary_Montserrat_Medium_ttf_end");
extern const uint8_t ttf_semibold_start[] asm("_binary_Montserrat_SemiBold_ttf_start");
extern const uint8_t ttf_semibold_end[] asm("_binary_Montserrat_SemiBold_ttf_end");

static lv_font_t *f16, *f20, *f28, *f96;
static lv_color_t accent;
static ui_screen_t current = SCR_COUNT;
static lv_obj_t *panel[SCR_COUNT];

// waiting
static lv_obj_t *w_spin, *w_info;
// volume
static lv_obj_t *v_arc, *v_num, *v_zone, *v_muted;
// vu
static lv_obj_t *u_left, *u_right, *u_lpk, *u_rpk, *u_zone, *u_title, *u_artist;
// now playing
static lv_obj_t *n_rim, *n_cover_box, *n_cover, *n_title, *n_artist, *n_album, *n_placeholder;
// menu
#define MENU_ROWS 5
#define MENU_MAX 64
static lv_obj_t *m_title, *m_row[MENU_ROWS], *m_icon[MENU_ROWS], *m_text[MENU_ROWS], *m_scroll;
static ui_menu_item_t m_items[MENU_MAX];
static char m_store[MENU_MAX][3][64];
static int m_n, m_sel;
// kiosk
static lv_obj_t *k_rim, *k_vol;

static lv_obj_t *mk_panel(void) {
    lv_obj_t *p = lv_obj_create(lv_screen_active());
    lv_obj_set_size(p, 360, 360);
    lv_obj_center(p);
    lv_obj_set_style_bg_opa(p, LV_OPA_TRANSP, 0);
    lv_obj_set_style_border_width(p, 0, 0);
    lv_obj_set_style_pad_all(p, 0, 0);
    lv_obj_remove_flag(p, LV_OBJ_FLAG_SCROLLABLE);
    lv_obj_add_flag(p, LV_OBJ_FLAG_HIDDEN);
    return p;
}

static lv_obj_t *mk_label(lv_obj_t *parent, const lv_font_t *font, uint32_t color, int width, int y) {
    lv_obj_t *l = lv_label_create(parent);
    lv_obj_set_style_text_font(l, font, 0);
    lv_obj_set_style_text_color(l, lv_color_hex(color), 0);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    if (width > 0) {
        lv_obj_set_width(l, width);
        lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    }
    lv_label_set_text(l, "");
    lv_obj_align(l, LV_ALIGN_CENTER, 0, y);
    return l;
}

static lv_obj_t *mk_arc(lv_obj_t *parent, int size, int width, int rot, int start, int end) {
    lv_obj_t *a = lv_arc_create(parent);
    lv_obj_set_size(a, size, size);
    lv_obj_center(a);
    lv_arc_set_rotation(a, rot);
    lv_arc_set_bg_angles(a, start, end);
    lv_arc_set_range(a, 0, 1000);
    lv_arc_set_value(a, 0);
    lv_obj_remove_style(a, NULL, LV_PART_KNOB);
    lv_obj_remove_flag(a, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_style_arc_width(a, width, LV_PART_MAIN);
    lv_obj_set_style_arc_width(a, width, LV_PART_INDICATOR);
    lv_obj_set_style_arc_color(a, lv_color_hex(C_TRACK), LV_PART_MAIN);
    lv_obj_set_style_arc_color(a, accent, LV_PART_INDICATOR);
    return a;
}

static lv_obj_t *mk_dot(lv_obj_t *parent, int size) {
    lv_obj_t *d = lv_obj_create(parent);
    lv_obj_set_size(d, size, size);
    lv_obj_set_style_radius(d, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_border_width(d, 0, 0);
    lv_obj_set_style_bg_color(d, lv_color_hex(C_TEXT), 0);
    lv_obj_remove_flag(d, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
    return d;
}

static void build_waiting(void) {
    lv_obj_t *p = panel[SCR_WAITING] = mk_panel();
    w_spin = lv_spinner_create(p);
    lv_obj_set_size(w_spin, 340, 340);
    lv_obj_center(w_spin);
    lv_spinner_set_anim_params(w_spin, 2400, 60);
    lv_obj_set_style_arc_width(w_spin, 6, LV_PART_MAIN);
    lv_obj_set_style_arc_width(w_spin, 6, LV_PART_INDICATOR);
    lv_obj_set_style_arc_color(w_spin, lv_color_hex(C_TRACK), LV_PART_MAIN);
    lv_obj_set_style_arc_color(w_spin, accent, LV_PART_INDICATOR);
    lv_obj_t *t = mk_label(p, f28, C_TEXT, 300, -16);
    lv_label_set_text(t, "Waiting for Hearth");
    w_info = mk_label(p, f16, C_DIM, 240, 28);
}

static void build_volume(void) {
    lv_obj_t *p = panel[SCR_VOLUME] = mk_panel();
    v_arc = mk_arc(p, 330, 22, 135, 0, 270);
    v_num = mk_label(p, f96, C_TEXT, 0, -14);
    v_zone = mk_label(p, f20, C_DIM, 220, 62);
    v_muted = mk_label(p, f16, C_DIM, 0, 96);
    lv_label_set_text(v_muted, LV_SYMBOL_MUTE "  muted");
    lv_obj_set_style_text_font(v_muted, &lv_font_montserrat_20, 0);
    lv_obj_add_flag(v_muted, LV_OBJ_FLAG_HIDDEN);
}

static void build_vu(void) {
    lv_obj_t *p = panel[SCR_VU] = mk_panel();
    // left channel up the left side (bottom → top, clockwise), right channel up the right side
    u_left = mk_arc(p, 336, 18, 0, 112, 248);
    u_right = mk_arc(p, 336, 18, 0, 292, 68);
    lv_arc_set_mode(u_right, LV_ARC_MODE_REVERSE);
    u_lpk = mk_dot(p, 12);
    u_rpk = mk_dot(p, 12);
    u_zone = mk_label(p, f16, C_DIM, 200, -46);
    u_title = mk_label(p, f20, C_TEXT, 230, -8);
    u_artist = mk_label(p, f16, C_DIM, 210, 22);
    lv_obj_t *l = mk_label(p, &lv_font_montserrat_14, C_DIM, 0, 0);
    lv_label_set_text(l, "L");
    lv_obj_align(l, LV_ALIGN_CENTER, -96, 96);
    lv_obj_t *r = mk_label(p, &lv_font_montserrat_14, C_DIM, 0, 0);
    lv_label_set_text(r, "R");
    lv_obj_align(r, LV_ALIGN_CENTER, 96, 96);
}

static void build_now(void) {
    lv_obj_t *p = panel[SCR_NOW] = mk_panel();
    n_rim = mk_arc(p, 348, 6, 270, 0, 360);
    n_cover_box = lv_obj_create(p);
    lv_obj_set_size(n_cover_box, 150, 150);
    lv_obj_align(n_cover_box, LV_ALIGN_CENTER, 0, -56);
    lv_obj_set_style_radius(n_cover_box, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_clip_corner(n_cover_box, true, 0);
    lv_obj_set_style_border_width(n_cover_box, 0, 0);
    lv_obj_set_style_pad_all(n_cover_box, 0, 0);
    lv_obj_set_style_bg_color(n_cover_box, lv_color_hex(C_TRACK), 0);
    lv_obj_remove_flag(n_cover_box, LV_OBJ_FLAG_SCROLLABLE);
    n_placeholder = lv_label_create(n_cover_box);
    lv_obj_set_style_text_font(n_placeholder, &lv_font_montserrat_48, 0);
    lv_obj_set_style_text_color(n_placeholder, lv_color_hex(C_DIM), 0);
    lv_label_set_text(n_placeholder, LV_SYMBOL_AUDIO);
    lv_obj_center(n_placeholder);
    n_cover = lv_image_create(n_cover_box);
    lv_obj_center(n_cover);
    lv_obj_add_flag(n_cover, LV_OBJ_FLAG_HIDDEN);
    n_title = mk_label(p, f20, C_TEXT, 260, 46);
    n_artist = mk_label(p, f16, C_DIM, 240, 76);
    n_album = mk_label(p, f16, C_MUTED, 200, 100);
}

/** Width of the round screen at a vertical offset from the centre, minus a margin. */
static int round_width(int dy, int margin) {
    double r = 180.0 - margin;
    double h = r * r - (double)dy * dy;
    return h > 0 ? (int)(2 * sqrt(h)) : 0;
}

static const int ROW_Y[MENU_ROWS] = {-122, -62, 0, 62, 122};

static void build_menu(void) {
    lv_obj_t *p = panel[SCR_MENU] = mk_panel();
    m_title = mk_label(p, f16, C_DIM, 160, -158);
    for (int i = 0; i < MENU_ROWS; i++) {
        bool centre = i == MENU_ROWS / 2, outer = i == 0 || i == MENU_ROWS - 1;
        lv_obj_t *row = m_row[i] = lv_obj_create(p);
        int w = round_width(ROW_Y[i], 14);
        lv_obj_set_size(row, centre ? 300 : w, centre ? 56 : 46);
        lv_obj_align(row, LV_ALIGN_CENTER, 0, ROW_Y[i]);
        lv_obj_set_style_radius(row, 28, 0);
        lv_obj_set_style_border_width(row, 0, 0);
        lv_obj_set_style_pad_hor(row, 14, 0);
        lv_obj_set_style_pad_column(row, 10, 0);
        lv_obj_set_style_bg_color(row, accent, 0);
        lv_obj_set_style_bg_opa(row, centre ? LV_OPA_30 : LV_OPA_TRANSP, 0);
        lv_obj_remove_flag(row, LV_OBJ_FLAG_SCROLLABLE | LV_OBJ_FLAG_CLICKABLE);
        lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
        lv_obj_set_flex_align(row, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        m_icon[i] = lv_label_create(row);
        lv_obj_set_style_text_font(m_icon[i], &lv_font_montserrat_20, 0);
        lv_obj_set_style_text_color(m_icon[i], centre ? accent : lv_color_hex(C_DIM), 0);
        m_text[i] = lv_label_create(row);
        lv_obj_set_style_text_font(m_text[i], centre ? f28 : outer ? f16 : f20, 0);
        lv_obj_set_style_text_color(m_text[i], lv_color_hex(centre ? C_TEXT : C_DIM), 0);
        lv_label_set_long_mode(m_text[i], LV_LABEL_LONG_DOT);
        lv_obj_set_width(m_text[i], (centre ? 300 : w) - 64);
    }
    m_scroll = mk_arc(p, 352, 4, 0, 330, 30);
    lv_obj_set_style_arc_color(m_scroll, lv_color_hex(C_TRACK), LV_PART_MAIN);
}

static void build_kiosk(void) {
    lv_obj_t *p = panel[SCR_KIOSK] = mk_panel();
    k_rim = mk_arc(p, 340, 10, 135, 0, 270);
    lv_obj_t *ic = lv_label_create(p);
    lv_obj_set_style_text_font(ic, &lv_font_montserrat_48, 0);
    lv_obj_set_style_text_color(ic, accent, 0);
    lv_label_set_text(ic, LV_SYMBOL_IMAGE);
    lv_obj_align(ic, LV_ALIGN_CENTER, 0, -60);
    lv_obj_t *t = mk_label(p, f20, C_TEXT, 240, 4);
    lv_label_set_text(t, "Driving the screen");
    lv_obj_t *h = mk_label(p, f16, C_DIM, 220, 34);
    lv_label_set_text(h, "double-press to leave");
    k_vol = mk_label(p, f28, C_TEXT, 0, 100);
}

void ui_init(void) {
    accent = lv_color_hex(0xff8a3d);
    size_t med = (size_t)(ttf_medium_end - ttf_medium_start), semi = (size_t)(ttf_semibold_end - ttf_semibold_start);
    // no kerning: TinyTTF looks every pair up in Montserrat's large kerning table, which made
    // laying out a line take seconds; glyphs are cached once rendered
    f16 = lv_tiny_ttf_create_data_ex(ttf_medium_start, med, 16, LV_FONT_KERNING_NONE, 256);
    f20 = lv_tiny_ttf_create_data_ex(ttf_medium_start, med, 20, LV_FONT_KERNING_NONE, 256);
    f28 = lv_tiny_ttf_create_data_ex(ttf_semibold_start, semi, 28, LV_FONT_KERNING_NONE, 192);
    f96 = lv_tiny_ttf_create_data_ex(ttf_semibold_start, semi, 96, LV_FONT_KERNING_NONE, 24);
    lv_obj_t *scr = lv_screen_active();
    lv_obj_set_style_bg_color(scr, lv_color_hex(C_BG), 0);
    lv_obj_remove_flag(scr, LV_OBJ_FLAG_SCROLLABLE);
    build_waiting();
    build_volume();
    build_vu();
    build_now();
    build_menu();
    build_kiosk();
}

void ui_show(ui_screen_t s) {
    if (s == current) return;
    if (current < SCR_COUNT) lv_obj_add_flag(panel[current], LV_OBJ_FLAG_HIDDEN);
    lv_obj_remove_flag(panel[s], LV_OBJ_FLAG_HIDDEN);
    current = s;
}

ui_screen_t ui_current(void) { return current; }

void ui_accent(uint32_t rgb) {
    accent = lv_color_hex(rgb);
    lv_obj_t *arcs[] = {v_arc, u_left, u_right, n_rim, k_rim};
    for (size_t i = 0; i < sizeof arcs / sizeof arcs[0]; i++) lv_obj_set_style_arc_color(arcs[i], accent, LV_PART_INDICATOR);
    lv_obj_set_style_arc_color(w_spin, accent, LV_PART_INDICATOR);
    lv_obj_set_style_arc_color(m_scroll, accent, LV_PART_INDICATOR);
    for (int i = 0; i < MENU_ROWS; i++) lv_obj_set_style_bg_color(m_row[i], accent, 0);
    lv_obj_set_style_text_color(m_icon[MENU_ROWS / 2], accent, 0);
}

void ui_waiting(const char *fw, const char *device_id) { lv_label_set_text_fmt(w_info, "fw %s · %s", fw, device_id); }

void ui_volume(int volume, bool muted, const char *zone) {
    lv_arc_set_value(v_arc, volume * 10);
    lv_label_set_text_fmt(v_num, "%d", volume);
    lv_label_set_text(v_zone, zone);
    lv_obj_set_style_arc_color(v_arc, muted ? lv_color_hex(C_MUTED) : accent, LV_PART_INDICATOR);
    lv_obj_set_style_text_color(v_num, lv_color_hex(muted ? C_MUTED : C_TEXT), 0);
    if (muted) lv_obj_remove_flag(v_muted, LV_OBJ_FLAG_HIDDEN);
    else lv_obj_add_flag(v_muted, LV_OBJ_FLAG_HIDDEN);
    lv_arc_set_value(k_rim, volume * 10);
    lv_label_set_text_fmt(k_vol, "%d", volume);
}

void ui_now(const char *title, const char *artist, const char *album, const char *zone) {
    lv_label_set_text(n_title, title);
    lv_label_set_text(n_artist, artist);
    lv_label_set_text(n_album, album);
    lv_label_set_text(u_title, title);
    lv_label_set_text(u_artist, artist);
    lv_label_set_text(u_zone, zone);
}

void ui_position(int permille) { lv_arc_set_value(n_rim, permille); }

void ui_cover(const lv_image_dsc_t *img) {
    if (img) {
        lv_image_cache_drop(img);
        lv_image_set_src(n_cover, img);
        lv_obj_center(n_cover);
        lv_obj_remove_flag(n_cover, LV_OBJ_FLAG_HIDDEN);
        lv_obj_add_flag(n_placeholder, LV_OBJ_FLAG_HIDDEN);
    } else {
        lv_obj_add_flag(n_cover, LV_OBJ_FLAG_HIDDEN);
        lv_obj_remove_flag(n_placeholder, LV_OBJ_FLAG_HIDDEN);
    }
}

/** Put a peak dot on the arc of radius r at `deg` (LVGL angles: 0 = 3 o'clock, clockwise). */
static void place_dot(lv_obj_t *d, double deg, double r) {
    double rad = deg * M_PI / 180.0;
    lv_obj_align(d, LV_ALIGN_CENTER, (int)lround(r * cos(rad)), (int)lround(r * sin(rad)));
}

void ui_levels(int l_rms, int l_peak, int r_rms, int r_peak) {
    lv_arc_set_value(u_left, l_rms);
    lv_arc_set_value(u_right, r_rms);
    double r = (336 - 18) / 2.0;
    place_dot(u_lpk, 112 + (248 - 112) * l_peak / 1000.0, r);
    place_dot(u_rpk, 68 - (68 + 360 - 292) * r_peak / 1000.0, r);
    lv_obj_set_style_opa(u_lpk, l_peak > 5 ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
    lv_obj_set_style_opa(u_rpk, r_peak > 5 ? LV_OPA_COVER : LV_OPA_TRANSP, 0);
}

const char *ui_icon_symbol(const char *name) {
    if (!name) return "";
    static const struct { const char *n, *s; } map[] = {
        {"play", LV_SYMBOL_PLAY}, {"pause", LV_SYMBOL_PAUSE}, {"next", LV_SYMBOL_NEXT}, {"prev", LV_SYMBOL_PREV},
        {"zone", LV_SYMBOL_VOLUME_MAX}, {"speaker", LV_SYMBOL_VOLUME_MAX}, {"list", LV_SYMBOL_LIST}, {"playlist", LV_SYMBOL_LIST},
        {"radio", LV_SYMBOL_WIFI}, {"input", LV_SYMBOL_AUDIO}, {"album", LV_SYMBOL_AUDIO}, {"star", LV_SYMBOL_OK},
        {"favourite", LV_SYMBOL_OK}, {"settings", LV_SYMBOL_SETTINGS}, {"back", LV_SYMBOL_LEFT}, {"home", LV_SYMBOL_HOME},
        {"screen", LV_SYMBOL_IMAGE}, {"shuffle", LV_SYMBOL_SHUFFLE}, {"repeat", LV_SYMBOL_LOOP}, {"stop", LV_SYMBOL_STOP},
        {"mute", LV_SYMBOL_MUTE}, {"ok", LV_SYMBOL_OK}, {"close", LV_SYMBOL_CLOSE},
    };
    for (size_t i = 0; i < sizeof map / sizeof map[0]; i++)
        if (strcmp(map[i].n, name) == 0) return map[i].s;
    return "";
}

void ui_menu_set(const char *title, const ui_menu_item_t *items, int n, int sel) {
    if (n > MENU_MAX) n = MENU_MAX;
    for (int i = 0; i < n; i++) {
        const char *src[3] = {items[i].id, items[i].label, items[i].icon};
        for (int k = 0; k < 3; k++) {
            strncpy(m_store[i][k], src[k] ? src[k] : "", sizeof m_store[i][k] - 1);
            m_store[i][k][sizeof m_store[i][k] - 1] = 0;
        }
        m_items[i] = (ui_menu_item_t){m_store[i][0], m_store[i][1], m_store[i][2]};
    }
    m_n = n;
    lv_label_set_text(m_title, title ? title : "");
    ui_menu_select(sel);
}

void ui_menu_select(int sel) {
    if (sel < 0) sel = 0;
    if (sel >= m_n) sel = m_n > 0 ? m_n - 1 : 0;
    m_sel = sel;
    for (int r = 0; r < MENU_ROWS; r++) {
        int i = sel + r - MENU_ROWS / 2;
        if (i < 0 || i >= m_n) {
            lv_obj_add_flag(m_row[r], LV_OBJ_FLAG_HIDDEN);
            continue;
        }
        lv_obj_remove_flag(m_row[r], LV_OBJ_FLAG_HIDDEN);
        lv_label_set_text(m_icon[r], ui_icon_symbol(m_items[i].icon));
        lv_label_set_text(m_text[r], m_items[i].label);
    }
    lv_arc_set_value(m_scroll, m_n > 1 ? 1000 * sel / (m_n - 1) : 1000);
}

bool ui_menu_hit_centre(int x, int y) { return y > 180 - 32 && y < 180 + 32 && x > 30 && x < 330; }
