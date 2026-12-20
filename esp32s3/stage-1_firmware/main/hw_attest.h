#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HW_ATTEST_STATUS_OK              0
#define HW_ATTEST_STATUS_ERR_HMAC        1
#define HW_ATTEST_STATUS_NOT_PROVISIONED 2

#define HW_ATTEST_MODE_NONE              0
#define HW_ATTEST_MODE_EFUSE_HW          1

#define HW_ATTEST_BATCH_ID_LEN           8

typedef struct __attribute__((packed)) {
    uint8_t magic[4];      // "SWAV"
    uint8_t cmd;           // 0x0D
    uint8_t status;        // HW_ATTEST_STATUS_*
    uint8_t mode;          // HW_ATTEST_MODE_*
    uint8_t key_slot;      // 0..5 (BLOCK_KEY0..BLOCK_KEY5)
    uint8_t chip_mac[6];   // Factory-burned unique ESP32-S3 Base MAC
    uint8_t hmac[32];      // HMAC-SHA256(K_device, nonce[32])
    uint8_t batch_id[HW_ATTEST_BATCH_ID_LEN]; // Offset 46..53: 8B ASCII batch_id from eFuse BLOCK_USR_DATA (NUL-padded; all 0 = legacy/direct)
    uint8_t reserved[9];                      // Offset 54..62: Pad to 63 bytes (HID Feature Report 0xF0 / WinUSB payload)
} hw_attest_resp_t;

_Static_assert(sizeof(hw_attest_resp_t) == 63, "hw_attest_resp_t must be 63 bytes");

/**
 * Compute HMAC-SHA256 over a 32-byte challenge nonce using the ESP32-S3
 * hardware eFuse HMAC peripheral (ESP_EFUSE_KEY_PURPOSE_HMAC_UP only).
 * Returns HW_ATTEST_STATUS_NOT_PROVISIONED when the slot is unburned or invalid.
 */
void hw_attest_compute(uint8_t key_slot, const uint8_t nonce[32], hw_attest_resp_t *out);

#ifdef __cplusplus
}
#endif
