// Hardware of the Elecrow CrowPanel 1.46" ESP32-S3 rotary display (DHR55146D).
//
// Pins, power rails, the panel init sequence and the touch registers come from Elecrow's
// example code (github.com/Elecrow-RD/CrowPanel-1.46inch-HMI-ESP32-Rotary-Display:
// factory_soucecode/RotaryScreen_1_46_Code_Core3_LVGL9 and its bundled LovyanGFX
// Panel_ST77961 / cst816t libraries), used with the user's permission (plan/knob.md).
#pragma once

#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>

// Display (ST77961/JD9855-class, 360x360, 4-wire SPI with D/C)
#define LCD_W 360
#define LCD_H 360
#define PIN_LCD_SCLK 10
#define PIN_LCD_MOSI 11
#define PIN_LCD_CS 9
#define PIN_LCD_DC 3
#define PIN_LCD_RST 14
#define PIN_LCD_BL 46
// Rails that must be high before the panel accepts data (Elecrow setup())
#define PIN_PWR_LCD_A 1
#define PIN_PWR_LCD_B 2
// Touch: CST816T on I2C address 0x15
#define PIN_TP_SDA 6
#define PIN_TP_SCL 7
#define PIN_TP_RST 13
#define PIN_TP_INT 5
// Knob
#define PIN_ENC_A 45
#define PIN_ENC_B 42
#define PIN_ENC_SW 41
// LEDs: power indicator (active low), 8 WS2812 on one data pin, and their power switch
#define PIN_LED_POWER 40
#define PIN_LED_DATA 48
#define PIN_LED_PWR_EN 17
#define LED_COUNT 8

/** Power rails, reset, panel init, backlight. `done` is called (from an ISR) after each
 *  color transfer finishes. */
void board_display_init(void (*done)(void *arg), void *arg);
/** Send a rectangle of RGB565 pixels (big-endian, as the panel wants them). */
void board_display_draw(int x1, int y1, int x2, int y2, const void *pixels);
/** Backlight 0..100 %. */
void board_backlight(int percent);

void board_touch_init(void);
/** Read the touch controller: true when it answered; `down` and x/y in screen pixels. */
bool board_touch_read(bool *down, int *x, int *y);

/** Quadrature counter for the knob (pulse counter unit, 4 counts per full cycle). */
void board_encoder_init(void);
int board_encoder_count(void);
/** The knob's push switch (true = pressed). */
bool board_switch_pressed(void);

void board_leds_init(void);
void board_leds_fill(uint8_t r, uint8_t g, uint8_t b);
/** Set one LED (shown with board_leds_show; unchanged colours aren't resent). */
void board_leds_set(int i, uint8_t r, uint8_t g, uint8_t b);
void board_leds_show(void);
