// Board drivers for the CrowPanel 1.46" rotary display. See board.h for where the hardware
// details come from.
#include "board.h"

#include <string.h>

#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/ledc.h"
#include "driver/pulse_cnt.h"
#include "driver/spi_master.h"
#include "esp_lcd_panel_io.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "led_strip.h"

static const char *TAG = "board";

// ---------------------------------------------------------------- display

static esp_lcd_panel_io_handle_t io;
static void (*flush_done)(void *);
static void *flush_arg;

static bool on_color_done(esp_lcd_panel_io_handle_t h, esp_lcd_panel_io_event_data_t *e, void *ctx) {
    if (flush_done) flush_done(flush_arg);
    return false;
}

// Init sequence of the panel: Elecrow's LovyanGFX Panel_ST77961 (FreeBSD licence,
// lovyan03/LovyanGFX), as {command, length, data...}. 0xFE = delay in ms, 0xFF = end.
static const uint8_t INIT[] = {
    0xDE, 1, 0x00,
    0xDF, 2, 0x98, 0x55,
    0xB2, 1, 0x1F,
    0xB7, 4, 0x00, 0x1D, 0x00, 0x45,
    0xBB, 6, 0x1B, 0x64, 0xC4, 0x1E, 0x3E, 0xF5,
    0xBC, 4, 0x03, 0x20, 0xF3, 0xC0,
    0xC0, 2, 0x22, 0xA1,
    0xC3, 11, 0x00, 0x02, 0x2A, 0x0B, 0x08, 0x48, 0x08, 0x04, 0x62, 0x30, 0x30,
    0xC4, 11, 0x40, 0x00, 0xAD, 0x68, 0x43, 0x07, 0x04, 0x16, 0x43, 0x07, 0x04,
    0xC8, 32, 0x3F, 0x36, 0x30, 0x2D, 0x2F, 0x31, 0x2B, 0x2A, 0x27, 0x25, 0x1F, 0x14, 0x10, 0x09, 0x04, 0x00,
              0x3F, 0x36, 0x30, 0x2D, 0x2F, 0x31, 0x2B, 0x2A, 0x27, 0x25, 0x1F, 0x14, 0x10, 0x09, 0x04, 0x00,
    0xD3, 2, 0x28, 0x13,
    0xD9, 6, 0x00, 0x00, 0xFF, 0x00, 0xF0, 0x00,
    0xDE, 1, 0x01,
    0xB7, 8, 0x13, 0xE7, 0x64, 0x39, 0x06, 0x36, 0x19, 0x1C,
    0xBE, 1, 0x00,
    0xC1, 3, 0x00, 0x4A, 0x80,
    0xC2, 4, 0x00, 0x16, 0xDA, 0xE7,
    0xC7, 8, 0x00, 0x00, 0x00, 0x38, 0x08, 0x08, 0x00, 0x01,
    0xC8, 6, 0x00, 0x00, 0x00, 0x00, 0x15, 0x3B,
    0xC9, 5, 0x00, 0x16, 0x06, 0x04, 0x0A,
    0xCA, 5, 0x08, 0x35, 0x16, 0x1F, 0x1F,
    0xCB, 5, 0x01, 0x16, 0x07, 0x05, 0x0B,
    0xCC, 5, 0x09, 0x35, 0x16, 0x1F, 0x1F,
    0xCD, 5, 0x01, 0x16, 0x09, 0x0B, 0x05,
    0xCE, 5, 0x07, 0x15, 0x1F, 0x16, 0x1F,
    0xCF, 5, 0x00, 0x16, 0x08, 0x0A, 0x04,
    0xD0, 5, 0x06, 0x15, 0x1F, 0x16, 0x1F,
    0xD1, 2, 0x02, 0x30,
    0xD2, 5, 0x02, 0x03, 0x52, 0xDF, 0xDD,
    0xD3, 3, 0x3B, 0x04, 0x48,
    0xD5, 7, 0x10, 0x10, 0x07, 0x07, 0x0F, 0x94, 0x26,
    0xD6, 3, 0x00, 0x00, 0x40,
    0xD7, 3, 0x00, 0x00, 0x20,
    0xDE, 1, 0x02,
    0xB6, 1, 0x1C,
    0xDE, 1, 0x00,
    0x4D, 1, 0x00,
    0x4E, 1, 0x00,
    0x4F, 1, 0x00,
    0x4C, 1, 0x01, 0xFE, 10,
    0x4C, 1, 0x00,
    0x35, 0,             // tearing effect line on
    0x3A, 1, 0x05,       // 16-bit RGB565
    0x36, 1, 0x00,       // memory access: no mirroring, RGB order (LovyanGFX rgb_order = true)
    0x2A, 4, 0x00, 0x00, 0x01, 0x67,
    0x2B, 4, 0x00, 0x00, 0x01, 0x67,
    0x11, 0, 0xFE, 120,  // sleep out
    0x29, 0,             // display on
    0xFF,
};

static void out(int pin, int level) {
    gpio_reset_pin(pin);
    gpio_set_direction(pin, GPIO_MODE_OUTPUT);
    gpio_set_level(pin, level);
}

void board_display_init(void (*done)(void *arg), void *arg) {
    flush_done = done;
    flush_arg = arg;
    // panel rails, then a reset pulse (Elecrow setup())
    out(PIN_PWR_LCD_A, 1);
    out(PIN_PWR_LCD_B, 1);
    out(PIN_LCD_RST, 1);
    vTaskDelay(pdMS_TO_TICKS(10));
    gpio_set_level(PIN_LCD_RST, 0);
    vTaskDelay(pdMS_TO_TICKS(10));
    gpio_set_level(PIN_LCD_RST, 1);
    vTaskDelay(pdMS_TO_TICKS(120));

    spi_bus_config_t bus = {
        .sclk_io_num = PIN_LCD_SCLK,
        .mosi_io_num = PIN_LCD_MOSI,
        .miso_io_num = -1,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = LCD_W * 40 * 2 + 16,
    };
    ESP_ERROR_CHECK(spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO));
    esp_lcd_panel_io_spi_config_t cfg = {
        .cs_gpio_num = PIN_LCD_CS,
        .dc_gpio_num = PIN_LCD_DC,
        .spi_mode = 0,
        // Elecrow runs 80 MHz; these pins go through the GPIO matrix, so start safely at 40.
        .pclk_hz = 40 * 1000 * 1000,
        .trans_queue_depth = 4,
        .on_color_trans_done = on_color_done,
        .lcd_cmd_bits = 8,
        .lcd_param_bits = 8,
    };
    ESP_ERROR_CHECK(esp_lcd_new_panel_io_spi((esp_lcd_spi_bus_handle_t)SPI2_HOST, &cfg, &io));

    for (size_t i = 0; INIT[i] != 0xFF;) {
        uint8_t cmd = INIT[i], len = INIT[i + 1];
        esp_lcd_panel_io_tx_param(io, cmd, len ? &INIT[i + 2] : NULL, len);
        i += 2 + len;
        if (INIT[i] == 0xFE) {
            vTaskDelay(pdMS_TO_TICKS(INIT[i + 1]));
            i += 2;
        }
    }

    ledc_timer_config_t t = {.speed_mode = LEDC_LOW_SPEED_MODE, .duty_resolution = LEDC_TIMER_8_BIT, .timer_num = LEDC_TIMER_0, .freq_hz = 5000, .clk_cfg = LEDC_AUTO_CLK};
    ledc_timer_config(&t);
    ledc_channel_config_t c = {.gpio_num = PIN_LCD_BL, .speed_mode = LEDC_LOW_SPEED_MODE, .channel = LEDC_CHANNEL_0, .timer_sel = LEDC_TIMER_0, .duty = 0};
    ledc_channel_config(&c);
}

void board_backlight(int percent) {
    if (percent < 0) percent = 0;
    if (percent > 100) percent = 100;
    ledc_set_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0, percent * 255 / 100);
    ledc_update_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0);
}

void board_display_draw(int x1, int y1, int x2, int y2, const void *pixels) {
    uint8_t ca[] = {x1 >> 8, x1 & 0xFF, x2 >> 8, x2 & 0xFF};
    uint8_t ra[] = {y1 >> 8, y1 & 0xFF, y2 >> 8, y2 & 0xFF};
    esp_lcd_panel_io_tx_param(io, 0x2A, ca, 4);
    esp_lcd_panel_io_tx_param(io, 0x2B, ra, 4);
    esp_lcd_panel_io_tx_color(io, 0x2C, pixels, (size_t)(x2 - x1 + 1) * (y2 - y1 + 1) * 2);
}

// ---------------------------------------------------------------- touch (CST816T)

static i2c_master_dev_handle_t tp;

void board_touch_init(void) {
    // reset pulse, then leave the line pulled up (Elecrow does the same after begin())
    out(PIN_TP_RST, 1);
    vTaskDelay(pdMS_TO_TICKS(50));
    gpio_set_level(PIN_TP_RST, 0);
    vTaskDelay(pdMS_TO_TICKS(10));
    gpio_set_level(PIN_TP_RST, 1);
    vTaskDelay(pdMS_TO_TICKS(100));
    gpio_set_direction(PIN_TP_RST, GPIO_MODE_INPUT);
    gpio_set_pull_mode(PIN_TP_RST, GPIO_PULLUP_ONLY);
    gpio_reset_pin(PIN_TP_INT);
    gpio_set_direction(PIN_TP_INT, GPIO_MODE_INPUT);
    gpio_set_pull_mode(PIN_TP_INT, GPIO_PULLUP_ONLY);

    i2c_master_bus_config_t bc = {.i2c_port = I2C_NUM_0, .sda_io_num = PIN_TP_SDA, .scl_io_num = PIN_TP_SCL, .clk_source = I2C_CLK_SRC_DEFAULT, .glitch_ignore_cnt = 7, .flags.enable_internal_pullup = true};
    i2c_master_bus_handle_t bus;
    ESP_ERROR_CHECK(i2c_new_master_bus(&bc, &bus));
    i2c_device_config_t dc = {.dev_addr_length = I2C_ADDR_BIT_LEN_7, .device_address = 0x15, .scl_speed_hz = 400000};
    ESP_ERROR_CHECK(i2c_master_bus_add_device(bus, &dc, &tp));
    // interrupt on touch, and no auto sleep (registers from the cst816t library)
    uint8_t irq[] = {0xFA, 0x40}, nosleep[] = {0xFE, 0xFF};
    if (i2c_master_transmit(tp, irq, 2, 50) != ESP_OK) ESP_LOGW(TAG, "touch controller not answering");
    i2c_master_transmit(tp, nosleep, 2, 50);
}

bool board_touch_read(bool *down, int *x, int *y) {
    uint8_t reg = 0x01, d[6];
    if (i2c_master_transmit_receive(tp, &reg, 1, d, sizeof d, 20) != ESP_OK) return false;
    *down = d[1] > 0;
    *x = ((d[2] & 0x0F) << 8) | d[3];
    *y = ((d[4] & 0x0F) << 8) | d[5];
    return true;
}

// ---------------------------------------------------------------- knob

static pcnt_unit_handle_t pcnt;

void board_encoder_init(void) {
    pcnt_unit_config_t uc = {.high_limit = 10000, .low_limit = -10000, .flags.accum_count = true};
    ESP_ERROR_CHECK(pcnt_new_unit(&uc, &pcnt));
    pcnt_glitch_filter_config_t fc = {.max_glitch_ns = 1000};
    pcnt_unit_set_glitch_filter(pcnt, &fc);
    pcnt_chan_config_t a = {.edge_gpio_num = PIN_ENC_A, .level_gpio_num = PIN_ENC_B};
    pcnt_chan_config_t b = {.edge_gpio_num = PIN_ENC_B, .level_gpio_num = PIN_ENC_A};
    pcnt_channel_handle_t ca, cb;
    ESP_ERROR_CHECK(pcnt_new_channel(pcnt, &a, &ca));
    ESP_ERROR_CHECK(pcnt_new_channel(pcnt, &b, &cb));
    // full quadrature: 4 counts per cycle
    pcnt_channel_set_edge_action(ca, PCNT_CHANNEL_EDGE_ACTION_DECREASE, PCNT_CHANNEL_EDGE_ACTION_INCREASE);
    pcnt_channel_set_level_action(ca, PCNT_CHANNEL_LEVEL_ACTION_KEEP, PCNT_CHANNEL_LEVEL_ACTION_INVERSE);
    pcnt_channel_set_edge_action(cb, PCNT_CHANNEL_EDGE_ACTION_INCREASE, PCNT_CHANNEL_EDGE_ACTION_DECREASE);
    pcnt_channel_set_level_action(cb, PCNT_CHANNEL_LEVEL_ACTION_KEEP, PCNT_CHANNEL_LEVEL_ACTION_INVERSE);
    pcnt_unit_add_watch_point(pcnt, 10000);
    pcnt_unit_add_watch_point(pcnt, -10000);
    gpio_set_pull_mode(PIN_ENC_A, GPIO_PULLUP_ONLY);
    gpio_set_pull_mode(PIN_ENC_B, GPIO_PULLUP_ONLY);
    ESP_ERROR_CHECK(pcnt_unit_enable(pcnt));
    ESP_ERROR_CHECK(pcnt_unit_clear_count(pcnt));
    ESP_ERROR_CHECK(pcnt_unit_start(pcnt));

    gpio_reset_pin(PIN_ENC_SW);
    gpio_set_direction(PIN_ENC_SW, GPIO_MODE_INPUT);
    gpio_set_pull_mode(PIN_ENC_SW, GPIO_PULLUP_ONLY);
}

int board_encoder_count(void) {
    int v = 0;
    pcnt_unit_get_count(pcnt, &v);
    return v;
}

bool board_switch_pressed(void) {
    return gpio_get_level(PIN_ENC_SW) == 0; // active low
}

// ---------------------------------------------------------------- LEDs

static led_strip_handle_t strip;

void board_leds_init(void) {
    out(PIN_LED_POWER, 0);  // power indicator on (active low)
    out(PIN_LED_PWR_EN, 1); // supply for the WS2812 ring
    led_strip_config_t sc = {.strip_gpio_num = PIN_LED_DATA, .max_leds = LED_COUNT, .led_model = LED_MODEL_WS2812, .led_pixel_format = LED_PIXEL_FORMAT_GRB};
    led_strip_rmt_config_t rc = {.resolution_hz = 10 * 1000 * 1000};
    if (led_strip_new_rmt_device(&sc, &rc, &strip) != ESP_OK) {
        ESP_LOGW(TAG, "LED strip unavailable");
        strip = NULL;
    }
}

static uint8_t led_now[LED_COUNT][3], led_next[LED_COUNT][3];
static bool led_valid;

void board_leds_set(int i, uint8_t r, uint8_t g, uint8_t b) {
    if (i < 0 || i >= LED_COUNT) return;
    led_next[i][0] = r;
    led_next[i][1] = g;
    led_next[i][2] = b;
}

void board_leds_show(void) {
    if (!strip) return;
    if (led_valid && memcmp(led_now, led_next, sizeof led_now) == 0) return; // nothing changed
    for (int i = 0; i < LED_COUNT; i++) led_strip_set_pixel(strip, i, led_next[i][0], led_next[i][1], led_next[i][2]);
    led_strip_refresh(strip);
    memcpy(led_now, led_next, sizeof led_now);
    led_valid = true;
}

void board_leds_fill(uint8_t r, uint8_t g, uint8_t b) {
    for (int i = 0; i < LED_COUNT; i++) board_leds_set(i, r, g, b);
    board_leds_show();
}
