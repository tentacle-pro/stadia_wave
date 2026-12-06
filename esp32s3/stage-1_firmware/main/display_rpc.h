#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "session_signaling.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    uint32_t buttons;
    int16_t lx;
    int16_t ly;
    int16_t rx;
    int16_t ry;
    uint8_t l2;
    uint8_t r2;
    bool headset_plugged;
    float battery_level;
} stadia_controller_input_t;

typedef void (*display_rpc_input_cb_t)(uint8_t slot, const stadia_controller_input_t *input);

esp_err_t display_rpc_start(void);
bool display_rpc_is_ready(void);
bool display_rpc_is_ready_slot(uint8_t slot);
void display_rpc_reset_slot(uint8_t slot);
bool display_rpc_is_mic_active(void);
// mode: 0 = force OFF, 1 = force ON, 2 = auto PTT on Assistant button (default, P1 only)
void display_rpc_set_mic_control_mode(uint8_t mode);
void display_rpc_set_input_cb(display_rpc_input_cb_t cb);
esp_err_t display_rpc_send_set_audio_mode(uint8_t slot, uint32_t mode, bool f3);
esp_err_t display_rpc_send_set_microphone(uint8_t slot, bool enabled);
esp_err_t display_rpc_send_start_game(uint8_t slot, const char *game_key);

#ifdef __cplusplus
}
#endif
