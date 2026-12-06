#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define STADIA_MAX_SLOTS 2
#define STADIA_RTC_PORT_FOR_SLOT(slot)  ((uint16_t)(40000U + (uint16_t)(slot) * 4U))
#define STADIA_GAME_PORT_FOR_SLOT(slot) ((uint16_t)(40002U + (uint16_t)(slot) * 4U))

typedef struct {
    bool valid;
    char ice_ufrag[16];
    char ice_password[64];
    char fingerprint[128];
    uint32_t audio_ssrc;
    bool raw_dtls;
    bool delayed_acks;
    bool use_rtp_timestamps;
} stadia_remote_rtc_info_t;

void session_signaling_init(void);
void session_signaling_set_dtls_fingerprint(const char *sha256_fp);
void session_signaling_set_local_endpoint(uint8_t slot, const char *ip, uint16_t port);

// Map a SoftAP client IPv4 address (network byte order) to slot 0 or 1 (-1 if full).
int session_signaling_resolve_slot(uint32_t peer_ip);
// Release a slot when its Wi-Fi station disconnects; returns released slot or -1.
int session_signaling_release_ip(uint32_t peer_ip);
bool session_signaling_slot_occupied(uint8_t slot);
void session_signaling_get_slot_device_id(uint8_t slot, char *out_buf, size_t out_cap);

bool session_signaling_get_remote_rtc(uint8_t slot, stadia_remote_rtc_info_t *out);
bool session_signaling_is_discovery_resolved(uint8_t slot);

bool session_signaling_handle_firmware_check(const uint8_t *req, size_t req_len,
                                             uint8_t *resp, size_t resp_max, size_t *resp_len);

bool session_signaling_handle_register(uint8_t slot, const uint8_t *req, size_t req_len,
                                       uint8_t *resp, size_t resp_max, size_t *resp_len);

bool session_signaling_handle_discover(uint8_t slot, const uint8_t *req, size_t req_len,
                                       uint8_t *resp, size_t resp_max, size_t *resp_len);

bool session_signaling_handle_gmsg(uint8_t slot, const uint8_t *req, size_t req_len,
                                   uint8_t *resp, size_t resp_max, size_t *resp_len,
                                   uint32_t hold_ms);

bool session_signaling_handle_resolve(uint8_t slot, const uint8_t *req, size_t req_len,
                                      uint8_t *resp, size_t resp_max, size_t *resp_len);

#ifdef __cplusplus
}
#endif
