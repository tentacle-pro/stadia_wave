#pragma once

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HW_ATTEST_STATUS_OK              0
#define HW_ATTEST_STATUS_ERR_HMAC        1
#define HW_ATTEST_STATUS_NOT_PROVISIONED 2

#define HW_ATTEST_MODE_NONE              0
#define HW_ATTEST_MODE_EFUSE_HW          1
#define HW_ATTEST_MODE_MOCK_SW           2

typedef struct __attribute__((packed)) {
    uint8_t magic[4];      // "SWAV"
    uint8_t cmd;           // 0x0D
    uint8_t status;        // HW_ATTEST_STATUS_*
    uint8_t mode;          // HW_ATTEST_MODE_*
    uint8_t key_slot;      // 0..5 (BLOCK_KEY0..BLOCK_KEY5)
    uint8_t chip_mac[6];   // Factory-burned unique ESP32-S3 Base MAC
    uint8_t hmac[32];      // HMAC-SHA256(K_device, nonce[32])
    uint8_t reserved[17];  // Pad to 63 bytes (HID Feature Report 0xF0 payload)
} hw_attest_resp_t;

_Static_assert(sizeof(hw_attest_resp_t) == 63, "hw_attest_resp_t must be 63 bytes");

/**
 * Configure an in-RAM mock key for zero-wear PoC testing when the physical eFuse slot
 * has not yet been burned. Ignored automatically if the physical eFuse slot is already
 * programmed with ESP_EFUSE_KEY_PURPOSE_HMAC_UP.
 */
void hw_attest_set_mock_key(bool enable, const uint8_t key[32]);

/**
 * Compute HMAC-SHA256 over a 32-byte challenge nonce.
 * Uses ESP32-S3 hardware eFuse HMAC peripheral when the target slot is provisioned;
 * otherwise falls back to the RAM mock key (explicitly marked HW_ATTEST_MODE_MOCK_SW)
 * or returns HW_ATTEST_STATUS_NOT_PROVISIONED.
 */
void hw_attest_compute(uint8_t key_slot, const uint8_t nonce[32], hw_attest_resp_t *out);

#ifdef __cplusplus
}
#endif
