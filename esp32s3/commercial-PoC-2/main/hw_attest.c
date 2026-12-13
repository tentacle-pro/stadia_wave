#include "hw_attest.h"

#include <string.h>
#include "esp_efuse.h"
#include "esp_efuse_table.h"
#include "esp_hmac.h"
#include "esp_log.h"
#include "esp_mac.h"
#include "psa/crypto.h"

static const char *TAG = "hw_attest";

static bool s_mock_enabled = false;
static uint8_t s_mock_key[32] = {0};

void hw_attest_set_mock_key(bool enable, const uint8_t key[32])
{
    s_mock_enabled = enable;
    if (enable && key) {
        memcpy(s_mock_key, key, 32);
        ESP_LOGW(TAG, "RAM mock HMAC key loaded (PoC zero-wear mode; physical eFuse untouched)");
    } else {
        memset(s_mock_key, 0, sizeof(s_mock_key));
        ESP_LOGI(TAG, "RAM mock HMAC key cleared");
    }
}

static bool compute_sw_hmac_sha256(const uint8_t key[32], const uint8_t nonce[32], uint8_t out[32])
{
    psa_status_t st = psa_crypto_init();
    if (st != PSA_SUCCESS) {
        return false;
    }

    psa_key_attributes_t attr = PSA_KEY_ATTRIBUTES_INIT;
    psa_set_key_type(&attr, PSA_KEY_TYPE_HMAC);
    psa_set_key_algorithm(&attr, PSA_ALG_HMAC(PSA_ALG_SHA_256));
    psa_set_key_usage_flags(&attr, PSA_KEY_USAGE_SIGN_MESSAGE);

    mbedtls_svc_key_id_t key_id = MBEDTLS_SVC_KEY_ID_INIT;
    st = psa_import_key(&attr, key, 32, &key_id);
    if (st != PSA_SUCCESS) {
        return false;
    }

    size_t mac_len = 0;
    st = psa_mac_compute(key_id, PSA_ALG_HMAC(PSA_ALG_SHA_256), nonce, 32, out, 32, &mac_len);
    psa_destroy_key(key_id);
    return (st == PSA_SUCCESS && mac_len == 32);
}

void hw_attest_compute(uint8_t key_slot, const uint8_t nonce[32], hw_attest_resp_t *out)
{
    if (!out) return;
    memset(out, 0, sizeof(*out));
    memcpy(out->magic, "SWAV", 4);
    out->cmd = 0x0D;
    out->key_slot = (key_slot <= 5) ? key_slot : 0;

    if (esp_efuse_mac_get_default(out->chip_mac) != ESP_OK) {
        memset(out->chip_mac, 0, sizeof(out->chip_mac));
    }

    esp_efuse_block_t blk = (esp_efuse_block_t)(EFUSE_BLK_KEY0 + out->key_slot);
    esp_efuse_purpose_t purpose = esp_efuse_get_key_purpose(blk);

    if (purpose == ESP_EFUSE_KEY_PURPOSE_HMAC_UP) {
        hmac_key_id_t hid = (hmac_key_id_t)(HMAC_KEY0 + out->key_slot);
        esp_err_t err = esp_hmac_calculate(hid, nonce, 32, out->hmac);
        if (err == ESP_OK) {
            out->status = HW_ATTEST_STATUS_OK;
            out->mode = HW_ATTEST_MODE_EFUSE_HW;
            ESP_LOGI(TAG, "HW eFuse HMAC_UP attestation OK (slot=%u, mac=%02X:%02X:%02X:%02X:%02X:%02X)",
                     out->key_slot,
                     out->chip_mac[0], out->chip_mac[1], out->chip_mac[2],
                     out->chip_mac[3], out->chip_mac[4], out->chip_mac[5]);
        } else {
            out->status = HW_ATTEST_STATUS_ERR_HMAC;
            out->mode = HW_ATTEST_MODE_EFUSE_HW;
            ESP_LOGE(TAG, "esp_hmac_calculate failed: %s", esp_err_to_name(err));
        }
        return;
    }

    if (s_mock_enabled) {
        if (compute_sw_hmac_sha256(s_mock_key, nonce, out->hmac)) {
            out->status = HW_ATTEST_STATUS_OK;
            out->mode = HW_ATTEST_MODE_MOCK_SW;
            ESP_LOGW(TAG, "Mock SW HMAC attestation OK (slot=%u unburned, mac=%02X:%02X:%02X:%02X:%02X:%02X)",
                     out->key_slot,
                     out->chip_mac[0], out->chip_mac[1], out->chip_mac[2],
                     out->chip_mac[3], out->chip_mac[4], out->chip_mac[5]);
        } else {
            out->status = HW_ATTEST_STATUS_ERR_HMAC;
            out->mode = HW_ATTEST_MODE_MOCK_SW;
            ESP_LOGE(TAG, "Mock SW HMAC computation failed");
        }
        return;
    }

    out->status = HW_ATTEST_STATUS_NOT_PROVISIONED;
    out->mode = HW_ATTEST_MODE_NONE;
    ESP_LOGI(TAG, "Attestation slot=%u not provisioned (purpose=%d, mac=%02X:%02X:%02X:%02X:%02X:%02X)",
             out->key_slot, (int)purpose,
             out->chip_mac[0], out->chip_mac[1], out->chip_mac[2],
             out->chip_mac[3], out->chip_mac[4], out->chip_mac[5]);
}
