#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"
#include "session_signaling.h"

#ifdef __cplusplus
extern "C" {
#endif

#define GAME_LOCAL_PORT STADIA_GAME_PORT_BASE

esp_err_t game_session_start(void);
bool game_session_is_connected(void);
bool game_session_is_connected_slot(uint8_t slot);
void game_session_reset_slot(uint8_t slot);

// Handles ControllerToDisplay.proxy_request (`body` is serialized inner RpcMessage).
// Writes serialized DisplayToController (ProxyResponse) into `out_dtc_buf`.
bool game_session_handle_proxy_request(uint8_t slot,
                                       const uint8_t *inner_rpc_buf, size_t inner_rpc_len,
                                       uint8_t *out_dtc_buf, size_t out_dtc_max, size_t *out_dtc_len);

void game_session_set_rumble(uint8_t slot, uint8_t left_8bit, uint8_t right_8bit);
void game_session_trigger_pulse(uint8_t slot, uint8_t pulse_count);

#ifdef __cplusplus
}
#endif
